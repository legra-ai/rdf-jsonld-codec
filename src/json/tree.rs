//! Assemble bounded value trees from lexer events.

use super::{JsonEvent, JsonObject, JsonValue};

/// Retained-size bound for one assembled tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TreeLimits {
    pub(crate) max_bytes: usize,
}

/// Member-order policy applied while assembling objects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyOrder {
    /// Accept members in any order.
    Any,
    /// Enforce the JSON-LD streaming document keyword order.
    Streaming,
}

/// Why a tree could not be assembled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TreeError {
    /// The tree would retain more than the configured bytes.
    TooLarge { limit: usize },
    /// A keyword appears after a member it must precede.
    StreamingOrder { key: String },
}

enum Frame {
    Array(Vec<JsonValue>),
    Object(JsonObject, Option<String>, StreamingKeys),
}

/// Which ordered keywords an object has seen.
#[derive(Default)]
struct StreamingKeys {
    other: bool,
    id: bool,
    value: bool,
}

impl StreamingKeys {
    fn accept(&mut self, key: &str) -> bool {
        let accepted = match key {
            "@context" => !self.other && !self.id,
            "@type" => self.value || (!self.other && !self.id),
            "@id" => !self.other,
            _ => true,
        };
        match key {
            "@context" | "@type" => {}
            "@id" => self.id = true,
            "@value" => {
                self.value = true;
                self.other = true;
            }
            _ => self.other = true,
        }
        accepted
    }
}

/// Builds one value from events; `push` returns the value once complete.
pub(crate) struct TreeBuilder {
    // bounded: depth by the lexer, retained bytes by `limits.max_bytes`.
    stack: Vec<Frame>,
    bytes: usize,
    limits: TreeLimits,
    order: KeyOrder,
}

impl TreeBuilder {
    pub(crate) fn new(limits: TreeLimits, order: KeyOrder) -> Self {
        Self {
            stack: Vec::new(),
            bytes: 0,
            limits,
            order,
        }
    }

    /// Feed one event. Returns the finished tree at its closing event.
    pub(crate) fn push(&mut self, event: JsonEvent) -> Result<Option<JsonValue>, TreeError> {
        let payload = match &event {
            JsonEvent::Key(text) | JsonEvent::String(text) => text.len(),
            _ => 0,
        };
        self.bytes += JsonValue::weight(payload);
        if self.bytes > self.limits.max_bytes {
            return Err(TreeError::TooLarge {
                limit: self.limits.max_bytes,
            });
        }
        let complete = match event {
            JsonEvent::StartObject => {
                self.stack.push(Frame::Object(
                    JsonObject::new(),
                    None,
                    StreamingKeys::default(),
                ));
                return Ok(None);
            }
            JsonEvent::StartArray => {
                self.stack.push(Frame::Array(Vec::new()));
                return Ok(None);
            }
            JsonEvent::Key(key) => {
                if let Some(Frame::Object(_, pending, keys)) = self.stack.last_mut() {
                    if self.order == KeyOrder::Streaming && !keys.accept(&key) {
                        return Err(TreeError::StreamingOrder { key });
                    }
                    *pending = Some(key);
                }
                return Ok(None);
            }
            JsonEvent::EndObject => match self.stack.pop() {
                Some(Frame::Object(object, ..)) => JsonValue::Object(object),
                _ => JsonValue::Null,
            },
            JsonEvent::EndArray => match self.stack.pop() {
                Some(Frame::Array(items)) => JsonValue::Array(items),
                _ => JsonValue::Null,
            },
            JsonEvent::String(text) => JsonValue::String(text),
            JsonEvent::Number(value) => JsonValue::Number(value),
            JsonEvent::Boolean(value) => JsonValue::Boolean(value),
            JsonEvent::Null => JsonValue::Null,
        };
        Ok(self.attach(complete))
    }

    fn attach(&mut self, value: JsonValue) -> Option<JsonValue> {
        match self.stack.last_mut() {
            None => {
                self.bytes = 0;
                Some(value)
            }
            Some(Frame::Array(items)) => {
                items.push(value);
                None
            }
            Some(Frame::Object(object, pending, _)) => {
                if let Some(key) = pending.take() {
                    object.insert(key.into(), value);
                }
                None
            }
        }
    }
}
