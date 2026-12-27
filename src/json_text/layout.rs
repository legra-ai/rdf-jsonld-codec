//! [`JsonLayout`] — JSON with the line breaks of the document writer.

use super::{JsonText, JsonToken};
use crate::document_writer::{Container, Layout, Token};

/// Lays out one JSON text by the rules of
/// [`DocumentWriter`](crate::DocumentWriter).
///
/// Each member of an object and each item of an array has a line of its own,
/// two spaces further in. What fits on one line of 120 characters stays on it:
/// an array of plain values, and an object that has only keywords, `id` and
/// `type`, with plain values or arrays of them. `id` and `type` are what most
/// contexts call `@id` and `@type`.
///
/// It writes the tokens in the order they come, and strings, names and numbers
/// as they are written. There is no line end after the text.
///
/// It does no I/O: the text waits for [`Self::take`]. Take it when
/// [`Self::len`] is more than you want to hold. One line may be held back
/// until its end is known, so take the text once more after the last token.
#[derive(Debug, Default)]
pub struct JsonLayout {
    layout: Layout,
    invisible_as_codes: bool,
}

impl JsonLayout {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Write a code such as `\u200B` for each character of
    /// [`InvisibleCharacters`](rdf_canonical_form::InvisibleCharacters) that a
    /// string or name has as it is. Nobody would see it otherwise. Off by
    /// default.
    ///
    /// The JSON has the same values. All else stays as it is written, also the
    /// way that existing escapes are spelt.
    #[must_use]
    pub const fn with_invisible_as_codes(mut self) -> Self {
        self.invisible_as_codes = true;
        self
    }

    fn written(&self, text: JsonText) -> String {
        if self.invisible_as_codes {
            text.with_invisible_as_codes().into_written()
        } else {
            text.into_written()
        }
    }

    /// Write one token. Together they have to be those of one JSON text, as a
    /// [`JsonTokenReader`](super::JsonTokenReader) gives them.
    pub fn put(&mut self, token: JsonToken) {
        let token = match token {
            JsonToken::StartObject => Token::Start(Container::Object),
            JsonToken::StartArray => Token::Start(Container::Array),
            JsonToken::End => Token::End,
            JsonToken::Name(name) => {
                let value = name.value();
                let is_keyword = value.starts_with('@') || matches!(&*value, "id" | "type");
                drop(value);
                Token::Key {
                    text: self.written(name),
                    is_keyword,
                }
            }
            JsonToken::String(text) => Token::Scalar(self.written(text)),
            JsonToken::Number(number) => Token::Scalar(number.to_string()),
            JsonToken::Boolean(value) => Token::Scalar(value.to_string()),
            JsonToken::Null => Token::Scalar("null".to_owned()),
        };
        self.layout.put(token);
    }

    /// The bytes that [`Self::take`] would give.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.layout.len()
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Take the text so far.
    pub fn take(&mut self) -> String {
        self.layout.take()
    }
}
