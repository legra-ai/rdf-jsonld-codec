//! A push lexer: callers feed byte chunks and pull complete events.

use super::JsonEvent;
use super::error::{JsonSyntaxError, JsonSyntaxReason};
use super::scan::{self, Literal, Scan};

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
/// The pending window never holds more than one incomplete token, which the
/// value limit bounds, plus the most recently fed chunk.
pub(crate) struct JsonLexer {
    // bounded: one incomplete token (max_value_bytes) plus one fed chunk.
    window: Vec<u8>,
    position: usize,
    consumed: u64,
    complete: bool,
    stack: Vec<Container>,
    expect: Expect,
    limits: LexerLimits,
}

impl JsonLexer {
    pub(crate) fn new(limits: LexerLimits) -> Self {
        Self {
            window: Vec::new(),
            position: 0,
            consumed: 0,
            complete: false,
            stack: Vec::new(),
            expect: Expect::Value,
            limits,
        }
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
        if self.position > 0 {
            self.window.drain(..self.position);
            self.consumed += self.position as u64;
            self.position = 0;
        }
        self.window.extend_from_slice(bytes);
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
        loop {
            self.skip_whitespace();
            let Some(&byte) = self.window.get(self.position) else {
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
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.window.get(self.position) {
            self.position += 1;
        }
    }

    fn invalid(&self, reason: JsonSyntaxReason) -> JsonSyntaxError {
        self.invalid_at(reason, 0)
    }

    fn invalid_at(&self, reason: JsonSyntaxReason, relative: usize) -> JsonSyntaxError {
        JsonSyntaxError::Invalid {
            offset: self.consumed + (self.position + relative) as u64,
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
        let Some(text) = self.token(scan::string)? else {
            return Ok(Step::NeedInput);
        };
        self.expect = Expect::Colon;
        Ok(Step::Event(JsonEvent::Key(text)))
    }

    fn value(&mut self, byte: u8) -> Result<Step, JsonSyntaxError> {
        let event = match byte {
            b'{' => return self.open(Container::Object),
            b'[' => return self.open(Container::Array),
            b'"' => self.token(scan::string)?.map(JsonEvent::String),
            b'-' | b'0'..=b'9' => self.token(scan::number)?.map(JsonEvent::Number),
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
        let window = &self.window[self.position..];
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

/// The lexer's answer to one pull.
#[derive(Debug, PartialEq)]
pub(crate) enum Step {
    Event(JsonEvent),
    NeedInput,
    End,
}
