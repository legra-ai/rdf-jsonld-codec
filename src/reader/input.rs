//! Incremental JSON events pulled from the caller's Tokio source.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

use super::DecodeError;
use crate::json::{JsonEvent, JsonLexer, LexerLimits, Step};
use crate::limit::{LimitReached, LimitedInput};

/// Largest read requested from the source per lexer refill. 2 KiB keeps the
/// lexer window, and so the reader's peak heap, below oxjsonld's.
const READ_SIZE: usize = 2 * 1024;

/// Reads bytes only when the lexer needs them, straight into its window.
pub(super) struct EventSource<R> {
    input: LimitedInput<R>,
    lexer: JsonLexer,
}

impl<R: AsyncRead + Unpin> EventSource<R> {
    pub(super) fn new(input: LimitedInput<R>, limits: LexerLimits) -> Self {
        Self {
            input,
            lexer: JsonLexer::new(limits),
        }
    }

    /// The next event, or `None` after the complete top-level value.
    pub(super) async fn next(&mut self) -> Result<Option<JsonEvent>, DecodeError> {
        loop {
            match self.lexer.next().map_err(DecodeError::Json)? {
                Step::Event(event) => return Ok(Some(event)),
                Step::End => return Ok(None),
                Step::NeedInput => self.fill().await?,
            }
        }
    }

    /// The next event already in the window, without reading: `None` when
    /// more input is needed, and an error at the end of the document.
    pub(super) fn buffered(&mut self) -> Result<Option<JsonEvent>, DecodeError> {
        match self.lexer.next().map_err(DecodeError::Json)? {
            Step::Event(event) => Ok(Some(event)),
            Step::NeedInput => Ok(None),
            Step::End => Err(DecodeError::Json(
                crate::json::JsonSyntaxError::UnexpectedEof,
            )),
        }
    }

    /// Read the next input chunk into the lexer window.
    pub(super) async fn fill(&mut self) -> Result<(), DecodeError> {
        let room = self.lexer.room(READ_SIZE);
        let count = self.input.read(room).await.map_err(read_error)?;
        if count == 0 {
            self.lexer.finish();
        } else {
            self.lexer.filled(count);
        }
        Ok(())
    }
}

fn read_error(error: io::Error) -> DecodeError {
    match error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<LimitReached>())
    {
        Some(limit) => DecodeError::InputLimit { limit: limit.0 },
        None => DecodeError::Io(error),
    }
}
