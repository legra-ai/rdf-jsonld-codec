//! A top-level object in the general form.
//!
//! Members may come in any order, so the object is retained until its end:
//! an `@id` after `@graph` would name the graph, and a late `@context` would
//! change every member. Only when the `@graph` array makes the object
//! larger than an item may be does the reader settle for the order that
//! nearly every document has, `@context` before `@graph` and nothing after
//! it, and streams the rest of the array.

use tokio::io::AsyncRead;

use super::super::input::EventSource;
use super::super::unit::Unit;
use super::super::{DecodeError, ResourceLimit};
use super::{Document, Phase};
use crate::json::{JsonEvent, JsonObject, JsonValue, Key, TreeBuilder};
use crate::memory::Parsed;

/// What was retained of an object when it began to stream.
#[derive(Default)]
pub(super) struct Backlog {
    context: Option<JsonValue>,
    // bounded: by the item limit and one more item.
    members: std::vec::IntoIter<JsonValue>,
    /// The memory of the context and of each member.
    // bounded: one for each of these.
    parsed: std::vec::IntoIter<Parsed>,
}

impl Iterator for Backlog {
    /// A unit and what it takes of memory.
    type Item = (Unit, Parsed);

    fn next(&mut self) -> Option<Self::Item> {
        let unit = match self.context.take() {
            Some(context) => Unit::Context(context),
            None => self.members.next().map(Unit::GraphMember)?,
        };
        Some((unit, self.parsed.next().unwrap_or_default()))
    }
}

/// The members of a top-level object read so far.
#[derive(Default)]
struct Members {
    // bounded: by the item limit, which `bytes` counts towards.
    list: Vec<(Key, JsonValue)>,
    bytes: usize,
}

impl Members {
    /// Count `bytes` more, for a name or the bracket of an array.
    fn count(&mut self, bytes: usize, limit: usize) -> Result<(), DecodeError> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > limit {
            return Err(DecodeError::ResourceLimit(ResourceLimit::ItemBytes {
                limit,
            }));
        }
        Ok(())
    }

    /// Whether a `@graph` that comes next may stream: it is the default
    /// graph so far, and its context, if any, is known.
    fn allow_streaming(&self) -> bool {
        match self.list.as_slice() {
            [] => true,
            [(key, _)] => key.as_str() == "@context",
            _ => false,
        }
    }
}

/// The items of a `@graph` array.
enum Graph {
    Whole(JsonValue),
    /// The array is longer than an item may be; its read items are in the
    /// backlog.
    Streams,
}

impl Document {
    /// The part of the memory of an item that the items of an array may take
    /// that wait for its end.
    const KEPT_PART: usize = 4;

    /// Read the object whose start was the last event: all of it, or up to
    /// where it begins to stream.
    pub(super) async fn top_level_object<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut EventSource<R>,
    ) -> Result<Unit, DecodeError> {
        let mut members = Members::default();
        loop {
            match Self::event(source, self.room(members.bytes)).await? {
                JsonEvent::Key(key) => {
                    members.count(
                        TreeBuilder::weight_of_name(&key),
                        self.limits.max_item_bytes,
                    )?;
                    self.hold_names(source.take_name_bytes())?;
                    let first = Self::event(source, self.room(members.bytes)).await?;
                    let value = if key.as_str() == "@graph" && first == JsonEvent::StartArray {
                        match self.graph_array(source, &mut members).await? {
                            Graph::Whole(items) => items,
                            Graph::Streams => {
                                self.phase = Phase::Graph;
                                let (unit, parsed) =
                                    self.backlog.next().ok_or(DecodeError::Stopped)?;
                                self.builder.memory().restart(parsed);
                                return Ok(unit);
                            }
                        }
                    } else {
                        self.builder.count_first(members.bytes);
                        let value = self.tree(source, first, None).await?;
                        members.bytes = self.builder.last_bytes();
                        if key.as_str() == "@context" {
                            self.hold(value.sharing_bytes())?;
                            value.into_shared_context()
                        } else {
                            value
                        }
                    };
                    let memory = self.builder.memory();
                    memory
                        .grow(&mut members.list, 1)
                        .map_err(DecodeError::ResourceLimit)?;
                    members.list.push((key, value));
                }
                // Only a member name or the end can follow here.
                _ => {
                    self.phase = Phase::End;
                    return self.whole_object(members).map(Unit::Document);
                }
            }
        }
    }

    fn whole_object(&mut self, members: Members) -> Result<JsonValue, DecodeError> {
        JsonObject::hold_members(members.list.len(), self.builder.memory())
            .map_err(DecodeError::ResourceLimit)?;
        let repeats = self.builder.repeats();
        repeats.object(members.list).map_err(DecodeError::DataLoss)
    }

    async fn graph_array<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut EventSource<R>,
        members: &mut Members,
    ) -> Result<Graph, DecodeError> {
        let limit = self.limits.max_item_bytes;
        let streams = members.allow_streaming();
        // bounded: by the item limit and one more item.
        let mut items = Vec::new();
        // While the array may stream each item has the memory to itself too, and
        // those that are kept have a part of it besides.
        let before = self.builder.memory().parsed();
        let most_kept = self.builder.memory().limit() / Self::KEPT_PART;
        let mut kept = Parsed::default();
        // Without a limit nobody asks for them.
        let is_sized = streams && self.builder.memory().is_limited();
        // bounded: one for each item, if the array may stream.
        let mut sizes = Vec::new();
        if is_sized && !members.list.is_empty() {
            sizes.push(before);
        }
        let bracket = JsonValue::weight(0);
        if !streams {
            members.count(bracket, limit)?;
        }
        loop {
            let counted = if streams {
                self.builder.memory().restart(Parsed::default());
                0
            } else {
                members.bytes
            };
            let first = Self::event(source, self.room(counted)).await?;
            if first == JsonEvent::EndArray {
                if streams {
                    self.builder.memory().restart(before.with(kept));
                } else {
                    members.count(bracket, limit)?;
                }
                return Ok(Graph::Whole(JsonValue::array(items)));
            }
            // An item of an array that may stream has the whole limit to
            // itself, as it will have once the array streams.
            self.builder.count_first(counted);
            let item = self.tree(source, first, None).await?;
            let memory = self.builder.memory();
            let parsed = memory.parsed();
            memory
                .grow(&mut items, 1)
                .and_then(|()| memory.grow(&mut sizes, usize::from(is_sized)))
                .map_err(DecodeError::ResourceLimit)?;
            if is_sized {
                sizes.push(parsed);
            }
            kept = kept.with(memory.parsed());
            items.push(item);
            let counted = self.builder.last_bytes();
            members.bytes = if streams {
                members.bytes + counted
            } else {
                counted
            };
            if streams && (members.bytes > limit || kept.bytes() > most_kept) {
                self.backlog = Backlog {
                    context: members.list.pop().map(|(_, context)| context),
                    members: items.into_iter(),
                    parsed: sizes.into_iter(),
                };
                return Ok(Graph::Streams);
            }
        }
    }
}
