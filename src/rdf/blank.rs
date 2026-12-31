//! Document-scoped blank node identifier issuance.

use iri_rfc3987::Iri;
use rdf_structural_model::{BlankNodeId, BlankNodeLabel};
use rdf_winnow::is_blank_node_label;

/// Issues the identifiers of one document. A label follows from the document's
/// label or from a counter, so nothing is kept per node.
#[derive(Debug)]
pub(crate) struct BlankNodes {
    scope: Iri<String>,
    counter: u64,
}

impl BlankNodes {
    pub(super) const fn new(scope: Iri<String>) -> Self {
        Self { scope, counter: 0 }
    }

    /// A new identifier not tied to any document label.
    pub(crate) fn fresh(&mut self) -> BlankNodeId {
        let number = self.next_number();
        self.numbered(number)
    }

    /// The number of a new identifier, which [`Self::numbered`] gives.
    pub(super) const fn next_number(&mut self) -> u64 {
        let number = self.counter;
        self.counter += 1;
        number
    }

    /// The identifier with a number that this issued.
    pub(super) fn numbered(&self, number: u64) -> BlankNodeId {
        // In one exact allocation: a document can have many of these.
        let digits = number.checked_ilog10().unwrap_or(0) as usize + 1;
        let mut label = String::with_capacity("_-".len() + digits);
        BlankNodeLabel::Anonymous(number).push_onto(&mut label);
        self.issue(label)
    }

    fn issue(&self, label: String) -> BlankNodeId {
        BlankNodeId::try_new(self.scope.clone(), label)
            .expect("generated labels are valid blank node labels")
    }

    /// The label for the document's `_:x`, made of that alone, so that it is
    /// the same in every document that uses `_:x`.
    ///
    /// JSON-LD allows any text after `_:`. What Turtle can write stays as it
    /// is, also `0`, which RDF/XML can't write; the shared rule changes the
    /// rest.
    fn of_document(text: &str) -> String {
        let name = text.strip_prefix("_:").unwrap_or(text);
        if is_blank_node_label(name) && !BlankNodeLabel::is_reserved(name) {
            name.to_owned()
        } else {
            BlankNodeLabel::Document(name).to_string()
        }
    }

    /// The identifier of the document label `_:x`.
    pub(crate) fn labelled(&self, label: &str) -> BlankNodeId {
        self.issue(Self::of_document(label))
    }
}
