//! Indexed, bounded recognition of a graph-preserving subset of RDF lists.

use std::{error::Error, future::Future, num::NonZeroUsize};

use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Quad, Subject, Term};
use tokio::io::AsyncWrite;

use super::{
    EncodeError, JsonLdWriter, RDF_FIRST, RDF_NIL, RDF_REST, RDF_TYPE, Record, WriteOptions,
};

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
    ///
    /// Soundness requires the immutable snapshot contract on [`IndexedDataset`].
    /// This is a conservative projection. Other quads are serialized normally.
    /// A late error or cancellation can leave earlier bytes in the sink.
    pub async fn write_indexed_dataset<S: IndexedDataset>(
        mut self,
        snapshot: &S,
        max_probe_steps: NonZeroUsize,
    ) -> Result<W, IndexedWriteError<S::Error>> {
        self.ensure_ready()?;
        if self.started {
            return Err(IndexedWriteError::AlreadyStarted);
        }
        let mut index = Index {
            snapshot,
            steps: 0,
            limit: max_probe_steps.get(),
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
                && matches!(triple.predicate().as_str(), RDF_FIRST | RDF_REST)
                && let Some(anchor) = index.only_incoming(id).await?
                && anchor.graph() == quad.graph()
                && let Some(root) = anchor_head(&anchor)
                && index
                    .proves_list(&anchor, root, &self.options.scope)
                    .await?
            {
                continue;
            }
            if let Some(root) = anchor_head(quad)
                && index.proves_list(quad, root, &self.options.scope).await?
            {
                self.stage_list(&mut index, quad, root).await?;
                self.write_staged_item().await?;
                continue;
            }
            if triple.predicate().as_str() == RDF_REST
                && matches!(triple.object(), Term::Iri(iri) if iri.as_str() == RDF_NIL)
            {
                let named = self.record.begin_list(quad, &self.options)?;
                self.record.end_list(named)?;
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
        let named = self.record.begin_list(anchor, &self.options)?;
        let mut frames = vec![ListFrame::new(root)];
        while let Some(frame) = frames.last_mut() {
            let Some(id) = frame.remaining.take() else {
                frames.pop();
                if !frames.is_empty() {
                    self.record.raw(b"]}")?;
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
            self.record.raw(if frame.emitted { b",{" } else { b"{" })?;
            frame.emitted = true;

            if let Some(nested) = anchor_head(&cell.first)
                && index
                    .proves_list(&cell.first, nested, &self.options.scope)
                    .await?
            {
                if frames.len() == MAX_LIST_DEPTH {
                    return Err(IndexedWriteError::ListDepthLimit {
                        limit: MAX_LIST_DEPTH,
                    });
                }
                self.record.raw(br#""@list":["#)?;
                frames.push(ListFrame::new(nested));
            } else {
                self.record
                    .object(RDF_FIRST, cell.first.triple().object(), &self.options)?;
                self.record.raw(b"}")?;
            }
        }
        self.record.end_list(named)?;
        Ok(())
    }
}

impl Record {
    fn begin_list(&mut self, quad: &Quad, options: &WriteOptions) -> Result<bool, EncodeError> {
        self.bytes.clear();
        let named = self.begin_graph(quad.graph(), &options.scope)?;
        self.raw(br#"{"@id":"#)?;
        self.subject(quad.triple().subject(), &options.scope)?;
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

fn anchor_head(quad: &Quad) -> Option<&BlankNodeId> {
    let triple = quad.triple();
    let eligible = match triple.subject() {
        Subject::Iri(_) => !matches!(triple.predicate().as_str(), RDF_REST | RDF_TYPE),
        Subject::BlankNode(_) => matches!(triple.predicate().as_str(), RDF_FIRST | RDF_REST),
        Subject::Extension(never) => match *never {},
    };
    if eligible && let Term::BlankNode(head) = triple.object() {
        Some(head)
    } else {
        None
    }
}

struct Cell {
    first: Quad,
    rest: Quad,
}

struct Index<'a, S> {
    snapshot: &'a S,
    steps: usize,
    limit: usize,
}

impl<'a, S: IndexedDataset> Index<'a, S> {
    fn charge(&mut self) -> Result<(), IndexedWriteError<S::Error>> {
        if self.steps == self.limit {
            return Err(IndexedWriteError::ProbeLimit { limit: self.limit });
        }
        self.steps += 1;
        Ok(())
    }

    async fn open(&mut self, query: Scan) -> Result<S::Cursor<'a>, IndexedWriteError<S::Error>> {
        self.charge()?;
        self.snapshot
            .scan(query)
            .await
            .map_err(IndexedWriteError::Source)
    }

    async fn next(
        &mut self,
        cursor: &mut S::Cursor<'a>,
        query: &Scan,
    ) -> Result<Option<DatasetItem>, IndexedWriteError<S::Error>> {
        self.charge()?;
        let item = cursor.next().await.map_err(IndexedWriteError::Source)?;
        if item.as_ref().is_some_and(|item| !query.matches(item)) {
            return Err(IndexedWriteError::InvalidProbe);
        }
        Ok(item)
    }

    async fn only_incoming(
        &mut self,
        id: &BlankNodeId,
    ) -> Result<Option<Quad>, IndexedWriteError<S::Error>> {
        let query = Scan::Object(id.clone());
        let mut cursor = self.open(query.clone()).await?;
        let Some(DatasetItem::Quad(quad)) = self.next(&mut cursor, &query).await? else {
            return Ok(None);
        };
        Ok(self
            .next(&mut cursor, &query)
            .await?
            .is_none()
            .then_some(quad))
    }

    async fn cell(
        &mut self,
        id: &BlankNodeId,
        graph: &GraphName,
    ) -> Result<Option<Cell>, IndexedWriteError<S::Error>> {
        let query = Scan::Subject(id.clone());
        let mut rows = self.open(query.clone()).await?;
        let mut first = None;
        let mut rest = None;
        while let Some(DatasetItem::Quad(quad)) = self.next(&mut rows, &query).await? {
            if quad.graph() != graph {
                return Ok(None);
            }
            match quad.triple().predicate().as_str() {
                RDF_FIRST if first.is_none() => first = Some(quad),
                RDF_REST if rest.is_none() => rest = Some(quad),
                _ => return Ok(None),
            }
        }
        Ok(first.zip(rest).map(|(first, rest)| Cell { first, rest }))
    }

    async fn blank_parent(
        &mut self,
        id: &BlankNodeId,
    ) -> Result<Option<BlankNodeId>, IndexedWriteError<S::Error>> {
        let Some(incoming) = self.only_incoming(id).await? else {
            return Ok(None);
        };
        let triple = incoming.triple();
        if matches!(triple.predicate().as_str(), RDF_FIRST | RDF_REST)
            && let Subject::BlankNode(parent) = triple.subject()
        {
            Ok(Some(parent.clone()))
        } else {
            Ok(None)
        }
    }

    async fn acyclic_parent_path(
        &mut self,
        root: &BlankNodeId,
    ) -> Result<bool, IndexedWriteError<S::Error>> {
        let mut slow = root.clone();
        let mut fast = root.clone();
        loop {
            let Some(next_slow) = self.blank_parent(&slow).await? else {
                return Ok(true);
            };
            let Some(next_fast) = self.blank_parent(&fast).await? else {
                return Ok(true);
            };
            let Some(faster) = self.blank_parent(&next_fast).await? else {
                return Ok(true);
            };
            if next_slow == faster {
                return Ok(false);
            }
            slow = next_slow;
            fast = faster;
        }
    }

    async fn proves_list(
        &mut self,
        anchor: &Quad,
        root: &BlankNodeId,
        scope: &iri_rfc3987::Iri<String>,
    ) -> Result<bool, IndexedWriteError<S::Error>> {
        let mut id = root.clone();
        let mut incoming = anchor.clone();
        loop {
            let Some(cell) = self.cell(&id, anchor.graph()).await? else {
                return Ok(false);
            };
            if self.only_incoming(&id).await?.as_ref() != Some(&incoming) {
                return Ok(false);
            }
            // A cycle through rdf:first can contain individually finite
            // rest chains. Keep these references explicit: independently
            // suppressing their cells could hide every anchor in the cycle.
            if &id == root
                && anchor.triple().predicate().as_str() == RDF_FIRST
                && matches!(anchor.triple().subject(), Subject::BlankNode(_))
                && !self.acyclic_parent_path(root).await?
            {
                return Ok(false);
            }
            if id.scope() != scope {
                return Err(EncodeError::ForeignBlankScope.into());
            }
            let query = Scan::Graph(id.clone());
            let mut graphs = self.open(query.clone()).await?;
            if self.next(&mut graphs, &query).await?.is_some() {
                return Ok(false);
            }
            match cell.rest.triple().object() {
                Term::Iri(iri) => return Ok(iri.as_str() == RDF_NIL),
                // A suffix can begin on an edge of a closed cycle.
                Term::BlankNode(next) if next != root => id = next.clone(),
                _ => return Ok(false),
            }
            incoming = cell.rest;
        }
    }
}
