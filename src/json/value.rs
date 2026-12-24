use super::JsonObject;

/// One JSON value tree, used for bounded JSON-LD items and contexts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum JsonValue {
    Null,
    Boolean(bool),
    Number(f64),
    /// See [`super::JsonEvent::Integer`].
    Integer(Box<str>),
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
        matches!(
            self,
            Self::Boolean(_) | Self::Number(_) | Self::Integer(_) | Self::String(_)
        )
    }

    /// The first integer in this value that a double does not equal.
    pub(crate) fn inexact_integer(&self) -> Option<&str> {
        match self {
            Self::Integer(digits) => (!Self::is_exact(digits)).then_some(digits),
            Self::Array(items) => items.iter().find_map(Self::inexact_integer),
            Self::Object(members) => members
                .iter()
                .find_map(|(_, value)| value.inexact_integer()),
            Self::Null | Self::Boolean(_) | Self::Number(_) | Self::String(_) => None,
        }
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
