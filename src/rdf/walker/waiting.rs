//! [`Waiting`] — what a list keeps of its items until all its cells are written.

use super::list::Waiter;
use super::{List, Reference};
use crate::json::JsonValue;

/// The nodes and lists that wait at the same time for their turn to be walked,
/// because the cells of the list around them come first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Waiting {
    count: usize,
    /// The nodes that keep their identity: those with an identifier, and the last
    /// few.
    kept: usize,
}

impl Waiting {
    /// The items of one list.
    pub(crate) fn items_of(list: &[JsonValue]) -> Self {
        let mut waiting = Self::default();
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
                waiting.count += 1;
                waiting.kept += usize::from(has_id && !is_list);
            }
        }
        waiting.kept += list.len().min(List::FEW);
        waiting
    }

    /// How many wait, and how many nodes among them keep their identity.
    pub(super) const fn counts(self) -> (usize, usize) {
        (self.count, self.kept)
    }

    /// These, while `inner` wait for their turn too.
    pub(crate) const fn with(self, inner: Self) -> Self {
        Self {
            count: self.count + inner.count,
            kept: self.kept + inner.kept,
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
        self.count * size_of::<Waiter>() + self.kept * size_of::<Reference>()
    }
}
