//! Memoized vocabulary expansion of object member names.

use std::cell::RefCell;
use std::sync::Arc;

use super::iri_expand::concat;
use crate::json::{Key, NameTable};

/// One remembered expansion: the vocabulary it used and its result.
struct Expanded {
    /// Shared with the active context.
    vocab: Arc<str>,
    iri: Key,
}

/// Remembers `@vocab` expansions of undefined terms, which a document
/// repeats on every node, so each is built once and then shared.
#[derive(Default)]
pub(crate) struct NameMemo {
    // bounded: by the table.
    names: RefCell<NameTable<Expanded>>,
}

impl NameMemo {
    /// `vocab` followed by `name`, shared with earlier expansions.
    pub(super) fn vocab(&self, vocab: &Arc<str>, name: &Key) -> Key {
        let mut names = self.names.borrow_mut();
        if let Some((_, expanded)) = names.get(name.as_str())
            && expanded.vocab == *vocab
        {
            return expanded.iri.clone();
        }
        let iri = Key::from(concat(vocab, name));
        names.insert(
            name.clone(),
            Expanded {
                vocab: Arc::clone(vocab),
                iri: iri.clone(),
            },
            // The name, the vocabulary and the result.
            2 * iri.len(),
        );
        iri
    }

    /// The expansions for another document, or none when they are too
    /// many. Each names the vocabulary it is valid for.
    pub(crate) fn recycled(self) -> Self {
        Self {
            names: RefCell::new(self.names.into_inner().recycled()),
        }
    }
}
