//! A push lexer: callers feed byte chunks and pull complete events.

use rdf_structural_model::DocumentPosition;
use rdf_winnow::ByteOrderMark;

use super::error::{JsonSyntaxError, JsonSyntaxReason};
use super::scan::{self, Literal, Scan, StringToken};
use super::{JsonEvent, Key, KeyInterner};
use crate::budget::Retained;
use crate::loss::{LossKind, LostData};

/// Bounds applied to every token and to container nesting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LexerLimits {
    pub(crate) max_value_bytes: usize,
    pub(crate) max_depth: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Container {
    Array,
    Object,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Value,
    FirstValueOrEnd,
    FirstKeyOrEnd,
    Key,
    Colon,
    CommaOrEnd,
    Done,
}

/// Incremental JSON tokenizer with bounded buffering.
///
/// Input is read straight into the window: the bytes before `end` are
/// input, those after it are room for the next read. The window never holds
/// more than one incomplete token, which the value limit bounds, plus one
/// read.
pub(crate) struct JsonLexer {
    // bounded: one incomplete token (max_value_bytes) plus one read.
    window: Vec<u8>,
    end: usize,
    position: usize,
    /// The document position of the byte at `counted` in the window. Text
    /// is counted once, when it leaves the window or a name is placed.
    front: DocumentPosition,
    /// At most `position`.
    counted: usize,
    complete: bool,
    /// `false` until the start of a document was seen, with its byte order
    /// mark if it has one.
    begun: bool,
    stack: Vec<Container>,
    expect: Expect,
    limits: LexerLimits,
    names: KeyInterner,
    /// The first integer that its double does not equal.
    rounded: Option<LostData>,
    keeps_integers: bool,
    places_names: bool,
    places_bases: bool,
}

impl JsonLexer {
    pub(crate) fn new(limits: LexerLimits) -> Self {
        Self::with_buffers(limits, LexerBuffers::default())
    }

    /// Tokenize in the buffers of an earlier lexer.
    pub(crate) fn with_buffers(limits: LexerLimits, buffers: LexerBuffers) -> Self {
        Self {
            // Bytes left in the window lie beyond `end`: room, not input.
            window: buffers.window,
            end: 0,
            position: 0,
            front: DocumentPosition::START,
            counted: 0,
            complete: false,
            begun: true,
            stack: buffers.stack,
            expect: Expect::Value,
            limits,
            names: buffers.names,
            rounded: None,
            keeps_integers: false,
            places_names: false,
            places_bases: false,
        }
    }

    /// Skip a byte order mark at the very start of the input, which is a
    /// document of its own and not a text inside one.
    pub(crate) fn of_document(mut self) -> Self {
        self.begun = false;
        self
    }

    /// Give integers that a double may not equal as [`JsonEvent::Integer`].
    pub(crate) fn keeping_integers(mut self) -> Self {
        self.keeps_integers = true;
        self
    }

    /// Let every member name tell where it is in the document.
    pub(crate) fn placing_names(mut self) -> Self {
        self.places_names = true;
        self
    }

    /// As [`Self::placing_names`], for the name `@base` alone.
    pub(crate) fn placing_bases(mut self) -> Self {
        self.places_bases = true;
        self
    }

    /// The first integer read so far whose value [`JsonEvent::Number`] does
    /// not have exactly.
    pub(crate) fn rounded(&self) -> Option<&LostData> {
        self.rounded.as_ref()
    }

    /// The emptied buffers, with a window of at most `max_window` bytes.
    pub(crate) fn into_buffers(mut self, max_window: usize) -> LexerBuffers {
        self.stack.clear();
        self.stack.shrink_to(Retained::SCRATCH);
        let mut buffers = LexerBuffers {
            window: self.window,
            stack: self.stack,
            names: self.names.recycled(),
        };
        buffers.limit_window(max_window);
        buffers
    }

