//! Interning of the member names a document repeats on every node.

use std::sync::Arc;

use rdf_structural_model::DocumentPosition;

use super::key::ThinName;
use super::{Key, NameTable};

/// Longest name worth interning; longer names are allocated per use.
const MAX_NAME_BYTES: usize = 128;

/// Hands out shared [`Key`]s so a name seen before costs no allocation.
#[derive(Default)]
pub(crate) struct KeyInterner {
    // bounded: by the table, with names of at most MAX_NAME_BYTES bytes.
    names: NameTable<()>,
    /// What the placed keys of a name share. A table of its own, so that a
    /// reader that keeps no places has nothing to carry for it.
    // bounded: as `names`.
    thin: NameTable<ThinName>,
}

impl KeyInterner {
    /// The key for `name`, shared with earlier occurrences.
    pub(crate) fn key(&mut self, name: &str) -> Key {
        if let Some(keyword) = Key::keyword(name) {
            return keyword;
        }
        if name.len() > MAX_NAME_BYTES {
            return Key::new(name);
        }
        if let Some((shared, _)) = self.names.get(name) {
            return shared.clone();
        }
        let shared = Key::new(name);
        self.names.insert(shared.clone(), (), name.len());
        shared
    }

    /// The key for `name`, written at `place`.
    pub(crate) fn placed_key(&mut self, name: &str, place: DocumentPosition) -> Key {
        if let Some((_, thin)) = self.thin.get(name) {
            return Key::thin_at(thin, place);
        }
        let key = self.key(name).placed(place);
        if name.len() <= MAX_NAME_BYTES
            && let Some(thin) = key.thin()
        {
            // Short names, whose text is mostly that of `names`: not counted again.
            self.thin.insert(key.clone(), Arc::clone(thin), 0);
        }
        key
    }

    /// The names for another document, or none when they are too many. What
    /// placed keys share is made again, so that a document counts the same
    /// after any other.
    pub(crate) fn recycled(self) -> Self {
        Self {
            names: self.names.recycled(),
            thin: NameTable::default(),
        }
    }
}
