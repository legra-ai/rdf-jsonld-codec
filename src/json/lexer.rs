//! A push lexer: callers feed byte chunks and pull complete events.

use rdf_structural_model::DocumentPosition;
use rdf_winnow::ByteOrderMark;

use super::error::{JsonSyntaxError, JsonSyntaxReason};
use super::scan::{self, Literal, Partial, Scan, StringToken};
use super::window::Window;
use super::{JsonEvent, Key, KeyInterner};
use crate::budget::Retained;
use crate::loss::{LossKind, LostData};
use crate::losses::LossLog;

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
pub(crate) struct JsonLexer {
    window: Window,
    /// What is known of the token that the window ends in.
    partial: Partial,
    complete: bool,
    /// `false` until the start of a document was seen, with its byte order
    /// mark if it has one.
    begun: bool,
    stack: Vec<Container>,
    expect: Expect,
    limits: LexerLimits,
    names: KeyInterner,
    /// The integers that their doubles do not equal.
    rounded: LossLog,
    keeps_integers: bool,
    /// The most text that the next string or name may have.
    text_room: usize,
    places_names: bool,
    places_bases: bool,
    /// Where the last token starts in the window.
    token: usize,
}

impl JsonLexer {
    pub(crate) fn new(limits: LexerLimits) -> Self {
        Self::with_buffers(limits, LexerBuffers::default())
    }