    /// Tokenize a complete in-memory JSON text.
    pub(crate) fn for_slice(bytes: &[u8], limits: LexerLimits) -> Self {
        let mut lexer = Self::new(limits);
        lexer.feed(bytes);
        lexer.finish();
        lexer
    }

    /// Append the next input chunk.
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        let room = self.room(self.end + bytes.len());
        room[..bytes.len()].copy_from_slice(bytes);
        self.filled(bytes.len());
    }

    /// Room for more input, after moving the pending incomplete token to the
    /// front of the window. The window holds `size` bytes, and grows only
    /// while one token fills it.
    pub(crate) fn room(&mut self, size: usize) -> &mut [u8] {
        if self.position > 0 {
            self.count_to(self.position);
            self.counted = 0;
            self.window.copy_within(self.position..self.end, 0);
            self.end -= self.position;
            self.position = 0;
        }
        let length = if self.end == self.window.len() {
            self.end + size
        } else {
            self.window.len().max(size)
        };
        if length > self.window.len() {
            self.window.reserve_exact(length - self.window.len());
            self.window.resize(length, 0);
        }
        &mut self.window[self.end..]
    }

    /// Record that `count` bytes were written into [`Self::room`].
    pub(crate) fn filled(&mut self, count: usize) {
        self.end += count;
    }

    /// Where `error` is, or where this lexer had got to for one that does
    /// not say. It must be the last error, so its bytes are still here.
    pub(crate) fn position_of(&self, error: Option<&JsonSyntaxError>) -> DocumentPosition {
        let read = match error {
            Some(JsonSyntaxError::Invalid { offset, .. }) => {
                usize::try_from(offset.saturating_sub(self.front.byte_offset()))
                    .map_or(self.end, |read| {
                        self.counted.saturating_add(read).min(self.end)
                    })
            }
            Some(JsonSyntaxError::UnexpectedEof) => self.end,
            _ => self.position,
        };
        self.front.after(&self.window[self.counted..read])
    }

    /// The document position of the byte at `index`, which is not before
    /// the last one asked for.
    fn count_to(&mut self, index: usize) -> DocumentPosition {
        self.front = self.front.after(&self.window[self.counted..index]);
        self.counted = index;
        self.front
    }

    /// The byte offset in the document of the byte at `index`.
    fn offset(&self, index: usize) -> u64 {
        self.front.byte_offset() + (index - self.counted) as u64
    }

    /// The bytes of the document up to the end of the last event.
    pub(crate) fn bytes_read(&self) -> u64 {
        self.offset(self.position)
    }

    fn input(&self) -> &[u8] {
        &self.window[..self.end]
    }

    /// Mark the end of input.
    pub(crate) fn finish(&mut self) {
        self.complete = true;
    }

    /// The next event, `Ok(None)` when more input is needed, or the end.
    ///
    /// After the top-level value, returns `Ok(None)` until input is
    /// complete, then reports trailing content or [`Step::End`].
    pub(crate) fn next(&mut self) -> Result<Step, JsonSyntaxError> {
        if !self.begun && !self.begin() {
            return Ok(Step::NeedInput);
        }
        loop {
            self.skip_whitespace();
            let Some(&byte) = self.input().get(self.position) else {
                return self.exhausted();
            };
            match self.expect {
                Expect::Done => return Err(self.invalid(JsonSyntaxReason::TrailingContent)),
                Expect::Colon => {
                    if byte != b':' {
                        return Err(self.invalid(JsonSyntaxReason::UnexpectedByte));
                    }
                    self.position += 1;
                    self.expect = Expect::Value;
                }
                Expect::CommaOrEnd => match (byte, self.stack.last()) {
                    (b',', Some(Container::Array)) => {
                        self.position += 1;
                        self.expect = Expect::Value;
                    }
                    (b',', Some(Container::Object)) => {
                        self.position += 1;
                        self.expect = Expect::Key;
                    }
                    (b']', Some(Container::Array)) | (b'}', Some(Container::Object)) => {
                        return Ok(Step::Event(self.close()));
                    }
                    _ => return Err(self.invalid(JsonSyntaxReason::UnexpectedByte)),
                },
                Expect::FirstKeyOrEnd if byte == b'}' => return Ok(Step::Event(self.close())),
                Expect::FirstKeyOrEnd | Expect::Key => {
                    if byte != b'"' {
                        return Err(self.invalid(JsonSyntaxReason::UnexpectedByte));
                    }
                    return self.key();
                }
                Expect::FirstValueOrEnd if byte == b']' => return Ok(Step::Event(self.close())),
                Expect::FirstValueOrEnd | Expect::Value => return self.value(byte),
            }
        }
    }

    /// Start after a byte order mark if the input has one. `false` when more
    /// input is needed to tell. The mark counts in positions.
    #[cold]
    fn begin(&mut self) -> bool {
        let skip = ByteOrderMark::skip(self.input(), self.complete);
        self.position = skip.unwrap_or(0);
        self.begun = skip.is_some();
        self.begun
    }

    fn exhausted(&self) -> Result<Step, JsonSyntaxError> {
        if !self.complete {
            return Ok(Step::NeedInput);
        }
        if self.expect == Expect::Done {
            Ok(Step::End)
        } else {
            Err(JsonSyntaxError::UnexpectedEof)
        }
    }

    fn skip_whitespace(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.window[..self.end].get(self.position) {
            self.position += 1;
        }
    }

    fn invalid(&self, reason: JsonSyntaxReason) -> JsonSyntaxError {
        self.invalid_at(reason, 0)
    }

    fn invalid_at(&self, reason: JsonSyntaxReason, relative: usize) -> JsonSyntaxError {
        JsonSyntaxError::Invalid {
            offset: self.offset(self.position + relative),
            reason,
        }
    }

    fn close(&mut self) -> JsonEvent {
        self.position += 1;
        let container = self.stack.pop();
        self.after_value();
        match container {
            Some(Container::Array) => JsonEvent::EndArray,
            _ => JsonEvent::EndObject,
        }
    }

    fn after_value(&mut self) {
        self.expect = if self.stack.is_empty() {
            Expect::Done
        } else {
            Expect::CommaOrEnd
        };
    }

    fn open(&mut self, container: Container) -> Result<Step, JsonSyntaxError> {
        if self.stack.len() == self.limits.max_depth {
            return Err(JsonSyntaxError::DepthLimit {
                limit: self.limits.max_depth,
            });
        }
        self.position += 1;
        self.stack.push(container);
        Ok(Step::Event(match container {
            Container::Array => {
                self.expect = Expect::FirstValueOrEnd;
                JsonEvent::StartArray
            }
            Container::Object => {
                self.expect = Expect::FirstKeyOrEnd;
                JsonEvent::StartObject
            }
        }))
    }

    fn key(&mut self) -> Result<Step, JsonSyntaxError> {
        let start = self.position;
        let Some(token) = self.token(scan::string)? else {
            return Ok(Step::NeedInput);
        };
        let is_base;
        let key = match token {
            StringToken::Plain { length } => {
                let body = &self.window[start + 1..start + 1 + length];
                is_base = body == b"@base";
                let name = std::str::from_utf8(body).map_err(|_| {
                    self.invalid_at_offset(JsonSyntaxReason::InvalidUtf8, start + 1)
                })?;
                self.names.key(name)
            }
            StringToken::Decoded(name) => {
                is_base = name == "@base";
                Key::from(name)
            }
        };
        let key = if self.places_names || (is_base && self.places_bases) {
            key.placed(self.count_to(start))
        } else {
            key
        };
        self.expect = Expect::Colon;
        Ok(Step::Event(JsonEvent::Key(key)))
    }

    /// A string value: the plain body is copied once.
    fn string(&mut self) -> Result<Option<String>, JsonSyntaxError> {
        let start = self.position;
        let Some(token) = self.token(scan::string)? else {
            return Ok(None);
        };
        match token {
            StringToken::Plain { length } => {
                let body = &self.window[start + 1..start + 1 + length];
                match std::str::from_utf8(body) {
                    Ok(text) => Ok(Some(text.to_owned())),
                    Err(_) => Err(self.invalid_at_offset(JsonSyntaxReason::InvalidUtf8, start + 1)),
                }
            }
            StringToken::Decoded(text) => Ok(Some(text)),
        }
    }

    fn invalid_at_offset(&self, reason: JsonSyntaxReason, position: usize) -> JsonSyntaxError {
        JsonSyntaxError::Invalid {
            offset: self.offset(position),
            reason,
        }
    }

    fn number(&mut self) -> Result<Option<JsonEvent>, JsonSyntaxError> {
        /// Up to here every integer is a double.
        const EXACT: f64 = 9_007_199_254_740_992.0;
        let start = self.position;
        let Some(value) = self.token(scan::number)? else {
            return Ok(None);
        };
        if value.abs() >= EXACT && (self.keeps_integers || self.rounded.is_none()) {
            let text = &self.window[start..self.position];
            let integer = !text.iter().any(|byte| matches!(byte, b'.' | b'e' | b'E'));
            if self.keeps_integers && integer {
                let digits = String::from_utf8_lossy(text).into_owned();
                return Ok(Some(JsonEvent::Integer(digits)));
            }
            if !value.is_finite() || (integer && format!("{value:.0}").as_bytes() != text) {
                self.rounded = Some(LostData::new(
                    LossKind::RoundedInteger,
                    String::from_utf8_lossy(text),
                ));
            }
        }
        Ok(Some(JsonEvent::Number(value)))
    }

    fn value(&mut self, byte: u8) -> Result<Step, JsonSyntaxError> {
        let event = match byte {
            b'{' => return self.open(Container::Object),
            b'[' => return self.open(Container::Array),
            b'"' => self.string()?.map(JsonEvent::String),
            b'-' | b'0'..=b'9' => self.number()?,
            _ => self.token(scan::literal)?.map(|literal| match literal {
                Literal::True => JsonEvent::Boolean(true),
                Literal::False => JsonEvent::Boolean(false),
                Literal::Null => JsonEvent::Null,
            }),
        };
        let Some(event) = event else {
            return Ok(Step::NeedInput);
        };
        self.after_value();
        Ok(Step::Event(event))
    }

    fn token<T>(
        &mut self,
        scanner: fn(&[u8], bool) -> Scan<T>,
    ) -> Result<Option<T>, JsonSyntaxError> {
        let window = &self.window[self.position..self.end];
        let limit = self.limits.max_value_bytes;
        let bounded = &window[..window.len().min(limit.saturating_add(2))];
        let complete = self.complete || bounded.len() < window.len();
        match scanner(bounded, complete) {
            Scan::Done(token, length) => {
                if length > limit.saturating_add(2) {
                    return Err(JsonSyntaxError::ValueLimit { limit });
                }
                self.position += length;
                Ok(Some(token))
            }
            Scan::Incomplete => Ok(None),
            Scan::Invalid(_, _) if bounded.len() < window.len() => {
                Err(JsonSyntaxError::ValueLimit { limit })
            }
            Scan::Invalid(reason, at) => Err(self.invalid_at(reason, at)),
        }
    }
}

/// The allocations of a lexer between two documents.
#[derive(Default)]
pub(crate) struct LexerBuffers {
    // bounded: the memory budget, once `limit_window` has run.
    window: Vec<u8>,
    stack: Vec<Container>,
    names: KeyInterner,
}

impl LexerBuffers {
    /// Release what the window holds beyond `max` bytes.
    pub(crate) fn limit_window(&mut self, max: usize) {
        self.window.truncate(max);
        self.window.shrink_to(max);
    }

    /// The bytes the window has room for.
    pub(crate) fn window_size(&self) -> usize {
        self.window.len()
    }
}

/// The lexer's answer to one pull.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Event(JsonEvent),
    NeedInput,
    End,
}
