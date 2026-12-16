//! Incremental JSON events pulled from the caller's Tokio source.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

use super::DecodeError;
use crate::json::{JsonEvent, JsonLexer, LexerLimits, Step};
use crate::limit::{LimitReached, LimitedInput};

/// Largest read requested from the source per lexer refill.
const READ_SIZE: usize = 8 * 1024;

/// Reads bytes only when the lexer needs them.
pub(super) struct EventSource<R> {
    input: LimitedInput<R>,
    lexer: JsonLexer,
    // bounded: one read buffer of READ_SIZE bytes.
    buffer: Box<[u8]>,
}

impl<R: AsyncRead + Unpin> EventSource<R> {
    pub(super) fn new(input: LimitedInput<R>, limits: LexerLimits) -> Self {
        Self {
            input,
            lexer: JsonLexer::new(limits),
            buffer: vec![0; READ_SIZE].into_boxed_slice(),
        }
    }

    /// The next event, or `None` after the complete top-level value.
    pub(super) async fn next(&mut self) -> Result<Option<JsonEvent>, DecodeError> {
        loop {
            match self.lexer.next().map_err(DecodeError::Json)? {
                Step::Event(event) => return Ok(Some(event)),
                Step::End => return Ok(None),
                Step::NeedInput => {}
            }
            let count = self
                .input
                .read(&mut self.buffer)
                .await
                .map_err(read_error)?;
            if count == 0 {
                self.lexer.finish();
            } else {
                self.lexer.feed(&self.buffer[..count]);
            }
        }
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
