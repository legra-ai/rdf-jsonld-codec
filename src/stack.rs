//! Room on the stack for the recursive algorithms.
//!
//! Expansion and Context Processing follow the nesting of the document, and
//! a chain of remote contexts continues it from one document into the next.
//! Every nested value and context asks [`Stack::with_room`] first.

/// The stack of the thread that reads.
pub(crate) struct Stack;

impl Stack {
    /// The room below which the stack grows. It holds the steps from one
    /// call of [`Self::with_room`] to the next, and copying or dropping a
    /// value nested as deep as [`crate::ReadLimits::MAX_DEPTH`], which takes
    /// about 1 KiB for each level in a build without optimization.
    const ROOM: usize = 640 * 1024;

    /// What the stack grows by. Memory is used only where the stack
    /// reaches, and is released on return.
    const SEGMENT: usize = 4 * 1024 * 1024;

    /// Run `step` with room for it and for what it drops.
    #[inline]
    pub(crate) fn with_room<R>(step: impl FnOnce() -> R) -> R {
        stacker::maybe_grow(Self::ROOM, Self::SEGMENT, step)
    }
}
