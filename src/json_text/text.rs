//! [`JsonText`] — a string or a name as a document writes it.

use std::borrow::Cow;

use crate::JsonSyntaxError;
use crate::json::write_string;

/// A string or a name, as the document writes it. `"\u00e9"` and `"é"` have the
/// same value, but they are not equal.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JsonText(String);

impl JsonText {
    /// A string from its text in a document, with the quotes.
    ///
    /// # Errors
    ///
    /// [`JsonSyntaxError::Invalid`] if it is not one JSON string.
    pub fn try_new(written: String) -> Result<Self, JsonSyntaxError> {
        JsonSyntaxError::check_string(&written)?;
        Ok(Self(written))
    }

    /// The string with this value, with no more escapes than JSON needs.
    #[must_use]
    pub fn of_value(value: &str) -> Self {
        let mut written = String::with_capacity(value.len() + 2);
        write_string(value, &mut written);
        Self(written)
    }

    /// One that the lexer has read.
    pub(super) fn of_lexer(written: String) -> Self {
        Self(written)
    }

    /// The text in the document, with the quotes.
    #[must_use]
    pub fn as_written(&self) -> &str {
        &self.0
    }

    /// The value, without escapes.
    #[must_use]
    pub fn value(&self) -> Cow<'_, str> {
        JsonSyntaxError::check_string(&self.0).expect("a JSON string checked before")
    }

    pub(super) fn into_written(self) -> String {
        self.0
    }
}
