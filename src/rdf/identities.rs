//! Document-wide node identity: blank labels and validated predicates.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use iri_rfc3987::Iri;

use super::Node;
use super::blank::{BlankNodeTable, BlankTableFull};
use crate::expand::iri::is_blank;
use crate::json::{FxHasher, Key};

/// Most cached predicate IRIs; beyond it the cache restarts empty.
const MAX_PREDICATES: usize = 1024;

/// Issues blank nodes and remembers validated predicate IRIs, which repeat
/// across the nodes of a document.
#[derive(Debug)]
pub(crate) struct Identities {
    pub(crate) blanks: BlankNodeTable,
    // bounded: at most MAX_PREDICATES entries.
    predicates: HashMap<Key, Option<Iri<String>>, BuildHasherDefault<FxHasher>>,
}

impl Identities {
    pub(crate) fn new(blanks: BlankNodeTable) -> Self {
        Self {
            blanks,
            predicates: HashMap::default(),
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
    pub(crate) fn predicate(&mut self, text: &Key) -> Result<Option<Node>, BlankTableFull> {
        if is_blank(text) {
            return self.node(text);
        }
        if let Some(iri) = self.predicates.get(text.as_str()) {
            return Ok(iri.clone().map(Node::Iri));
        }
        let iri = Iri::parse_owned(text.as_str().to_owned()).ok();
        if self.predicates.len() == MAX_PREDICATES {
            self.predicates.clear();
        }
        self.predicates.insert(text.clone(), iri.clone());
        Ok(iri.map(Node::Iri))
    }
}
