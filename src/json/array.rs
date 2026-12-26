//! JSON arrays that release what nests in them without recursion.

use std::ops::{Deref, DerefMut};

use super::JsonValue;
use super::release::Release;

/// The items of a JSON array.
#[derive(Clone, Default)]
pub(crate) struct JsonArray(Vec<JsonValue>);

impl JsonArray {
    pub(crate) fn into_vec(mut self) -> Vec<JsonValue> {
        std::mem::take(&mut self.0)
    }
}

impl From<Vec<JsonValue>> for JsonArray {
    fn from(items: Vec<JsonValue>) -> Self {
        Self(items)
    }
}

impl Deref for JsonArray {
    type Target = Vec<JsonValue>;

    fn deref(&self) -> &Vec<JsonValue> {
        &self.0
    }
}

impl DerefMut for JsonArray {
    fn deref_mut(&mut self) -> &mut Vec<JsonValue> {
        &mut self.0
    }
}

impl IntoIterator for JsonArray {
    type Item = JsonValue;
    type IntoIter = std::vec::IntoIter<JsonValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.into_vec().into_iter()
    }
}

impl<'a> IntoIterator for &'a JsonArray {
    type Item = &'a JsonValue;
    type IntoIter = std::slice::Iter<'a, JsonValue>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl Drop for JsonArray {
    #[inline]
    fn drop(&mut self) {
        if self.0.iter().any(JsonValue::is_container) {
            Release::if_due(|release| release.detach(self.0.iter_mut()));
        }
    }
}
