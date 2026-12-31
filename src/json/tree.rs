//! Assemble bounded value trees from lexer events.

use super::{JsonEvent, JsonObject, JsonValue, Key};
use crate::budget::Retained;
use crate::loss::{DataLoss, LossKind, LostData};
use crate::losses::LossLog;

/// Retained-size bound for one assembled tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TreeLimits {
    pub(crate) max_bytes: usize,
    /// Whether a repeated member name is an error.
    pub(crate) repeats: DataLoss,
}

/// The members that objects of the document repeat.
#[derive(Default)]
pub(crate) struct Repeats(LossLog);

impl Repeats {
    fn new(data_loss: DataLoss) -> Self {
        Self(LossLog::new(data_loss))
    }

    /// The object with `members`, in document order. Only the last of those
    /// with one name counts; the others are lost, which is an error if it is
    /// refused.
    pub(crate) fn object(&mut self, members: Vec<(Key, JsonValue)>) -> Result<JsonValue, LostData> {
        let object = JsonObject::from_members_telling(members, |name| {
            let lost = LostData::new(LossKind::RepeatedMember, name.as_str());
            self.0.push(lost.of_member(name));
        });
        match self.0.take_refused() {
            Some(lost) => Err(lost),
            None => Ok(JsonValue::Object(object)),
        }
    }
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
    /// An object repeats a member name.
    Repeated(LostData),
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

/// The open containers and finished children of a tree being built, or
/// their emptied allocations.
#[derive(Default)]
pub(crate) struct TreeScratch {
    // bounded: depth by the lexer, retained bytes by `limits.max_bytes`.
    stack: Vec<Frame>,
    // bounded: retained bytes by `limits.max_bytes`.
    items: Vec<JsonValue>,
    // bounded: retained bytes by `limits.max_bytes`.
    members: Vec<(Key, JsonValue)>,
}

impl TreeScratch {
    /// Release the room of the children beyond what trees usually need.
    fn shrink(&mut self) {
        self.items.shrink_to(Retained::SCRATCH);
        self.members.shrink_to(Retained::SCRATCH);
    }
}

/// Builds one value from events; `push` returns the value once complete.
///
/// Children of open containers wait in two scratch stacks, so each finished
/// array or object is allocated once at its exact size. A builder is reused
/// for every tree of a document.
pub(crate) struct TreeBuilder {
    scratch: TreeScratch,
    bytes: usize,
    /// What `bytes` was when the last tree was complete.
    last_bytes: usize,
    limits: TreeLimits,
    order: KeyOrder,
    repeats: Repeats,
}

impl TreeBuilder {
    pub(crate) fn new(limits: TreeLimits, order: KeyOrder) -> Self {
        Self::with_scratch(limits, order, TreeScratch::default())
    }

    /// Build in the emptied scratch of an earlier builder.
    pub(crate) fn with_scratch(limits: TreeLimits, order: KeyOrder, scratch: TreeScratch) -> Self {
        Self {
            scratch,
            bytes: 0,
            last_bytes: 0,
            repeats: Repeats::new(limits.repeats),
            limits,
            order,
        }
    }

    /// The scratch, without the parts of an unfinished tree.
    pub(crate) fn into_scratch(self) -> TreeScratch {
        let mut scratch = self.scratch;
        scratch.stack.clear();
        scratch.stack.shrink_to(Retained::SCRATCH);
        scratch.items.clear();
        scratch.members.clear();
        scratch.shrink();
        scratch
    }

    /// The members that the trees so far repeat, also those that a caller
    /// makes an object of itself.
    pub(crate) const fn repeats(&mut self) -> &mut Repeats {
        &mut self.repeats
    }

    /// What was lost since this was last asked.
    pub(crate) fn take_losses(&mut self) -> LossLog {
        self.repeats.0.take_all()
    }

    /// Count `bytes` retained elsewhere against the limit of the next tree.
    pub(crate) fn count_first(&mut self, bytes: usize) {
        self.bytes = bytes;
    }

    /// What the tree so far counts, with what was counted first.
    pub(crate) const fn bytes(&self) -> usize {
        self.bytes
    }

    /// What the member name `key` counts, in every object.
    pub(crate) fn weight_of_name(key: &Key) -> usize {
        JsonValue::weight(key.len() + key.place_bytes())
    }

    /// What the last finished tree counted, with what was counted first.
    pub(crate) const fn last_bytes(&self) -> usize {
        self.last_bytes
    }

    /// Feed one event. Returns the finished tree at its closing event.
    pub(crate) fn push(&mut self, event: JsonEvent) -> Result<Option<JsonValue>, TreeError> {
        self.bytes += match &event {
            JsonEvent::Key(name) => Self::weight_of_name(name),
            JsonEvent::String(text) => JsonValue::weight(text.len()),
            JsonEvent::Integer(digits) => JsonValue::weight(digits.len()),
            _ => JsonValue::weight(0),
        };
        if self.bytes > self.limits.max_bytes {
            return Err(TreeError::TooLarge {
                limit: self.limits.max_bytes,
            });
        }
        let complete = match event {
            JsonEvent::StartObject => {
                self.scratch.stack.push(Frame::Object {
                    start: self.scratch.members.len(),
                    pending: None,
                    keys: StreamingKeys::default(),
                });
                return Ok(None);
            }
            JsonEvent::StartArray => {
                self.scratch.stack.push(Frame::Array {
                    start: self.scratch.items.len(),
                });
                return Ok(None);
            }
            JsonEvent::Key(key) => {
                if let Some(Frame::Object { pending, keys, .. }) = self.scratch.stack.last_mut() {
                    if self.order == KeyOrder::Streaming && !keys.accept(&key) {
                        return Err(TreeError::StreamingOrder { key: key.into() });
                    }
                    *pending = Some(key);
                }
                return Ok(None);
            }
            JsonEvent::EndObject => match self.scratch.stack.pop() {
                Some(Frame::Object { start, .. }) => {
                    let members = self.scratch.members.drain(start..).collect();
                    self.repeats.object(members).map_err(TreeError::Repeated)?
                }
                _ => JsonValue::Null,
            },
            JsonEvent::EndArray => match self.scratch.stack.pop() {
                Some(Frame::Array { start }) => {
                    JsonValue::array(self.scratch.items.drain(start..).collect())
                }
                _ => JsonValue::Null,
            },
            JsonEvent::String(text) => JsonValue::String(text),
            JsonEvent::Number(value) => JsonValue::Number(value),
            JsonEvent::Integer(digits) => JsonValue::Integer(digits),
            JsonEvent::Boolean(value) => JsonValue::Boolean(value),
            JsonEvent::Null => JsonValue::Null,
        };
        Ok(self.attach(complete))
    }

    fn attach(&mut self, value: JsonValue) -> Option<JsonValue> {
        match self.scratch.stack.last_mut() {
            None => {
                self.last_bytes = std::mem::take(&mut self.bytes);
                self.scratch.shrink();
                Some(value)
            }
            Some(Frame::Array { .. }) => {
                self.scratch.items.push(value);
                None
            }
            Some(Frame::Object { pending, .. }) => {
                if let Some(key) = pending.take() {
                    let value = if value.is_container() && key == "@context" {
                        value.into_shared_context()
                    } else {
                        value
                    };
                    self.scratch.members.push((key, value));
                }
                None
            }
        }
    }
}
