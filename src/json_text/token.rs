//! [`JsonToken`] — one token of a JSON text.

use std::fmt;

use rdf_structural_model::DocumentPosition;

/// One token of a JSON text. Commas and colons are not tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonToken {
    StartObject,
    StartArray,
    /// The end of the innermost object or array.
    End,
    /// The name of a member, without its escapes.
    Name(String),
    /// A string value, without its escapes.
    String(String),
    Number(JsonNumber),
    Boolean(bool),
    Null,
}

/// A number, as the document writes it: `1.50` is not `1.5`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JsonNumber(String);

impl JsonNumber {
    pub(super) fn new(text: String) -> Self {
        Self(text)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for JsonNumber {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A token and where it starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedToken {
    pub token: JsonToken,
    pub start: DocumentPosition,
}
