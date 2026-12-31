//! [`Waiting`] — what a list keeps of its items until all its cells are written.

use super::{NodeFrame, RareParts, RdfWalker, Task};
use crate::json::JsonValue;

/// The nodes and lists that wait at the same time for their turn to be walked,
/// because the cells of the list around them come first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Waiting {
    nodes: usize,
    /// The nodes with parts that few have.
    rare: usize,
    lists: usize,
}

impl Waiting {
    /// The most bytes of a generated blank node label.
    const LABEL: usize = 24;

    /// The items of one list.
    pub(crate) fn items_of(list: &[JsonValue]) -> Self {
        let mut waiting = Self::default();
        for object in list.iter().filter_map(JsonValue::as_object) {
            if object.contains_key("@list") {
                waiting.lists += 1;
            } else if !object.contains_key("@value") && !object.is_reference() {
                waiting.nodes += 1;
                let mut names = object.keys();
                waiting.rare += usize::from(
                    names.any(|name| matches!(name.as_str(), "@graph" | "@included" | "@reverse")),
                );
            }
        }
        waiting
    }

    /// These, while `inner` wait for their turn too.
    pub(crate) const fn with(self, inner: Self) -> Self {
        Self {
            nodes: self.nodes + inner.nodes,
            rare: self.rare + inner.rare,
            lists: self.lists + inner.lists,
        }
    }

    /// Whichever takes more.
    pub(crate) fn or(self, other: Self) -> Self {
        if other.bytes() > self.bytes() {
            other
        } else {
            self
        }
    }

    /// The most that they take, also while a stack moves to a larger place.
    pub(crate) fn bytes(self) -> usize {
        let count = self.nodes + self.lists;
        Self::stack_bytes::<Task>(count)
            + Self::stack_bytes::<NodeFrame>(self.nodes)
            + self.rare * size_of::<RareParts>()
            + count * Self::LABEL
    }

    const fn stack_bytes<T>(count: usize) -> usize {
        if count <= RdfWalker::FEW_FRAMES {
            return 0;
        }
        // It doubles, and has the old place too until it has moved.
        let room = (count + RdfWalker::FEW_FRAMES).next_power_of_two();
        (room + room / 2) * size_of::<T>()
    }
}
