//! Assemble bounded value trees from lexer events.

use super::{JsonEvent, JsonObject, JsonValue, Key};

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

/// An open container; its finished children sit in the builder's scratch
/// stacks from `start` on.
enum Frame {
    Array {
        start: usize,
    },
    Object {
        start: usize,
        pending: Option<Key>,
        keys: StreamingKeys,
    },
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

/// Scratch entries kept after a tree completes; more are released.
const RETAINED_SCRATCH: usize = 256;

/// Builds one value from events; `push` returns the value once complete.
///
/// Children of open containers wait in two scratch stacks, so each finished
/// array or object is allocated once at its exact size. A builder is reused
/// for every tree of a document.
pub(crate) struct TreeBuilder {
    // bounded: depth by the lexer, retained bytes by `limits.max_bytes`.
    stack: Vec<Frame>,
    // bounded: retained bytes by `limits.max_bytes`.
    items: Vec<JsonValue>,
    // bounded: retained bytes by `limits.max_bytes`.
    members: Vec<(Key, JsonValue)>,
    bytes: usize,
    limits: TreeLimits,
    order: KeyOrder,
}

impl TreeBuilder {
    pub(crate) fn new(limits: TreeLimits, order: KeyOrder) -> Self {
        Self {
            stack: Vec::new(),
            items: Vec::new(),
            members: Vec::new(),
            bytes: 0,
            limits,
            order,
        }
    }

    /// Feed one event. Returns the finished tree at its closing event.
    pub(crate) fn push(&mut self, event: JsonEvent) -> Result<Option<JsonValue>, TreeError> {
        let payload = match &event {
            JsonEvent::Key(text) => text.len(),
            JsonEvent::String(text) => text.len(),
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
                self.stack.push(Frame::Object {
                    start: self.members.len(),
                    pending: None,
                    keys: StreamingKeys::default(),
                });
                return Ok(None);
            }
            JsonEvent::StartArray => {
                self.stack.push(Frame::Array {
                    start: self.items.len(),
                });
                return Ok(None);
            }
            JsonEvent::Key(key) => {
                if let Some(Frame::Object { pending, keys, .. }) = self.stack.last_mut() {
                    if self.order == KeyOrder::Streaming && !keys.accept(&key) {
                        return Err(TreeError::StreamingOrder { key: key.into() });
                    }
                    *pending = Some(key);
                }
                return Ok(None);
            }
            JsonEvent::EndObject => match self.stack.pop() {
                Some(Frame::Object { start, .. }) => JsonValue::Object(JsonObject::from_members(
                    self.members.drain(start..).collect(),
                )),
                _ => JsonValue::Null,
            },
            JsonEvent::EndArray => match self.stack.pop() {
                Some(Frame::Array { start }) => {
                    JsonValue::Array(self.items.drain(start..).collect())
                }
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
                self.items.shrink_to(RETAINED_SCRATCH);
                self.members.shrink_to(RETAINED_SCRATCH);
                Some(value)
            }
            Some(Frame::Array { .. }) => {
                self.items.push(value);
                None
            }
            Some(Frame::Object { pending, .. }) => {
                if let Some(key) = pending.take() {
                    self.members.push((key, value));
                }
                None
            }
        }
    }
}
