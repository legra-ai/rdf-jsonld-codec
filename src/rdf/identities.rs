//! Document-wide node identity: blank labels and validated predicates.

use std::sync::Arc;

use iri_rfc3987::Iri;

use super::Node;
use super::blank::BlankNodes;
use super::named_graphs::NamedGraphs;
use crate::expand::iri::is_blank;
use crate::json::{Key, NameTable};
use crate::loss::LostData;

/// Issues blank nodes and remembers validated predicate IRIs, which repeat
/// across the nodes of a document.
#[derive(Debug)]
pub(crate) struct Identities {
    pub(crate) blanks: BlankNodes,
    pub(crate) graphs: NamedGraphs,
    // bounded: by the table.
    predicates: Predicates,
    /// The first reference that was not a node since the last look.
    lost: Option<LostData>,
}

type Predicates = NameTable<Option<Arc<Node>>>;

/// The tables between two documents: predicates, whose validation
/// depends on their text alone.
#[derive(Debug, Default)]
pub(crate) struct IdentityTables {
    predicates: Predicates,
}

impl Identities {
    pub(crate) fn new(scope: Iri<String>, tables: IdentityTables) -> Self {
        Self {
            blanks: BlankNodes::new(scope),
            graphs: NamedGraphs::default(),
            predicates: tables.predicates,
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
        IdentityTables {
            predicates: self.predicates.recycled(),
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

    /// The node for a property key that is an IRI, shared by all its uses.
    pub(super) fn predicate(&mut self, text: &Key) -> Option<Arc<Node>> {
        if let Some((_, node)) = self.predicates.get(text.as_str()) {
            let node = node.clone();
            if node.is_none() {
                self.lose(LostData::reference(text));
            }
            return node;
        }
        let iri = self.iri(text.as_str().to_owned());
        let node = iri.map(|iri| Arc::new(Node::Iri(iri)));
        self.predicates
            .insert(text.clone(), node.clone(), text.len());
        node
    }
}
