//! Incremental JSON events pulled from the caller's Tokio source.

use std::io;

use rdf_structural_model::DocumentPosition;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::{DecodeError, IntegerForm};
#[cfg(feature = "document-writer")]
use crate::ReadLimits;
use crate::budget::MemoryPlan;
use crate::json::{JsonEvent, JsonLexer, LexerBuffers, LexerLimits, Step};
use crate::limit::{LimitReached, LimitedInput};
use crate::loss::{DataLoss, LossKind};
use crate::losses::LossLog;

/// Reads bytes only when the lexer needs them, straight into its window.
pub(crate) struct EventSource<R> {
    input: LimitedInput<R>,
    lexer: JsonLexer,
    /// The window's planned size now.
    window: usize,
    /// The planned size up to which full reads double `window`.
    max_window: usize,
    data_loss: DataLoss,
}

impl<R: AsyncRead + Unpin> EventSource<R> {
    pub(super) fn new(
        input: LimitedInput<R>,
        limits: LexerLimits,
        memory: MemoryPlan,
        data_loss: DataLoss,
        integers: IntegerForm,
        places_names: bool,
        mut buffers: LexerBuffers,
    ) -> Self {
        buffers.limit_window(memory.max_window);
        // A larger window left by an earlier document is used in full.
        let window = memory.first_window.max(buffers.window_size());
        let mut lexer = JsonLexer::with_buffers(limits, buffers)
            .of_document()
            .placing_bases();
        if places_names {
            lexer = lexer.placing_names();
        }
        Self {
            input,
            window,
            max_window: memory.max_window,
            data_loss,
            lexer: match integers {
                IntegerForm::Double => lexer,
                IntegerForm::Digits => lexer.keeping_integers(),
            },
        }
    }

    /// The events of a JSON text of any length.
    #[cfg(feature = "document-writer")]
    pub(crate) fn of_text(source: R, limits: &ReadLimits) -> Self {
        let token = LexerLimits {
            max_value_bytes: limits.max_value_bytes,
            max_depth: limits.max_depth,
        };
        Self {
            input: LimitedInput::new(source, usize::MAX),
            lexer: JsonLexer::new(token).of_document(),
            window: limits.memory.first_window,
            max_window: limits.memory.max_window,
            data_loss: DataLoss::Allow,
        }
    }

    /// Where the token of the last event starts. To be asked for each event
    /// at most once, before the next one.
    #[cfg(feature = "document-writer")]
    pub(crate) fn last_start(&mut self) -> DocumentPosition {
        self.lexer.last_start()
    }

    /// The last event as the document writes it.
    #[cfg(feature = "document-writer")]
    pub(crate) fn last_text(&self) -> String {
        self.lexer.last_text()
    }

    /// The lexer's buffers, without the source.
    pub(super) fn into_buffers(self) -> LexerBuffers {
        self.lexer.into_buffers(self.max_window)
    }

    /// Where `error`, the last one, is in the document. `None` when it says
    /// nothing about the document.
    pub(crate) fn position_of(&self, error: &DecodeError) -> Option<DocumentPosition> {
        match error {
            DecodeError::Io(_) | DecodeError::Interrupted | DecodeError::Stopped => None,
            DecodeError::Json(error) => Some(self.lexer.position_of(Some(error))),
            DecodeError::Syntax(error) if error.position().is_some() => error.position(),
            DecodeError::DataLoss(lost) if lost.position().is_some() => lost.position(),
            _ => Some(self.lexer.position_of(None)),
        }
    }

    /// Make [`Self::position`] cheap for what has been read.
    pub(super) fn count(&mut self) {
        self.lexer.count();
    }

    /// The integers that were rounded since this was last asked.
    pub(super) fn take_losses(&mut self) -> LossLog {
        self.lexer.rounded().take_all()
    }

    /// Up to where the document has been read.
    pub(super) fn position(&self) -> DocumentPosition {
        self.lexer.position_of(None)
    }

    /// How many bytes were looked at for positions.
    #[cfg(test)]
    pub(super) fn counting_work(&self) -> u64 {
        self.lexer.counting_work()
    }

    /// How much of the document the events so far came from.
    pub(super) fn bytes_read(&self) -> usize {
        usize::try_from(self.lexer.bytes_read()).unwrap_or(usize::MAX)
    }

    /// The next event, or `None` after the complete top-level value.
    pub(crate) async fn next(&mut self) -> Result<Option<JsonEvent>, DecodeError> {
        loop {
            match self.lexer.next().map_err(DecodeError::Json)? {
                Step::Event(event) => return self.exact(event).map(Some),
                Step::End => return Ok(None),
                Step::NeedInput => self.fill().await?,
            }
        }
    }

    /// `event`, unless it is an integer that was rounded.
    fn exact(&mut self, event: JsonEvent) -> Result<JsonEvent, DecodeError> {
        if matches!(event, JsonEvent::Number(_))
            && self.data_loss.refuses(LossKind::RoundedInteger)
            && let Some(lost) = self.lexer.rounded().take()
        {
            return Err(DecodeError::DataLoss(lost));
        }
        Ok(event)
    }

    /// The next event already in the window, without reading: `None` when
    /// more input is needed, and an error at the end of the document.
    pub(super) fn buffered(&mut self) -> Result<Option<JsonEvent>, DecodeError> {
        match self.lexer.next().map_err(DecodeError::Json)? {
            Step::Event(event) => self.exact(event).map(Some),
            Step::NeedInput => Ok(None),
            Step::End => Err(DecodeError::Json(
                crate::json::JsonSyntaxError::UnexpectedEof,
            )),
        }
    }

    /// Read the next input chunk into the lexer window.
    pub(super) async fn fill(&mut self) -> Result<(), DecodeError> {
        let room = self.lexer.room(self.window);
        let size = room.len();
        let count = self.input.read(room).await.map_err(read_error)?;
        if count == 0 {
            self.lexer.finish();
        } else {
            self.lexer.filled(count);
            if count == size && self.window < self.max_window {
                // The source may have had more to give.
                self.window = (2 * self.window).min(self.max_window);
            }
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
