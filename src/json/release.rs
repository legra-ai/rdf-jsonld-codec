//! Dropping values that nest deeper than the stack is long.

use super::JsonValue;
use crate::stack::Stack;

/// Values to drop, taken out of the containers they were in.
///
/// Containers drop what is in them as any Rust value does, which is one
/// call within another for each level. Once little stack is left, the next
/// container drops the levels below it one after another instead.
#[derive(Default)]
pub(super) struct Release {
    // bounded: the containers of one bounded tree.
    pending: Vec<JsonValue>,
}

impl Release {
    /// Drop all that `detach` takes out of a container, if little stack is
    /// left. Otherwise the container drops it.
    #[inline]
    pub(super) fn if_due(detach: impl FnOnce(&mut Self)) {
        if Stack::is_low() {
            Self::run(detach);
        }
    }

    #[cold]
    fn run(detach: impl FnOnce(&mut Self)) {
        let mut release = Self::default();
        detach(&mut release);
        while let Some(value) = release.pending.pop() {
            match value {
                JsonValue::Array(items) => release.detach(items.into_vec().iter_mut()),
                JsonValue::Object(mut members) => members.detach(&mut release),
                _ => {}
            }
        }
    }

    /// Take the containers out of `values`.
    pub(super) fn detach<'a>(&mut self, values: impl Iterator<Item = &'a mut JsonValue>) {
        for value in values {
            if value.is_container() {
                self.pending.push(std::mem::replace(value, JsonValue::Null));
            }
        }
    }
}
