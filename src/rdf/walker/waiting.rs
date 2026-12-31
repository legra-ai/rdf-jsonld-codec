//! [`Waiting`] — what a list keeps of its items until all its cells are written.

use super::list::Waiter;
use super::{List, Reference, Task};
use crate::json::JsonValue;

/// What the nodes and lists take that wait at the same time for their turn to be
/// walked, because the cells of the list around them come first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Waiting {
    /// The places for items that wait.
    items: usize,
    /// The places for identities that these keep.
    nodes: usize,
    /// The lists that they are items of, one in another.
    lists: usize,
}

impl Waiting {
    /// The items of one list. When few are left, each has a place, whatever it is:
    /// see [`List::FEW`].
    pub(crate) fn items_of(list: &[JsonValue]) -> Self {
        let (waiting, labelled) = Self::count(list);
        if waiting == 0 {
            return Self::default();
        }
        let few = 1 + list.len().min(List::FEW);
        Self {
            items: waiting.max(few),
            nodes: labelled + few,
            lists: 1,
        }
    }

    /// How many items of a list wait, and how many of them are nodes with an
    /// identifier.
    pub(super) fn count(list: &[JsonValue]) -> (usize, usize) {
        let (mut waiting, mut labelled) = (0, 0);
        for object in list.iter().filter_map(JsonValue::as_object) {
            let mut has_id = false;
            let mut is_list = false;
            let mut is_value = false;
            // Keywords come first.
            for name in object.keys().take_while(|name| name.starts_with('@')) {
                match name.as_str() {
                    "@id" => has_id = true,
                    "@list" => is_list = true,
                    "@value" => is_value = true,
                    _ => {}
                }
            }
            let is_reference = has_id && object.len() == 1;
            if !is_value && !is_reference {
                waiting += 1;
                labelled += usize::from(has_id && !is_list);
            }
        }
        (waiting, labelled)
    }

    /// These, while `inner` wait for their turn too.
    pub(crate) const fn with(self, inner: Self) -> Self {
        Self {
            items: self.items + inner.items,
            nodes: self.nodes + inner.nodes,
            lists: self.lists + inner.lists,
        }
    }

    /// Whichever takes more.
    pub(crate) const fn or(self, other: Self) -> Self {
        if other.bytes() > self.bytes() {
            other
        } else {
            self
        }
    }

    /// The most that they take.
    pub(crate) const fn bytes(self) -> usize {
        // The stack of tasks doubles, and has the old place too until it has moved.
        const LIST: usize = size_of::<List>() + 3 * size_of::<Task>();
        self.items * size_of::<Waiter>() + self.nodes * size_of::<Reference>() + self.lists * LIST
    }
}
