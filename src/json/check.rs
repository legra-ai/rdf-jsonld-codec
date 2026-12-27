//! Whether a text is one JSON string or number.

use std::borrow::Cow;

use super::error::{JsonSyntaxError, JsonSyntaxReason};
use super::scan::{self, Partial, Scan, StringToken};

impl JsonSyntaxError {
    /// The value of a JSON string with its quotes. Refuse any other text.
    pub(crate) fn check_string(text: &str) -> Result<Cow<'_, str>, Self> {
        let invalid = |reason, at| Self::Invalid {
            offset: at as u64,
            reason,
        };
        if !text.starts_with('"') {
            return Err(invalid(JsonSyntaxReason::UnexpectedByte, 0));
        }
        let (value, end) = match scan::string(text.as_bytes(), true, &mut Partial::default()) {
            Scan::Done(StringToken::Plain { length }, end) => {
                (Cow::Borrowed(&text[1..=length]), end)
            }
            Scan::Done(StringToken::Decoded(value), end) => (Cow::Owned(value), end),
            Scan::Invalid(reason, at) => return Err(invalid(reason, at)),
            Scan::Incomplete => return Err(Self::UnexpectedEof),
        };
        if end < text.len() {
            return Err(invalid(JsonSyntaxReason::TrailingContent, end));
        }
        Ok(value)
    }

    /// Refuse a text that is not a JSON number.
    pub(crate) fn check_number(text: &str) -> Result<(), Self> {
        if scan::valid_number(text.as_bytes()) {
            return Ok(());
        }
        Err(Self::Invalid {
            offset: 0,
            reason: JsonSyntaxReason::InvalidNumber,
        })
    }
}
