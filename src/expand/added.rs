//! [`AddedText`] — the text that expansion adds to one item.

use std::cell::Cell;

use super::context::concat;
use super::halt::{Expanded, Halt};
use crate::memory::ItemMemory;
use crate::reader::ResourceLimit;

/// Counts the text that one attempt to expand an item adds to it, and the
/// memory for all of its new text.
#[derive(Debug)]
pub(crate) struct AddedText<'m> {
    limit: usize,
    bytes: Cell<usize>,
    pub(super) memory: &'m ItemMemory,
}

impl<'m> AddedText<'m> {
    pub(crate) const fn new(limit: usize, memory: &'m ItemMemory) -> Self {
        Self {
            limit,
            bytes: Cell::new(0),
            memory,
        }
    }

    /// `head` and `tail`, which the document has as `written`. A
    /// [`Self::check`] has to follow.
    pub(super) fn joined(&self, head: &str, tail: &str, written: &str) -> Expanded<String> {
        self.memory.hold(head.len() + tail.len())?;
        Ok(self.count(concat(head, tail), written))
    }

    /// The text that `resolve` makes of `written` and a base of `base` bytes. A
    /// [`Self::check`] has to follow.
    pub(super) fn resolved(
        &self,
        base: usize,
        written: &str,
        resolve: impl FnOnce() -> Expanded<String>,
    ) -> Expanded<String> {
        let most = base + written.len();
        self.memory.hold(most)?;
        let resolved = resolve()?;
        self.memory.hold(resolved.capacity())?;
        self.memory.release(most);
        Ok(self.count(resolved, written))
    }

    /// Count what `expanded` has more than the text `written` that it was
    /// made of.
    fn count(&self, expanded: String, written: &str) -> String {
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
