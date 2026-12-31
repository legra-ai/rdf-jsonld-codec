//! [`ContextSteps`] — how much work the contexts of a document may be.

use std::cell::Cell;

use crate::expand::halt::{Expanded, Halt};
use crate::limits::ReadLimits;
use crate::reader::ResourceLimit;

/// The steps of context processing, as they are taken. Each takes about as
/// long as the definition of a term.
///
/// By default an item may take [`Self::PER_BYTE`] steps for each of its bytes,
/// and what the document has left of [`Self::FREE`]. An item with fewer steps
/// fills that up again, but not beyond it. So a stream can be of any length,
/// and does not save up for an item that takes hours.
pub(crate) struct ContextSteps {
    /// What the caller said, for the whole document.
    fixed: Option<usize>,
    /// What the current item may take, or the document if that is fixed.
    limit: usize,
    taken: Cell<usize>,
    /// What the items before took.
    before: usize,
    /// Whether the bytes to come are of another item.
    is_finished: bool,
    /// The definitions that wait for one that they build on.
    waiting: Cell<usize>,
}

impl ContextSteps {
    /// What a document of any size may take.
    const FREE: usize = 1 << 20;
    /// What each byte adds to that. The definition of a term takes 8 bytes or
    /// more, so only contexts that apply again and again need this many.
    const PER_BYTE: usize = 2;
    /// The bytes of text that take a step.
    const TEXT: usize = 256;

    pub(crate) fn new(fixed: Option<usize>) -> Self {
        Self {
            fixed,
            limit: fixed.unwrap_or(Self::FREE),
            taken: Cell::new(0),
            before: 0,
            is_finished: false,
            waiting: Cell::new(0),
        }
    }

    /// Before an item, or a part of it, of which `bytes` were not counted yet.
    pub(crate) fn begin(&mut self, bytes: usize) {
        if self.fixed.is_some() || bytes == 0 {
            return;
        }
        if self.is_finished {
            self.is_finished = false;
            let taken = self.taken.take();
            self.before = self.before.saturating_add(taken);
            self.limit = (self.limit - taken).min(Self::FREE);
        }
        let more = bytes.saturating_mul(Self::PER_BYTE);
        self.limit = self.limit.saturating_add(more);
    }

    /// The item is done. Those that were read along with it use what is left.
    pub(crate) fn finish(&mut self) {
        self.is_finished = true;
    }

    /// Take `steps`, if there are that many.
    #[inline]
    pub(super) fn take(&self, steps: usize) -> Expanded<()> {
        let taken = self.taken.get().saturating_add(steps);
        if taken > self.limit {
            return Err(Halt::Limit(ResourceLimit::ContextSteps {
                // What the whole document could take until here.
                limit: self.before.saturating_add(self.limit),
            }));
        }
        self.taken.set(taken);
        Ok(())
    }

    /// Take the steps for `bytes` of text.
    #[inline]
    pub(super) fn take_text(&self, bytes: usize) -> Expanded<()> {
        self.take(bytes / Self::TEXT)
    }

    /// Run `define` while the definition of another term waits for it. All
    /// that wait count, also those of the contexts around this one.
    pub(super) fn behind<T>(&self, define: impl FnOnce() -> Expanded<T>) -> Expanded<T> {
        let waiting = self.waiting.get() + 1;
        let limit = ReadLimits::MAX_TERM_CHAIN;
        if waiting == limit {
            return Err(Halt::Limit(ResourceLimit::TermChain { limit }));
        }
        self.waiting.set(waiting);
        let result = define();
        self.waiting.set(waiting - 1);
        result
    }

    /// The steps that `process` takes, with its result.
    pub(super) fn of<T>(&self, process: impl FnOnce() -> T) -> (T, usize) {
        let before = self.taken.get();
        let result = process();
        (result, self.taken.get() - before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: usize = ContextSteps::FREE;
    const PER_BYTE: usize = ContextSteps::PER_BYTE;

    fn limit(steps: &ContextSteps, taken: usize) -> Option<usize> {
        match steps.take(taken) {
            Err(Halt::Limit(ResourceLimit::ContextSteps { limit })) => Some(limit),
            _ => None,
        }
    }

    #[test]
    fn a_stream_of_any_length_within_the_rate() {
        let mut steps = ContextSteps::new(None);
        for _ in 0..100_000 {
            steps.begin(1000);
            assert!(steps.take(1000 * PER_BYTE).is_ok());
            steps.finish();
        }
        // Nothing was saved, and nothing of the free steps used.
        steps.begin(1);
        let before = 100_000 * 1000 * PER_BYTE;
        let most = FREE + PER_BYTE;
        assert_eq!(limit(&steps, most + 1), Some(before + most));
    }

    #[test]
    fn a_stream_does_not_save_up() {
        let mut steps = ContextSteps::new(None);
        for _ in 0..100 {
            steps.begin(1 << 30);
            steps.finish();
        }
        steps.begin(10);
        let most = FREE + 10 * PER_BYTE;
        assert!(steps.take(most).is_ok());
        assert_eq!(limit(&steps, 1), Some(most));
    }

    /// The bytes of items that are read together count for all of them, and
    /// those of a context that is loaded for an item count for that item.
    #[test]
    fn items_that_are_read_together() {
        let mut steps = ContextSteps::new(None);
        steps.begin(FREE);
        steps.finish();
        steps.begin(0);
        steps.begin(FREE);
        assert!(steps.take(FREE + FREE * PER_BYTE).is_ok());
        let mut steps = ContextSteps::new(None);
        steps.begin(FREE);
        steps.begin(FREE);
        assert!(steps.take(FREE + 2 * FREE * PER_BYTE).is_ok());
        assert!(limit(&steps, 1).is_some());
    }

    #[test]
    fn what_a_caller_says_is_exact() {
        let mut steps = ContextSteps::new(Some(5));
        for _ in 0..5 {
            steps.begin(1000);
            assert!(steps.take(1).is_ok());
            steps.finish();
        }
        assert_eq!(limit(&steps, 1), Some(5));
    }
}
