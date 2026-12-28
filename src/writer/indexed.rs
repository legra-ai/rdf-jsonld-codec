//! Indexed, bounded recognition of a graph-preserving subset of RDF lists.

use std::{error::Error, future::Future};

use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Quad, Subject, Term};
use tokio::io::AsyncWrite;

use super::{EncodeError, JsonLdWriter, RDF_FIRST, RDF_NIL, RDF_REST, Record, WriteOptions};

mod index;
mod options;

use index::{Index, anchor_head};
pub use options::{IndexedWriteOptions, ListCellTypes};

const MAX_LIST_DEPTH: usize = 32;

struct ListFrame {
    head: BlankNodeId,
    remaining: Option<BlankNodeId>,
    emitted: bool,
}

impl ListFrame {
    fn new(head: &BlankNodeId) -> Self {
        Self {
            head: head.clone(),
            remaining: Some(head.clone()),
            emitted: false,
        }
    }
}

/// An exact dataset snapshot query. A graph query includes its declaration
/// (if present) and statements, so even an empty blank graph can prevent folding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scan {
    All,
    Subject(BlankNodeId),
    Object(BlankNodeId),
    Graph(BlankNodeId),
}

impl Scan {
    #[must_use]
    pub fn matches(&self, item: &DatasetItem) -> bool {
        match self {
            Self::All => true,
            Self::Subject(id) => matches!(
                item.triple().map(|triple| triple.subject()),
                Some(Subject::BlankNode(subject)) if subject == id
            ),
            Self::Object(id) => matches!(
                item.triple().map(|triple| triple.object()),
                Some(Term::BlankNode(object)) if object == id
            ),
            Self::Graph(id) => matches!(item.graph(), GraphName::BlankNode(graph) if graph == id),
        }
    }
}

/// One fallible pull cursor. Dropping it releases the snapshot's read state.
pub trait IndexedCursor: Send {
    type Error: Error + Send + Sync + 'static;

    fn next(&mut self) -> impl Future<Output = Result<Option<DatasetItem>, Self::Error>> + Send;
}

/// The same immutable RDF dataset for enumeration and exact indexed probes.
///
/// Each scan yields each matching item once, in any order, with global scoped
/// blank identity and exact graph membership. An exhausted scan certifies that
/// no further matching item exists. A backend must report I/O failures as errors
/// and keep at most bounded cursor state. The writer holds at most two cursors.
pub trait IndexedDataset: Sync {
    type Error: Error + Send + Sync + 'static;
    type Cursor<'a>: IndexedCursor<Error = Self::Error> + 'a
    where
        Self: 'a;

    fn scan(
        &self,
        query: Scan,
    ) -> impl Future<Output = Result<Self::Cursor<'_>, Self::Error>> + Send;
}

