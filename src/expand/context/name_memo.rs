//! Memoized vocabulary expansion of object member names.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use super::iri_expand::concat;
use crate::json::{FxHasher, Key};

/// Most remembered names; beyond it the memo restarts empty.
const MAX_NAMES: usize = 1024;

/// One remembered expansion: the vocabulary it used and its result.
struct Expanded {
    vocab: Key,
    iri: Key,
}

/// Remembers `@vocab` expansions of undefined terms, which a document
/// repeats on every node, so each is built once and then shared.
#[derive(Default)]
pub(crate) struct NameMemo {
    // bounded: at most MAX_NAMES entries.
    names: RefCell<HashMap<Key, Expanded, BuildHasherDefault<FxHasher>>>,
}

impl NameMemo {
    /// `vocab` followed by `name`, shared with earlier expansions.
    pub(super) fn vocab(&self, vocab: &str, name: &Key) -> Key {
        let mut names = self.names.borrow_mut();
        if let Some(expanded) = names.get(name.as_str())
            && expanded.vocab.as_str() == vocab
        {
            return expanded.iri.clone();
        }
        if names.len() == MAX_NAMES {
            names.clear();
        }
        let iri = Key::from(concat(vocab, name));
        names.insert(
            name.clone(),
            Expanded {
                vocab: Key::new(vocab),
                iri: iri.clone(),
            },
        );
        iri
    }
}
