use std::fmt;

use super::{JsonArray, JsonObject, Key};

/// One JSON value tree, used for bounded JSON-LD items and contexts.
///
/// A document can nest values deeper than the stack is long. So comparing
/// and writing a value work without recursion, and dropping and copying one
/// recurse only while there is stack for it.
pub(crate) enum JsonValue {
    Null,
    Boolean(bool),
    Number(f64),
    /// See [`super::JsonEvent::Integer`].
    Integer(String),
    String(String),
    Array(JsonArray),
    Object(JsonObject),
}

impl JsonValue {
    pub(crate) fn array(items: Vec<Self>) -> Self {
        Self::Array(items.into())
    }

    /// An object from members in document order; the last of repeated names
    /// wins.
    pub(crate) fn object(members: Vec<(Key, Self)>) -> Self {
        Self::Object(JsonObject::from_members(members))
    }

    /// This local context, made cheap to copy: contexts nest in one another
    /// and are copied at each level.
    pub(crate) fn into_shared_context(self) -> Self {
        match self {
            Self::Object(context) => Self::Object(context.into_shared()),
            Self::Array(contexts) => Self::array(
                contexts
                    .into_iter()
                    .map(|context| match context {
                        Self::Object(context) => Self::Object(context.into_shared()),
                        other => other,
                    })
                    .collect(),
            ),
            other => other,
        }
    }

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

    #[inline]
    pub(super) fn is_container(&self) -> bool {
        matches!(self, Self::Array(_) | Self::Object(_))
    }

    pub(crate) fn is_scalar(&self) -> bool {
        matches!(
            self,
            Self::Boolean(_) | Self::Number(_) | Self::Integer(_) | Self::String(_)
        )
    }

    /// The first integer in this value that a double does not equal.
    pub(crate) fn inexact_integer(&self) -> Option<&str> {
        self.descendants().find_map(|(_, value)| match value {
            Self::Integer(digits) if !Self::is_exact(digits) => Some(digits.as_str()),
            _ => None,
        })
    }

    /// Whether a double equals the integer that `digits` spell.
    pub(crate) fn is_exact(digits: &str) -> bool {
        digits
            .parse::<f64>()
            .is_ok_and(|value| value.is_finite() && format!("{value:.0}") == digits)
    }

    /// The value itself when it is an array, otherwise a one-item array.
    pub(crate) fn into_array(self) -> Vec<JsonValue> {
        match self {
            Self::Array(items) => items.into_vec(),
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

impl fmt::Debug for JsonValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.canonical())
    }
}
