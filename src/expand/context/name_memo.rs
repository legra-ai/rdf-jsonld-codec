//! Memoized vocabulary expansion of object member names.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use super::iri_expand::concat;
use crate::budget::Retained;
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
    /// Bytes of the remembered names, vocabularies and results.
    text: Cell<usize>,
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
            self.text.set(0);
        }
        let iri = Key::from(concat(vocab, name));
        self.text.set(self.text.get() + 2 * iri.len());
        names.insert(
            name.clone(),
            Expanded {
                vocab: Key::new(vocab),
                iri: iri.clone(),
            },
        );
        iri
    }

    /// The expansions for another document, or none when they are too
    /// many. Each names the vocabulary it is valid for.
    pub(crate) fn recycled(self) -> Self {
        if Retained::allows(self.names.borrow().capacity(), self.text.get()) {
            self
        } else {
            Self::default()
        }
    }
}
