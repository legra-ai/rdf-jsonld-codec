//! [`IgnoredIndexes`] — the indexes of a document, which are no data.

use std::cell::Cell;

use rdf_structural_model::DocumentPosition;

use crate::json::Key;

/// The indexes that a reader left out, as JSON-LD 1.1 prescribes: they help
/// programs to find a value in the JSON, and say nothing about it.
///
/// An index is an `@index` member, or a key of a map with
/// `"@container": "@index"`. A property-valued index becomes a statement, so it
/// counts only where its value is empty. `@none` is no index.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IgnoredIndexes {
    count: u64,
    first: Option<DocumentPosition>,
}

impl IgnoredIndexes {
    /// How many there are.
    #[must_use]
    pub const fn count(self) -> u64 {
        self.count
    }

    /// Where the name of the first one starts.
    #[must_use]
    pub const fn first(self) -> Option<DocumentPosition> {
        self.first
    }

    /// Members are expanded in the order of their names, so the first one can
    /// come later.
    fn with(self, name: &Key) -> Self {
        let first = [self.first, name.place()]
            .into_iter()
            .flatten()
            .min_by_key(|place| place.byte_offset());
        Self {
            count: self.count + 1,
            first,
        }
    }
}

/// Counts the indexes in one attempt to expand a part of the document. A part
/// that has to wait for a remote context is expanded again, so the result
/// counts only if the attempt succeeds.
#[derive(Debug, Default)]
pub(crate) struct IndexTally(Cell<IgnoredIndexes>);

impl IndexTally {
    pub(crate) const fn new(so_far: IgnoredIndexes) -> Self {
        Self(Cell::new(so_far))
    }

    pub(crate) fn add(&self, name: &Key) {
        self.0.set(self.0.get().with(name));
    }

    pub(crate) const fn total(&self) -> IgnoredIndexes {
        self.0.get()
    }
}
