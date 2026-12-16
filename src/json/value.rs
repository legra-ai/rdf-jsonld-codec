use std::collections::BTreeMap;

use super::Key;

/// A JSON object with members in UTF-8 key order; a repeated key keeps its
/// last value.
pub(crate) type JsonObject = BTreeMap<Key, JsonValue>;

/// One JSON value tree, used for bounded JSON-LD items and contexts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JsonValue {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(JsonObject),
}

impl JsonValue {
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn as_object(&self) -> Option<&JsonObject> {
        match self {
            Self::Object(object) => Some(object),
            _ => None,
        }
    }

    pub(crate) fn is_scalar(&self) -> bool {
        matches!(self, Self::Boolean(_) | Self::Number(_) | Self::String(_))
    }

    /// The value itself when it is an array, otherwise a one-item array.
    pub(crate) fn into_array(self) -> Vec<JsonValue> {
        match self {
            Self::Array(items) => items,
            other => vec![other],
        }
    }

    /// Borrow the items of an array, or the value as a single item.
    pub(crate) fn items(&self) -> &[JsonValue] {
        match self {
            Self::Array(items) => items,
            other => std::slice::from_ref(other),
        }
    }

    /// Approximate retained size, used for item and context budgets.
    pub(crate) fn weight(event_payload: usize) -> usize {
        event_payload + 16
    }
}
