//! The number of a top-level node object in its document.

/// Which node object of the document a statement came from, in document
/// order.
///
/// A blank node that the document's syntax implied is mentioned only in
/// statements of one ordinal. A consumer that keeps such nodes together with
/// what they describe therefore knows when it has seen all of one.
///
/// Every node object at the top level has its own ordinal, and so has every
/// member of a `@graph` or `@included` unless a node object without `@id`, or
/// a list, is around it. Ordinals never go down; some may have no statement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeOrdinal(u64);

impl NodeOrdinal {
    /// The ordinal as a number.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    pub(super) const fn advance(&mut self) {
        self.0 += 1;
    }
}
