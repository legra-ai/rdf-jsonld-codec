//! [`AddedText`] — the text that expansion adds to one item.

use std::cell::Cell;

use super::halt::{Expanded, Halt};
use crate::reader::ResourceLimit;

/// Counts the text that one attempt to expand an item adds to it.
#[derive(Debug)]
pub(crate) struct AddedText {
    limit: usize,
    bytes: Cell<usize>,
}

impl AddedText {
    pub(crate) const fn new(limit: usize) -> Self {
        Self {
            limit,
            bytes: Cell::new(0),
        }
    }

    /// Count what `expanded` has more than the text `written` that it was
    /// made of. A [`Self::check`] has to follow.
    pub(super) fn count(&self, expanded: String, written: &str) -> String {
        let added = expanded.len().saturating_sub(written.len());
        self.bytes.set(self.bytes.get().saturating_add(added));
        expanded
    }

    /// Fail when more was counted than the limit.
    #[inline]
    pub(super) fn check(&self) -> Expanded<()> {
        if self.bytes.get() > self.limit {
            return Err(Halt::Limit(ResourceLimit::ExpandedBytes {
                limit: self.limit,
            }));
        }
        Ok(())
    }
}