    /// Tokenize in the buffers of an earlier lexer.
    pub(crate) fn with_buffers(limits: LexerLimits, buffers: LexerBuffers) -> Self {
        Self {
            window: Window::new(buffers.window, limits.max_value_bytes.saturating_add(3)),
            partial: Partial::default(),
            complete: false,
            begun: true,
            stack: buffers.stack,
            expect: Expect::Value,
            limits,
            names: buffers.names,
            rounded: LossLog::default(),
            keeps_integers: false,
            text_room: usize::MAX,
            places_names: false,
            places_bases: false,
            token: 0,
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

    /// The integers whose value [`JsonEvent::Number`] does not have exactly,
    /// since this was last asked.
    pub(crate) const fn rounded(&mut self) -> &mut LossLog {
        &mut self.rounded
    }

    /// The emptied buffers, with a window of at most `max_window` bytes.
    pub(crate) fn into_buffers(mut self, max_window: usize) -> LexerBuffers {
        self.stack.clear();
        self.stack.shrink_to(Retained::SCRATCH);
        let mut buffers = LexerBuffers {
            window: self.window.into_bytes(),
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
        self.window.feed(bytes);
    }

    /// Room for more input in a window of `size` bytes, or of what one
    /// incomplete token needs.
    pub(crate) fn room(&mut self, size: usize) -> &mut [u8] {
        self.window.room(size)
    }

    /// Record that `count` bytes were written into [`Self::room`].
    pub(crate) const fn filled(&mut self, count: usize) {
        self.window.filled(count);
    }

    /// Where `error` is, or where this lexer had got to for one that does
    /// not say. It must be the last error, so its bytes are still here.
    pub(crate) fn position_of(&self, error: Option<&JsonSyntaxError>) -> DocumentPosition {
        self.window.position_of(error)
    }

    /// Where the last token starts, which may be incomplete. For the last
    /// token only while its bytes are still here.
    pub(crate) fn token_position(&self) -> DocumentPosition {
        self.window.place(self.token)
    }

    /// The bytes of text that the string or name has so far in which the
    /// window ends, without its escapes. 0 if it does not end in one.
    pub(crate) fn unfinished_text(&self) -> usize {
        match self.window.rest() {
            [b'"', ..] => self.partial.text,
            _ => 0,
        }
    }

    /// Let the next string or name have no more than `bytes` of text.
    pub(crate) const fn limit_text(&mut self, bytes: usize) {
        self.text_room = bytes;
    }

    /// The bytes of memory that new names took since this was last asked.
    pub(crate) const fn take_name_bytes(&mut self) -> usize {
        self.names.take_new_bytes()
    }

    /// Make [`Self::position_of`] cheap for where this lexer has got to. After
    /// it, no earlier place can be asked for.
    pub(crate) fn count(&mut self) {
        self.window.count();
    }

    /// Where the token of the last event starts. For each event at most once.
    #[cfg(feature = "document-writer")]
    pub(crate) fn last_start(&mut self) -> DocumentPosition {
        self.window.count_to(self.token)
    }

    /// The token of the last event as the document writes it.
    #[cfg(feature = "document-writer")]
    pub(crate) fn last_text(&self) -> String {
        let text = &self.window.input()[self.token..self.window.position];
        let text = std::str::from_utf8(text).expect("the lexer checked the text of its token");
        text.to_owned()
    }

    /// The bytes of the document up to the end of the last event.
    pub(crate) fn bytes_read(&self) -> u64 {
        self.window.offset(self.window.position)
    }

    /// How many bytes were looked at for positions.
    #[cfg(test)]
    pub(crate) fn counting_work(&self) -> u64 {
        self.window.counting_work()
    }

    /// How many bytes the scanners looked at, and how many were copied to a
    /// longer window.
    #[cfg(test)]
    pub(super) const fn work(&self) -> (usize, usize) {
        (self.partial.looked, self.window.copied)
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
            let Some(&byte) = self.window.input().get(self.window.position) else {
                return self.exhausted();
            };
            self.token = self.window.position;
            match self.expect {
                Expect::Done => return Err(self.invalid(JsonSyntaxReason::TrailingContent)),
                Expect::Colon => {
                    if byte != b':' {
                        return Err(self.invalid(JsonSyntaxReason::UnexpectedByte));
                    }
                    self.window.position += 1;
                    self.expect = Expect::Value;
                }
                Expect::CommaOrEnd => match (byte, self.stack.last()) {
                    (b',', Some(Container::Array)) => {
                        self.window.position += 1;
                        self.expect = Expect::Value;
                    }
                    (b',', Some(Container::Object)) => {
                        self.window.position += 1;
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
        let skip = ByteOrderMark::skip(self.window.input(), self.complete);
        self.window.position = skip.unwrap_or(0);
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
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.window.input().get(self.window.position)
        {
            self.window.position += 1;
        }
    }

    fn invalid(&self, reason: JsonSyntaxReason) -> JsonSyntaxError {
        self.invalid_at(reason, 0)
    }

    fn invalid_at(&self, reason: JsonSyntaxReason, relative: usize) -> JsonSyntaxError {
        JsonSyntaxError::Invalid {
            offset: self.window.offset(self.window.position + relative),
            reason,
        }
    }

    fn close(&mut self) -> JsonEvent {
        self.window.position += 1;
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
        self.window.position += 1;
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

    /// Whether the key for `name` has to tell where it is.
    fn places(&self, name: &[u8]) -> bool {
        self.places_names || (self.places_bases && name == b"@base")
    }

    fn key(&mut self) -> Result<Step, JsonSyntaxError> {
        let start = self.window.position;
        let Some(token) = self.token(scan::string, 2)? else {
            return Ok(Step::NeedInput);
        };
        let key = match token {
            StringToken::Plain { length } => {
                let body = start + 1..start + 1 + length;
                let place = self
                    .places(&self.window.input()[body.clone()])
                    .then(|| self.window.count_to(start));
                let name = std::str::from_utf8(&self.window.input()[body]).map_err(|_| {
                    self.invalid_at_offset(JsonSyntaxReason::InvalidUtf8, start + 1)
                })?;
                match place {
                    Some(place) => self.names.placed_key(name, place),
                    None => self.names.key(name),
                }
            }
            StringToken::Decoded(name) => {
                let place = self
                    .places(name.as_bytes())
                    .then(|| self.window.count_to(start));
                let key = self.names.new_key(Key::from(name));
                match place {
                    Some(place) => self.names.place(key, place),
                    None => key,
                }
            }
        };
        self.expect = Expect::Colon;
        Ok(Step::Event(JsonEvent::Key(key)))
    }

    /// A string value: the plain body is copied once.
    fn string(&mut self) -> Result<Option<String>, JsonSyntaxError> {
        let start = self.window.position;
        let Some(token) = self.token(scan::string, 2)? else {
            return Ok(None);
        };
        match token {
            StringToken::Plain { length } => {
                let body = &self.window.input()[start + 1..start + 1 + length];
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
            offset: self.window.offset(position),
            reason,
        }
    }

    fn number(&mut self) -> Result<Option<JsonEvent>, JsonSyntaxError> {
        /// Up to here every integer is a double.
        const EXACT: f64 = 9_007_199_254_740_992.0;
        let start = self.window.position;
        let Some(value) = self.token(scan::number, 0)? else {
            return Ok(None);
        };
        if value.abs() >= EXACT {
            let text = &self.window.input()[start..self.window.position];
            let integer = !text.iter().any(|byte| matches!(byte, b'.' | b'e' | b'E'));
            if self.keeps_integers && integer {
                let digits = String::from_utf8_lossy(text).into_owned();
                return Ok(Some(JsonEvent::Integer(digits)));
            }
            if !value.is_finite() || (integer && format!("{value:.0}").as_bytes() != text) {
                let lost = LostData::new(LossKind::RoundedInteger, String::from_utf8_lossy(text));
                self.rounded.push(lost.at(self.window.count_to(start)));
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
            _ => self.token(scan::literal, 0)?.map(|literal| match literal {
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

    /// The next token, whose text may be as long as the limit, and that has
    /// `quotes` bytes around it.
    fn token<T>(
        &mut self,
        scanner: fn(&[u8], bool, &mut Partial) -> Scan<T>,
        quotes: usize,
    ) -> Result<Option<T>, JsonSyntaxError> {
        let window = self.window.rest();
        let limit = self.limits.max_value_bytes;
        let most = limit.saturating_add(quotes);
        // With one byte more a token that is too long cannot look complete.
        let bounded = &window[..window.len().min(most.saturating_add(1))];
        let is_cut = bounded.len() < window.len();
        match scanner(bounded, self.complete && !is_cut, &mut self.partial) {
            Scan::Done(token, length) if length <= most && self.partial.text <= self.text_room => {
                self.window.position += length;
                self.partial.seen = 0;
                self.partial.text = 0;
                Ok(Some(token))
            }
            Scan::Incomplete if bounded.len() <= most => Ok(None),
            Scan::Done(..) | Scan::Incomplete => Err(JsonSyntaxError::ValueLimit { limit }),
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
