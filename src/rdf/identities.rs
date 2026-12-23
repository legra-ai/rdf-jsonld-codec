//! Document-wide node identity: blank labels and validated predicates.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use iri_rfc3987::Iri;

use super::Node;
use super::blank::BlankNodes;
use crate::budget::Retained;
use crate::expand::iri::is_blank;
use crate::json::{FxHasher, Key};
use crate::loss::LostData;

/// Most cached predicate IRIs; beyond it the cache restarts empty.
const MAX_PREDICATES: usize = 1024;

/// Issues blank nodes and remembers validated predicate IRIs, which repeat
/// across the nodes of a document.
#[derive(Debug)]
pub(crate) struct Identities {
    pub(crate) blanks: BlankNodes,
    // bounded: at most MAX_PREDICATES entries.
    predicates: Predicates,
    /// Bytes of the remembered predicates.
    text: usize,
    /// The first reference that was not a node since the last look.
    lost: Option<LostData>,
}

type Predicates = HashMap<Key, Option<Iri<String>>, BuildHasherDefault<FxHasher>>;

/// The tables between two documents: predicates, whose validation
/// depends on their text alone.
#[derive(Debug, Default)]
pub(crate) struct IdentityTables {
    predicates: Predicates,
    text: usize,
}

impl Identities {
    pub(crate) fn new(scope: Iri<String>, tables: IdentityTables) -> Self {
        Self {
            blanks: BlankNodes::new(scope),
            predicates: tables.predicates,
            text: tables.text,
            lost: None,
        }
    }

    /// Note a part of the document that no statement will have.
    pub(crate) fn lose(&mut self, lost: LostData) {
        self.lost.get_or_insert(lost);
    }

    /// What was noted since the last call.
    pub(crate) fn take_lost(&mut self) -> Option<LostData> {
        self.lost.take()
    }

    fn iri(&mut self, text: String) -> Option<Iri<String>> {
        Iri::parse_owned(text)
            .map_err(|(_, text)| self.lose(LostData::reference(&text)))
            .ok()
    }

    /// The tables for another document, if they are small enough to keep.
    pub(crate) fn into_tables(self) -> IdentityTables {
        if Retained::allows(self.predicates.capacity(), self.text) {
            IdentityTables {
                predicates: self.predicates,
                text: self.text,
            }
        } else {
            IdentityTables::default()
        }
    }

    /// A node for an expanded IRI or blank node identifier, or `None` when
    /// the text is neither.
    pub(crate) fn node(&mut self, text: &str) -> Option<Node> {
        if is_blank(text) {
            return Some(Node::Blank(self.blanks.labelled(text)));
        }
        self.iri(text.to_owned()).map(Node::Iri)
    }

    /// Like [`Self::node`], taking ownership to avoid a copy.
    pub(crate) fn owned_node(&mut self, text: String) -> Option<Node> {
        if is_blank(&text) {
            return Some(Node::Blank(self.blanks.labelled(&text)));
        }
        self.iri(text).map(Node::Iri)
    }

    /// Like [`Self::node`], memoized for property keys.
    pub(crate) fn predicate(&mut self, text: &Key) -> Option<Node> {
        if is_blank(text) {
            return self.node(text);
        }
        if let Some(iri) = self.predicates.get(text.as_str()) {
            let iri = iri.clone();
            if iri.is_none() {
                self.lose(LostData::reference(text));
            }
            return iri.map(Node::Iri);
        }
        let iri = self.iri(text.as_str().to_owned());
        if self.predicates.len() == MAX_PREDICATES {
            self.predicates.clear();
            self.text = 0;
        }
        self.text += text.len();
        self.predicates.insert(text.clone(), iri.clone());
        iri.map(Node::Iri)
    }
}
