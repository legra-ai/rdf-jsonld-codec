//! [`ItemMemory`] — what one item takes of memory.

use std::cell::Cell;

use crate::json::JsonValue;
use crate::rdf::{Nesting, Waiting};
use crate::reader::ResourceLimit;

/// What a parsed item takes, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Parsed {
    bytes: usize,
    /// What of it is names.
    names: usize,
}

impl Parsed {
    pub(crate) const fn bytes(self) -> usize {
        self.bytes
    }

    /// What this and `other` take together.
    pub(crate) const fn with(self, other: Self) -> Self {
        Self {
            bytes: self.bytes + other.bytes,
            names: self.names + other.names,
        }
    }
}

/// Counts the memory of one item, parsed and expanded, against a limit.
///
/// Whoever takes memory for the item says so first, so that too much is never
/// taken. What is counted is what is asked of the allocator, or a little more
/// where that depends on the order of names.
#[derive(Debug)]
pub(crate) struct ItemMemory {
    limit: usize,
    held: Cell<usize>,
    /// What writing the largest JSON literal of the item takes.
    literal: Cell<usize>,
    /// What of it is names, which the expanded form can share.
    names: Cell<usize>,
    /// The most that waits in one list while it is walked.
    waiting: Cell<Waiting>,
    /// The nodes that are open at the same time while the item is walked.
    nesting: Cell<Nesting>,
    /// The most that was ever held.
    #[cfg(test)]
    peak: Cell<usize>,
}

impl ItemMemory {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            limit,
            held: Cell::new(0),
            literal: Cell::new(0),
            names: Cell::new(0),
            waiting: Cell::new(Waiting::default()),
            nesting: Cell::new(Nesting::default()),
            #[cfg(test)]
            peak: Cell::new(0),
        }
    }

    pub(crate) const fn limit(&self) -> usize {
        self.limit
    }

    pub(crate) const fn is_limited(&self) -> bool {
        self.limit < usize::MAX
    }

    pub(crate) const fn held(&self) -> usize {
        self.held.get()
    }

    #[cfg(test)]
    pub(crate) const fn peak(&self) -> usize {
        self.peak.get()
    }

    /// What the item holds before it is expanded.
    pub(crate) const fn parsed(&self) -> Parsed {
        Parsed {
            bytes: self.held.get(),
            names: self.names.get(),
        }
    }

    /// Go on with an item that is parsed so far.
    pub(crate) fn restart(&self, parsed: Parsed) {
        self.held.set(parsed.bytes);
        self.names.set(parsed.names);
        self.literal.set(0);
        self.waiting.set(Waiting::default());
        self.nesting.set(Nesting::default());
    }

    /// Go back to `bytes`, for all that was held since is dropped: the value
    /// expands to null. Names that were expanded for it stay in the memo, which has
    /// a fixed limit of its own.
    pub(crate) fn back_to(&self, bytes: usize) {
        self.held.set(bytes);
    }

    /// One JSON literal takes `bytes` while it is written, after expansion.
    pub(crate) fn expect_literal(&self, bytes: usize) {
        self.literal.set(self.literal.get().max(bytes));
    }

    /// Begin a list, whose items are expanded next. [`Self::end_list`] takes the
    /// answer.
    pub(crate) fn begin_list(&self) -> Waiting {
        self.waiting.take()
    }

    /// End the list of `items`, before which `other` was found to wait.
    pub(crate) fn end_list(&self, other: Waiting, items: &[JsonValue]) {
        let inner = self.waiting.get();
        self.waiting
            .set(Waiting::items_of(items).with(inner).or(other));
    }

    /// Begin an object, whose members are expanded next. [`Self::end_object`] takes
    /// the answer.
    #[inline]
    pub(crate) fn begin_object(&self) -> Nesting {
        self.nesting.take()
    }

    /// End an object that expands to `expanded`, before which `other` was found.
    #[inline]
    pub(crate) fn end_object(&self, other: Nesting, expanded: &JsonValue) {
        self.nesting.set(match expanded {
            JsonValue::Object(object) => self.nesting.get().within(object, other),
            // What was in a set is where the set was.
            _ => self.nesting.get().or(other),
        });
    }

    /// A term implies a graph around the value that was expanded last.
    pub(crate) fn imply_graph(&self) {
        self.nesting.set(self.nesting.get().in_graph());
    }

    /// Fail when the expanded form of `parsed` cannot be made into statements.
    /// By then `parsed` is dropped.
    pub(crate) fn finish(&self, parsed: Parsed) -> Result<(), ResourceLimit> {
        self.release(parsed.bytes.saturating_sub(parsed.names));
        self.hold(
            self.literal
                .get()
                .saturating_add(self.waiting.get().bytes())
                .saturating_add(self.nesting.get().bytes()),
        )
    }

    /// Hold `bytes` more for new names.
    #[inline]
    pub(crate) fn hold_names(&self, bytes: usize) -> Result<(), ResourceLimit> {
        self.hold(bytes)?;
        self.names.set(self.names.get() + bytes);
        Ok(())
    }

    /// Hold `bytes` more. The caller takes them after this.
    #[inline]
    pub(crate) fn hold(&self, bytes: usize) -> Result<(), ResourceLimit> {
        let held = self.held.get().saturating_add(bytes);
        if held > self.limit {
            return Err(self.exceeded());
        }
        self.held.set(held);
        #[cfg(test)]
        self.peak.set(self.peak.get().max(held));
        Ok(())
    }

    #[cold]
    #[inline(never)]
    pub(crate) const fn exceeded(&self) -> ResourceLimit {
        ResourceLimit::ItemMemory { limit: self.limit }
    }

    /// Give back `bytes` that were held.
    #[inline]
    pub(crate) fn release(&self, bytes: usize) {
        self.held.set(self.held.get().saturating_sub(bytes));
    }

    /// Make room in `list` for `more` entries. While it moves to a larger place,
    /// the smaller one is held too.
    #[inline]
    pub(crate) fn grow<T>(&self, list: &mut Vec<T>, more: usize) -> Result<(), ResourceLimit> {
        if list.capacity() - list.len() >= more {
            return Ok(());
        }
        self.move_list(list, more)
    }

    #[inline(never)]
    fn move_list<T>(&self, list: &mut Vec<T>, more: usize) -> Result<(), ResourceLimit> {
        const FEWEST: usize = 4;
        let old = list.capacity();
        let new = (list.len() + more).max(2 * old).max(FEWEST);
        self.hold(new * size_of::<T>())?;
        list.reserve_exact(new - list.len());
        self.release(old * size_of::<T>());
        Ok(())
    }

    /// Give back the place of `list`, whose entries are elsewhere.
    pub(crate) fn release_list<T>(&self, list: &Vec<T>) {
        self.release(list.capacity() * size_of::<T>());
    }

    /// Hold a shared text of `length` bytes, which is made of a string.
    pub(crate) fn hold_shared(&self, length: usize) -> Result<(), ResourceLimit> {
        self.hold(Self::shared(length) + length)?;
        self.release(length);
        Ok(())
    }

    /// What an `Arc<str>` of `length` bytes takes: two counts and the text.
    pub(crate) const fn shared(length: usize) -> usize {
        (size_of::<[usize; 2]>() + length).next_multiple_of(align_of::<usize>())
    }
}
