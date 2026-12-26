//! Room on the stack for the recursive algorithms.
//!
//! Expansion and Context Processing follow the nesting of the document, and
//! a chain of remote contexts continues it from one document into the next.
//! Every nested value and context, and every term that another one builds
//! on, asks [`Stack::with_room`] first.

/// The stack of the thread that reads.
pub(crate) struct Stack;

impl Stack {
    /// The room below which the stack grows. It holds the steps from one
    /// call of [`Self::with_room`] to the next, which take at most 21 KiB in
    /// a build without optimization. It does not depend on the nesting:
    /// what copies or drops nested values stops recursing at half of it.
    const ROOM: usize = 128 * 1024;

    /// What the stack grows by. Memory is used only where the stack
    /// reaches, and is released on return.
    const SEGMENT: usize = 4 * 1024 * 1024;

    /// Whether code that recurses without asking for room has to stop. It
    /// has to if what is left is not known.
    #[inline]
    pub(crate) fn is_low() -> bool {
        stacker::remaining_stack().is_none_or(|left| left < Self::ROOM / 2)
    }

    /// Run `step` with room for it.
    #[inline]
    pub(crate) fn with_room<R>(step: impl FnOnce() -> R) -> R {
        stacker::maybe_grow(Self::ROOM, Self::SEGMENT, step)
    }
}
