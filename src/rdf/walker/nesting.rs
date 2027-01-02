//! [`Nesting`] — how deep the nodes of an item nest while it is walked.

use super::frame::{NodeFrame, RareParts};
use super::{RdfWalker, Task};
use crate::json::JsonObject;

/// The nodes that are open at the same time, because each is in another one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Nesting {
    levels: usize,
    /// Whether a graph that a term implies is around some of these nodes.
    is_in_graph: bool,
}

impl Nesting {
    /// A generated blank node label.
    const LABEL: usize = 24;

    /// These nodes, in a graph that a term implies.
    pub(crate) const fn in_graph(self) -> Self {
        Self {
            is_in_graph: true,
            ..self
        }
    }

    /// These nodes, found in `object`, or `other` if they are more. A value or a
    /// list is no node itself.
    pub(crate) fn within(self, object: &JsonObject, other: Self) -> Self {
        let mut levels = self.levels + usize::from(self.is_in_graph);
        // In a value or a list object, that name comes after all others.
        let is_node = || !matches!(object.last_name(), Some("@value" | "@list"));
        debug_assert_eq!(
            is_node(),
            !object.contains_key("@value") && !object.contains_key("@list")
        );
        // Most objects are beside one that nests as deep.
        if levels >= other.levels && is_node() {
            levels += 1;
        }
        Self {
            levels: levels.max(other.levels),
            is_in_graph: other.is_in_graph,
        }
    }

    /// Whichever are more.
    pub(crate) fn or(self, other: Self) -> Self {
        Self {
            levels: self.levels.max(other.levels),
            is_in_graph: self.is_in_graph || other.is_in_graph,
        }
    }

    /// The most that they take, also while a stack moves to a larger place.
    pub(crate) const fn bytes(self) -> usize {
        // Each has a task of its own and one for its values.
        Self::stack_bytes::<NodeFrame>(self.levels)
            + Self::stack_bytes::<Task>(2 * self.levels)
            + self.levels * (size_of::<RareParts>() + Self::LABEL)
    }

    const fn stack_bytes<T>(count: usize) -> usize {
        if count <= RdfWalker::FEW_FRAMES {
            return count * size_of::<T>();
        }
        // It doubles, and has the old place too until it has moved.
        let room = count.next_power_of_two();
        (room + room / 2) * size_of::<T>()
    }
}
