//! [`NamedGraphs`] — which named graphs of a document have statements.

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use super::Node;
use crate::loss::LostData;

/// Tells an empty named graph from one whose statements are in another node
/// object with the same `@id`.
///
/// It keeps a keyed hash of a name, not the name. If it has to forget a graph,
/// a later empty part of that graph counts as a loss: it never lets one pass
/// for lack of room.
#[derive(Debug, Default)]
pub(crate) struct NamedGraphs {
    hasher: RandomState,
    /// Graphs with a statement.
    // bounded: by `MAX_FILLED`.
    filled: HashSet<u64>,
    /// Graphs without a statement so far, each with its first loss.
    // bounded: by `MAX_EMPTY`.
    empty: HashMap<u64, LostData>,
}

impl NamedGraphs {
    /// How many graphs with statements are remembered.
    const MAX_FILLED: usize = 1 << 16;
    /// How many graphs may wait for their first statement.
    const MAX_EMPTY: usize = 1 << 10;

    /// A part of the graph `name` has statements.
    pub(super) fn fill(&mut self, name: &Node) {
        let name = self.hash(name);
        self.empty.remove(&name);
        if self.filled.len() < Self::MAX_FILLED {
            self.filled.insert(name);
        }
    }

    /// A part of the graph `name` has none, which is `lost` unless another
    /// part has some. The result is a loss that is certain by now, or that
    /// there is no room to wait for.
    pub(super) fn leave_empty(&mut self, name: &Node, lost: LostData) -> Option<LostData> {
        let name = self.hash(name);
        if self.filled.contains(&name) {
            return None;
        }
        self.empty.entry(name).or_insert(lost);
        if self.empty.len() > Self::MAX_EMPTY {
            return self.take_first_empty();
        }
        None
    }

    /// The first graph of the document that is still empty.
    pub(crate) fn take_first_empty(&mut self) -> Option<LostData> {
        let first = |lost: &LostData| lost.position().map(|position| position.byte_offset());
        std::mem::take(&mut self.empty)
            .into_values()
            .min_by_key(first)
    }

    fn hash(&self, name: &Node) -> u64 {
        match name {
            Node::Iri(iri) => self.hasher.hash_one((true, iri.as_str())),
            Node::Blank(node) => self.hasher.hash_one((false, node.label())),
        }
    }
}
