//! [`JsonTokenReader`] — the tokens of a JSON text, as they come.

use rdf_structural_model::DocumentPosition;
use tokio::io::AsyncRead;

use super::{JsonNumber, JsonText, JsonToken, PlacedToken};
use crate::json::JsonEvent;
use crate::reader::EventSource;
use crate::{DecodeError, ReadLimits};

/// Reads the tokens of one JSON text.
///
/// It checks that the text is JSON, and not that it is JSON-LD. A name that an
/// object has twice comes twice. A byte order mark at the start is passed over.
///
/// It reads from its source only when a token needs more bytes, and holds no
/// more than one token and its input window.
pub struct JsonTokenReader<R> {
    source: EventSource<R>,
    is_stopped: bool,
    failed_at: Option<DocumentPosition>,
}

impl<R: AsyncRead + Unpin> JsonTokenReader<R> {
    /// Of the `limits`, those for one token, for the depth and for the memory
    /// of the window count. The document can have any length.
    pub fn new(source: R, limits: ReadLimits) -> Self {
        Self {
            source: EventSource::of_text(source, &limits),
            is_stopped: false,
            failed_at: None,
        }
    }

    /// The next token, or `None` after the only value of the text.
    ///
    /// A call that is dropped before it completes loses nothing: the next one
    /// goes on where it was.
    ///
    /// # Errors
    ///
    /// [`DecodeError::Io`] and [`DecodeError::Json`], and after either of them
    /// [`DecodeError::Stopped`].
    pub async fn next_token(&mut self) -> Result<Option<PlacedToken>, DecodeError> {
        if self.is_stopped {
            return Err(DecodeError::Stopped);
        }
        match self.source.next().await {
            Ok(event) => Ok(event.map(|event| self.placed(event))),
            Err(error) => {
                self.is_stopped = true;
                self.failed_at = self.source.position_of(&error);
                Err(error)
            }
        }
    }

    fn placed(&mut self, event: JsonEvent) -> PlacedToken {
        let token = match event {
            JsonEvent::StartObject => JsonToken::StartObject,
            JsonEvent::StartArray => JsonToken::StartArray,
            JsonEvent::EndObject | JsonEvent::EndArray => JsonToken::End,
            JsonEvent::Key(_) => JsonToken::Name(self.text()),
            JsonEvent::String(_) => JsonToken::String(self.text()),
            JsonEvent::Number(_) | JsonEvent::Integer(_) => {
                JsonToken::Number(JsonNumber::of_lexer(self.source.last_text()))
            }
            JsonEvent::Boolean(value) => JsonToken::Boolean(value),
            JsonEvent::Null => JsonToken::Null,
        };
        let start = self.source.last_start();
        PlacedToken { token, start }
    }

    fn text(&self) -> JsonText {
        JsonText::of_lexer(self.source.last_text())
    }

    /// Where reading failed. `None` until then, and also when the source
    /// failed, which says nothing about the document.
    pub const fn error_position(&self) -> Option<DocumentPosition> {
        self.failed_at
    }
}
