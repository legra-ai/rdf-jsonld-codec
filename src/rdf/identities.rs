//! Document-wide node identity: blank labels and validated predicates.

use std::collections::HashMap;

use iri_rfc3987::Iri;

use super::Node;
use super::blank::{BlankNodeTable, BlankTableFull};
use crate::expand::iri::is_blank;

/// Most cached predicate IRIs; beyond it the cache restarts empty.
const MAX_PREDICATES: usize = 1024;

/// Issues blank nodes and remembers validated predicate IRIs, which repeat
/// across the nodes of a document.
#[derive(Debug)]
pub(crate) struct Identities {
    pub(crate) blanks: BlankNodeTable,
    // bounded: at most MAX_PREDICATES entries.
    predicates: HashMap<String, Option<Node>>,
}

impl Identities {
    pub(crate) fn new(blanks: BlankNodeTable) -> Self {
        Self {
            blanks,
            predicates: HashMap::new(),
        }
    }

    /// A node for an expanded IRI or blank node identifier, or `None` when
    /// the text is neither.
    pub(crate) fn node(&mut self, text: &str) -> Result<Option<Node>, BlankTableFull> {
        if is_blank(text) {
            return Ok(Some(Node::Blank(self.blanks.labelled(text)?)));
        }
        Ok(Iri::parse_owned(text.to_owned()).ok().map(Node::Iri))
    }

    /// Like [`Self::node`], taking ownership to avoid a copy.
    pub(crate) fn owned_node(&mut self, text: String) -> Result<Option<Node>, BlankTableFull> {
        if is_blank(&text) {
            return Ok(Some(Node::Blank(self.blanks.labelled(&text)?)));
        }
        Ok(Iri::parse_owned(text).ok().map(Node::Iri))
    }

    /// Like [`Self::node`], memoized for property keys.
    pub(crate) fn predicate(&mut self, text: &str) -> Result<Option<Node>, BlankTableFull> {
        if is_blank(text) {
            return self.node(text);
        }
        if let Some(node) = self.predicates.get(text) {
            return Ok(node.clone());
        }
        let node = self.node(text)?;
        if self.predicates.len() == MAX_PREDICATES {
            self.predicates.clear();
        }
        self.predicates.insert(text.to_owned(), node.clone());
        Ok(node)
    }
}
