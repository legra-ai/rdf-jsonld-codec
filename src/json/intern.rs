//! Interning of the member names a document repeats on every node.

use super::{Key, NameTable};

/// Longest name worth interning; longer names are allocated per use.
const MAX_NAME_BYTES: usize = 128;

/// Hands out shared [`Key`]s so a name seen before costs no allocation.
#[derive(Default)]
pub(crate) struct KeyInterner {
    // bounded: by the table, with names of at most MAX_NAME_BYTES bytes.
    names: NameTable<()>,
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
        if let Some((shared, ())) = self.names.get(name) {
            return shared.clone();
        }
        let shared = Key::new(name);
        self.names.insert(shared.clone(), (), name.len());
        shared
    }

    /// The names for another document, or none when they are too many.
    pub(super) fn recycled(self) -> Self {
        Self {
            names: self.names.recycled(),
        }
    }
}
