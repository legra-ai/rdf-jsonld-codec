//! Interning of the member names a document repeats on every node.

use std::collections::HashSet;
use std::hash::BuildHasherDefault;
use std::sync::Arc;

use super::Key;
use super::fx::FxHasher;
use crate::budget::Retained;

/// Most interned names; beyond it the table restarts empty.
const MAX_NAMES: usize = 1024;

/// Longest name worth interning; longer names are allocated per use.
const MAX_NAME_BYTES: usize = 128;

/// Hands out shared [`Key`]s so a name seen before costs no allocation.
#[derive(Default)]
pub(crate) struct KeyInterner {
    // bounded: at most MAX_NAMES names of at most MAX_NAME_BYTES bytes.
    names: HashSet<Arc<str>, BuildHasherDefault<FxHasher>>,
    /// Bytes of the interned names.
    text: usize,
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
        if let Some(shared) = self.names.get(name) {
            return Key::from(Arc::clone(shared));
        }
        if self.names.len() == MAX_NAMES {
            self.names.clear();
            self.text = 0;
        }
        let shared: Arc<str> = Arc::from(name);
        self.names.insert(Arc::clone(&shared));
        self.text += name.len();
        Key::from(shared)
    }

    /// The names for another document, or none when they are too many.
    pub(super) fn recycled(self) -> Self {
        if Retained::allows(self.names.capacity(), self.text) {
            self
        } else {
            Self::default()
        }
    }
}
