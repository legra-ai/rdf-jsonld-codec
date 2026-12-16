//! Document-scoped blank node identifier issuance.

use std::collections::HashMap;

use iri_rfc3987::Iri;
use rdf_structural_model::BlankNodeId;

/// The document's blank node table reached its configured size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlankTableFull;

/// Maps document labels to issued identifiers for the whole document.
#[derive(Debug)]
pub(crate) struct BlankNodeTable {
    scope: Iri<String>,
    // bounded: at most `max_entries` labelled blank nodes per document.
    labels: HashMap<String, BlankNodeId>,
    max_entries: usize,
    counter: u64,
}

impl BlankNodeTable {
    pub(crate) fn new(scope: Iri<String>, max_entries: usize) -> Self {
        Self {
            scope,
            labels: HashMap::new(),
            max_entries,
            counter: 0,
        }
    }

    /// A new identifier not tied to any document label.
    pub(crate) fn fresh(&mut self) -> BlankNodeId {
        let label = format!("b{}", self.counter);
        self.counter += 1;
        BlankNodeId::try_new(self.scope.clone(), label)
            .expect("generated labels are valid blank node labels")
    }

    /// The identifier issued for a document label such as `_:x`.
    pub(crate) fn labelled(&mut self, label: &str) -> Result<BlankNodeId, BlankTableFull> {
        if let Some(id) = self.labels.get(label) {
            return Ok(id.clone());
        }
        if self.labels.len() == self.max_entries {
            return Err(BlankTableFull);
        }
        let id = self.fresh();
        self.labels.insert(label.to_owned(), id.clone());
        Ok(id)
    }
}
