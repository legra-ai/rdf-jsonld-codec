//! [`JsonText`] — a string or a name as a document writes it.

use std::{borrow::Cow, fmt::Write as _};

use rdf_canonical_form::InvisibleCharacters;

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

    /// The same string, with a code such as `\u200B` for each of the
    /// [`InvisibleCharacters`] that the document writes as it is. All else,
    /// existing escapes included, stays as it is written.
    #[must_use]
    pub fn with_invisible_as_codes(self) -> Self {
        let mut written = String::new();
        let mut rest = self.0.as_str();
        // JSON has escapes of ASCII characters alone, so none of these is a
        // part of one. None has a short form here: JSON refuses a tab or a
        // line end that is not escaped.
        while let Some((position, invisible)) = InvisibleCharacters::first_in(rest) {
            written.push_str(&rest[..position]);
            write!(written, "{invisible}").expect("a String takes all text");
            rest = &rest[position + invisible.get().len_utf8()..];
        }
        if written.is_empty() {
            return self;
        }
        written.push_str(rest);
        Self(written)
    }

    pub(super) fn into_written(self) -> String {
        self.0
    }
}