/// Indexed dataset serialization failure.
#[derive(Debug, thiserror::Error)]
pub enum IndexedWriteError<E: Error + 'static> {
    #[error("the RDF dataset snapshot read failed")]
    Source(#[source] E),
    #[error("the RDF dataset snapshot returned inconsistent probe results")]
    InvalidProbe,
    #[error("indexed serialization requires a writer with no previously emitted items")]
    AlreadyStarted,
    #[error("list recognition exceeded the {limit}-step snapshot budget")]
    ProbeLimit { limit: usize },
    #[error("list projection exceeded the {limit}-level nesting limit")]
    ListDepthLimit { limit: usize },
    #[error(transparent)]
    Output(#[from] EncodeError),
}

impl<W: AsyncWrite + Unpin> JsonLdWriter<W> {
    /// Consume the writer and serialize an indexed RDF dataset.
    ///
    /// Folds finite, singly referenced collections with exactly two statements
    /// per cell (first and rest), all in the anchor graph. An eligible anchor
    /// is an ordinary property on a named subject or a blank subject's
    /// `rdf:rest` or `rdf:first` edge. Folded lists can nest up to 32 levels.
    /// A blank graph name cannot be eliminated.
    /// The writer uses a single bounded output item and no dataset-sized map.
    /// The global budget counts cursor opens and reads, including EOF.
    /// [`ListCellTypes::Fold`] also folds cells typed `rdf:List` and drops
    /// those type statements, as the W3C FromRDF algorithm does.
    ///
    /// Soundness requires the immutable snapshot contract on [`IndexedDataset`].
    /// This is a conservative projection. Other quads are serialized normally.
    /// A late error or cancellation can leave earlier bytes in the sink.
    pub async fn write_indexed_dataset<S: IndexedDataset>(
        mut self,
        snapshot: &S,
        options: IndexedWriteOptions,
    ) -> Result<W, IndexedWriteError<S::Error>> {
        self.ensure_ready()?;
        if self.encoder.has_items() {
            return Err(IndexedWriteError::AlreadyStarted);
        }
        let mut index = Index {
            snapshot,
            steps: 0,
            limit: options.max_probe_steps.get(),
            cell_types: options.list_cell_types,
        };
        let mut rows = index.open(Scan::All).await?;
        while let Some(row) = index.next(&mut rows, &Scan::All).await? {
            let DatasetItem::Quad(quad) = &row else {
                self.write_dataset_item(&row).await?;
                continue;
            };
            let triple = quad.triple();
            // A cell can be omitted when its immediate incoming edge would
            // fold the suffix. If that edge is omitted too, its enclosing
            // proven list represents the same suffix.
            if let Subject::BlankNode(id) = triple.subject()
                && (matches!(triple.predicate().as_str(), RDF_FIRST | RDF_REST)
                    || index.folds_cell_type(triple))
                && let Some(anchor) = index.only_incoming(id).await?
                && anchor.graph() == quad.graph()
                && let Some(root) = anchor_head(&anchor)
                && index
                    .proves_list(&anchor, root, &self.encoder.options.scope)
                    .await?
            {
                continue;
            }
            if let Some(root) = anchor_head(quad)
                && index
                    .proves_list(quad, root, &self.encoder.options.scope)
                    .await?
            {
                self.stage_list(&mut index, quad, root).await?;
                self.write_staged_item().await?;
                continue;
            }
            if triple.predicate().as_str() == RDF_REST
                && matches!(triple.object(), Term::Iri(iri) if iri.as_str() == RDF_NIL)
            {
                let named = self
                    .encoder
                    .record
                    .begin_list(quad, &self.encoder.options)?;
                self.encoder.record.end_list(named)?;
                self.write_staged_item().await?;
                continue;
            }
            self.write_quad(quad).await?;
        }
        Ok(self.finish().await?)
    }
    async fn stage_list<S: IndexedDataset>(
        &mut self,
        index: &mut Index<'_, S>,
        anchor: &Quad,
        root: &BlankNodeId,
    ) -> Result<(), IndexedWriteError<S::Error>> {
        let named = self
            .encoder
            .record
            .begin_list(anchor, &self.encoder.options)?;
        let mut frames = vec![ListFrame::new(root)];
        while let Some(frame) = frames.last_mut() {
            let Some(id) = frame.remaining.take() else {
                frames.pop();
                if !frames.is_empty() {
                    self.encoder.record.raw(b"]}")?;
                }
                continue;
            };
            let cell = index
                .cell(&id, anchor.graph())
                .await?
                .ok_or(IndexedWriteError::InvalidProbe)?;
            match cell.rest.triple().object() {
                Term::BlankNode(next) if next != &frame.head => {
                    frame.remaining = Some(next.clone())
                }
                Term::Iri(iri) if iri.as_str() == RDF_NIL => {}
                _ => return Err(IndexedWriteError::InvalidProbe),
            }
            self.encoder
                .record
                .raw(if frame.emitted { b",{" } else { b"{" })?;
            frame.emitted = true;

            if let Some(nested) = anchor_head(&cell.first)
                && index
                    .proves_list(&cell.first, nested, &self.encoder.options.scope)
                    .await?
            {
                if frames.len() == MAX_LIST_DEPTH {
                    return Err(IndexedWriteError::ListDepthLimit {
                        limit: MAX_LIST_DEPTH,
                    });
                }
                self.encoder.record.raw(br#""@list":["#)?;
                frames.push(ListFrame::new(nested));
            } else {
                self.encoder.record.object(
                    RDF_FIRST,
                    &cell.first.triple().object().into(),
                    &self.encoder.options,
                )?;
                self.encoder.record.raw(b"}")?;
            }
        }
        self.encoder.record.end_list(named)?;
        Ok(())
    }
}

impl Record {
    fn begin_list(&mut self, quad: &Quad, options: &WriteOptions) -> Result<bool, EncodeError> {
        self.bytes.clear();
        let named = self.begin_graph(quad.graph().into(), &options.scope)?;
        self.raw(br#"{"@id":"#)?;
        self.subject(quad.triple().subject().into(), &options.scope)?;
        self.raw(b",")?;
        self.string(quad.triple().predicate().as_str())?;
        self.raw(br#":[{"@list":["#)?;
        Ok(named)
    }

    fn end_list(&mut self, named: bool) -> Result<(), EncodeError> {
        self.raw(b"]}]}")?;
        if named {
            self.raw(b"]}")?;
        }
        Ok(())
    }
}
