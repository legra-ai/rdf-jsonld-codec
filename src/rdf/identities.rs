//! Document-wide node identity: blank labels and validated predicates.

use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use iri_rfc3987::Iri;

use super::Node;
use super::blank::{BlankLabels, BlankNodeTable, BlankTableFull};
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
    pub(crate) blanks: BlankNodeTable,
    // bounded: at most MAX_PREDICATES entries.
    predicates: Predicates,
    /// Bytes of the remembered predicates.
    text: usize,
    /// The first reference that was not a node since the last look.
    lost: Option<LostData>,
}

type Predicates = HashMap<Key, Option<Iri<String>>, BuildHasherDefault<FxHasher>>;

/// The tables between two documents: room for blank node labels, and
/// predicates, whose validation depends on their text alone.
#[derive(Debug, Default)]
pub(crate) struct IdentityTables {
    labels: BlankLabels,
    predicates: Predicates,
    text: usize,
}

impl Identities {
    pub(crate) fn new(scope: Iri<String>, max_blank_nodes: usize, tables: IdentityTables) -> Self {
        Self {
            blanks: BlankNodeTable::new(scope, max_blank_nodes, tables.labels),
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

    /// The tables for another document, without this one's blank nodes.
    pub(crate) fn into_tables(self) -> IdentityTables {
        let labels = self.blanks.into_labels();
        if Retained::allows(self.predicates.capacity(), self.text) {
            IdentityTables {
                labels,
                predicates: self.predicates,
                text: self.text,
            }
        } else {
            IdentityTables {
                labels,
                ..IdentityTables::default()
            }
        }
    }

    /// A node for an expanded IRI or blank node identifier, or `None` when
    /// the text is neither.
    pub(crate) fn node(&mut self, text: &str) -> Result<Option<Node>, BlankTableFull> {
        if is_blank(text) {
            return Ok(Some(Node::Blank(self.blanks.labelled(text)?)));
        }
        Ok(self.iri(text.to_owned()).map(Node::Iri))
    }

    /// Like [`Self::node`], taking ownership to avoid a copy.
    pub(crate) fn owned_node(&mut self, text: String) -> Result<Option<Node>, BlankTableFull> {
        if is_blank(&text) {
            return Ok(Some(Node::Blank(self.blanks.labelled(&text)?)));
        }
        Ok(self.iri(text).map(Node::Iri))
    }

    /// Like [`Self::node`], memoized for property keys.
    pub(crate) fn predicate(&mut self, text: &Key) -> Result<Option<Node>, BlankTableFull> {
        if is_blank(text) {
            return self.node(text);
        }
        if let Some(iri) = self.predicates.get(text.as_str()) {
            let iri = iri.clone();
            if iri.is_none() {
                self.lose(LostData::reference(text));
            }
            return Ok(iri.map(Node::Iri));
        }
        let iri = self.iri(text.as_str().to_owned());
        if self.predicates.len() == MAX_PREDICATES {
            self.predicates.clear();
            self.text = 0;
        }
        self.text += text.len();
        self.predicates.insert(text.clone(), iri.clone());
        Ok(iri.map(Node::Iri))
    }
}
