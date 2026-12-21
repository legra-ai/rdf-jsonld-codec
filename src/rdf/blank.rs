//! Document-scoped blank node identifier issuance.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use iri_rfc3987::Iri;
use rdf_structural_model::BlankNodeId;

use crate::budget::Retained;
use crate::json::FxHasher;

/// The document's blank node table reached its configured size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BlankTableFull;

/// Identifiers by document label.
pub(super) type BlankLabels = HashMap<String, BlankNodeId, BuildHasherDefault<FxHasher>>;

/// Maps document labels to issued identifiers for the whole document.
#[derive(Debug)]
pub(crate) struct BlankNodeTable {
    scope: Iri<String>,
    // bounded: at most `max_entries` labelled blank nodes per document.
    labels: BlankLabels,
    max_entries: usize,
    counter: u64,
}

impl BlankNodeTable {
    /// An empty table in the room of `labels`, which is empty.
    pub(super) fn new(scope: Iri<String>, max_entries: usize, labels: BlankLabels) -> Self {
        Self {
            scope,
            labels,
            max_entries,
            counter: 0,
        }
    }

    /// The room of the table; every label is forgotten.
    pub(super) fn into_labels(self) -> BlankLabels {
        if !Retained::allows(self.labels.capacity(), 0) {
            return BlankLabels::default();
        }
        let mut labels = self.labels;
        labels.clear();
        labels
    }

    /// A new identifier not tied to any document label.
    pub(crate) fn fresh(&mut self) -> BlankNodeId {
        let label = Self::label(self.counter);
        self.counter += 1;
        BlankNodeId::try_new(self.scope.clone(), label)
            .expect("generated labels are valid blank node labels")
    }

    /// `b` followed by the decimal counter, in one exact allocation.
    fn label(counter: u64) -> String {
        let mut digits = [0; 20];
        let mut at = digits.len();
        let mut rest = counter;
        loop {
            at -= 1;
            digits[at] = b'0' + (rest % 10) as u8;
            rest /= 10;
            if rest == 0 {
                break;
            }
        }
        let mut label = String::with_capacity(1 + digits.len() - at);
        label.push('b');
        label.extend(digits[at..].iter().map(|&digit| char::from(digit)));
        label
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
