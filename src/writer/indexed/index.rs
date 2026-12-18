//! Bounded probes of an indexed dataset: list cells and their uses.

use rdf_structural_model::{BlankNodeId, DatasetItem, GraphName, Quad, Subject, Term, Triple};

use super::{IndexedCursor, IndexedDataset, IndexedWriteError, ListCellTypes, Scan};
use crate::writer::{EncodeError, RDF_FIRST, RDF_LIST, RDF_NIL, RDF_REST, RDF_TYPE};

pub(super) fn anchor_head(quad: &Quad) -> Option<&BlankNodeId> {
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

pub(super) struct Cell {
    pub(super) first: Quad,
    pub(super) rest: Quad,
}

pub(super) struct Index<'a, S> {
    pub(super) snapshot: &'a S,
    pub(super) steps: usize,
    pub(super) limit: usize,
    pub(super) cell_types: ListCellTypes,
}

impl<'a, S: IndexedDataset> Index<'a, S> {
    /// Whether `triple` is an `rdf:type rdf:List` statement that a proven
    /// cell absorbs in this serialization.
    pub(super) fn folds_cell_type(&self, triple: &Triple) -> bool {
        self.cell_types == ListCellTypes::Fold
            && triple.predicate().as_str() == RDF_TYPE
            && matches!(triple.object(), Term::Iri(iri) if iri.as_str() == RDF_LIST)
    }

    pub(super) fn charge(&mut self) -> Result<(), IndexedWriteError<S::Error>> {
        if self.steps == self.limit {
            return Err(IndexedWriteError::ProbeLimit { limit: self.limit });
        }
        self.steps += 1;
        Ok(())
    }

    pub(super) async fn open(
        &mut self,
        query: Scan,
    ) -> Result<S::Cursor<'a>, IndexedWriteError<S::Error>> {
        self.charge()?;
        self.snapshot
            .scan(query)
            .await
            .map_err(IndexedWriteError::Source)
    }

    pub(super) async fn next(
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

    pub(super) async fn only_incoming(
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

    pub(super) async fn cell(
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
                _ if self.folds_cell_type(quad.triple()) => {}
                _ => return Ok(None),
            }
        }
        Ok(first.zip(rest).map(|(first, rest)| Cell { first, rest }))
    }

    pub(super) async fn blank_parent(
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

    pub(super) async fn acyclic_parent_path(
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

    pub(super) async fn proves_list(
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
