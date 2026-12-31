//! Interning of the member names a document repeats on every node.

use std::sync::Arc;

use rdf_structural_model::DocumentPosition;

use super::key::ThinName;
use super::{Key, NameTable};
use crate::memory::ItemMemory;

/// Longest name worth interning; longer names are allocated per use.
const MAX_NAME_BYTES: usize = 128;

/// Hands out shared [`Key`]s so a name seen before costs no allocation.
#[derive(Default)]
pub(crate) struct KeyInterner {
    // bounded: by the table, with names of at most MAX_NAME_BYTES bytes.
    /// Each tells whether this document has used it.
    names: NameTable<bool>,
    /// What the placed keys of a name share. A table of its own, so that a
    /// reader that keeps no places has nothing to carry for it.
    // bounded: as `names`.
    thin: NameTable<ThinName>,
    /// The bytes that new names took since [`Self::take_new_bytes`].
    new_bytes: usize,
}

impl KeyInterner {
    /// The key for `name`, shared with earlier occurrences.
    pub(crate) fn key(&mut self, name: &str) -> Key {
        if let Some(keyword) = Key::keyword(name) {
            return keyword;
        }
        if name.len() <= MAX_NAME_BYTES
            && let Some((shared, is_used)) = self.names.get_mut(name)
        {
            // What an earlier document left counts as if it were made here.
            if !std::mem::replace(is_used, true) {
                self.new_bytes += ItemMemory::shared(name.len());
            }
            return shared.clone();
        }
        let shared = self.new_key(Key::new(name));
        if name.len() <= MAX_NAME_BYTES {
            self.names.insert(shared.clone(), true, name.len());
        }
        shared
    }

    /// The key for `name`, written at `place`.
    pub(crate) fn placed_key(&mut self, name: &str, place: DocumentPosition) -> Key {
        if let Some((_, thin)) = self.thin.get(name) {
            return Key::thin_at(thin, place);
        }
        let key = self.key(name);
        let key = self.place(key, place);
        if name.len() <= MAX_NAME_BYTES
            && let Some(thin) = key.thin()
        {
            // Short names, whose text is mostly that of `names`: not counted again.
            self.thin.insert(key.clone(), Arc::clone(thin), 0);
        }
        key
    }

    /// `key`, which was made for its place in the document.
    pub(crate) fn new_key(&mut self, key: Key) -> Key {
        if key.shared().is_some() {
            self.new_bytes += ItemMemory::shared(key.len());
        }
        key
    }

    /// `key` at `place`.
    pub(crate) fn place(&mut self, key: Key, place: DocumentPosition) -> Key {
        let key = key.placed(place);
        self.new_bytes += key.place_bytes();
        key
    }

    /// The bytes of memory that names took since this was last asked. A name
    /// that repeats takes none.
    pub(crate) const fn take_new_bytes(&mut self) -> usize {
        std::mem::replace(&mut self.new_bytes, 0)
    }

    /// The names for another document, or none when they are too many. What
    /// placed keys share is made again, so that a document counts the same
    /// after any other.
    pub(crate) fn recycled(self) -> Self {
        Self {
            names: self
                .names
                .recycled()
                .with_values(|is_used| *is_used = false),
            thin: NameTable::default(),
            new_bytes: 0,
        }
    }
}
