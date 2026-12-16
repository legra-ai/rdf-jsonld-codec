//! The top-level document driver: decides what to buffer and what to stream.

use std::sync::Arc;

use iri_rfc3987::Iri;
use tokio::io::AsyncRead;

use super::input::EventSource;
use super::unit::{Outcome, Unit};
use super::{DecodeError, InputForm, ResourceLimit};
use crate::expand::context::{ActiveContext, ContextMemo, ContextProcessor, RemoteStore};
use crate::expand::{Expander, Halt, LimitKind};
use crate::json::{JsonEvent, KeyOrder, TreeBuilder, TreeError, TreeLimits};
use crate::limits::ReadLimits;

/// Where the driver is in the top-level structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Start,
    Array,
    /// Inside a streamed top-level object, before its first data member.
    Object {
        context_seen: bool,
    },
    /// Inside the array of a streamed top-level `@graph`.
    Graph,
    /// After a streamed `@graph`; only the object end may follow.
    AfterGraph,
    End,
}

/// Per-document state other than the event source.
pub(super) struct Document {
    phase: Phase,
    form: InputForm,
    limits: ReadLimits,
    base: Option<Iri<String>>,
    pub(super) active: Arc<ActiveContext>,
    pub(super) store: RemoteStore,
    memo: ContextMemo,
}

/// A unit ready to expand, or the end of the document.
pub(super) enum Next {
    Unit(Unit),
    End,
}

impl Document {
    pub(super) fn new(form: InputForm, limits: ReadLimits, active: ActiveContext) -> Self {
        Self {
            phase: Phase::Start,
            form,
            limits,
            base: active.base.clone(),
            active: Arc::new(active),
            store: RemoteStore::default(),
            memo: ContextMemo::default(),
        }
    }

    /// Run one unit against the current context and loaded documents.
    pub(super) fn run(&self, unit: &Unit) -> Result<Outcome, Halt> {
        let expander = Expander {
            contexts: ContextProcessor {
                store: &self.store,
                memo: &self.memo,
                limits: &self.limits,
            },
        };
        unit.run(expander, &self.active, self.base.as_ref())
    }

    /// Pull events until the next unit of work is complete.
    pub(super) async fn next_unit<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut EventSource<R>,
    ) -> Result<Next, DecodeError> {
        loop {
            let Some(event) = source.next().await? else {
                self.phase = Phase::End;
                return Ok(Next::End);
            };
            match (self.phase, event) {
                (Phase::Start, JsonEvent::StartArray) => self.phase = Phase::Array,
                (Phase::Start, JsonEvent::StartObject) => {
                    if self.form == InputForm::General {
                        let tree = self.tree(source, JsonEvent::StartObject, None).await?;
                        self.phase = Phase::End;
                        return Ok(Next::Unit(Unit::Document(tree)));
                    }
                    self.phase = Phase::Object {
                        context_seen: false,
                    };
                }
                (Phase::Start, _) => self.phase = Phase::End,
                (Phase::Array | Phase::Graph, JsonEvent::EndArray) => {
                    self.phase = if self.phase == Phase::Graph {
                        Phase::AfterGraph
                    } else {
                        Phase::End
                    };
                }
                (Phase::Array, event) => {
                    return Ok(Next::Unit(Unit::Element(
                        self.tree(source, event, None).await?,
                    )));
                }
                (Phase::Graph, event) => {
                    return Ok(Next::Unit(Unit::GraphMember(
                        self.tree(source, event, None).await?,
                    )));
                }
                (Phase::AfterGraph | Phase::Object { .. }, JsonEvent::EndObject) => {
                    self.phase = Phase::End;
                }
                (Phase::AfterGraph, JsonEvent::Key(key)) => {
                    return Err(DecodeError::StreamingOrder { key });
                }
                (Phase::Object { context_seen }, JsonEvent::Key(key)) => {
                    if let Some(next) = self.object_member(source, context_seen, key).await? {
                        return Ok(next);
                    }
                }
                (_, _) => self.phase = Phase::End,
            }
        }
    }

    async fn object_member<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut EventSource<R>,
        context_seen: bool,
        key: String,
    ) -> Result<Option<Next>, DecodeError> {
        match key.as_str() {
            "@context" if !context_seen => {
                let event = self.event(source).await?;
                let context = self.tree(source, event, None).await?;
                self.phase = Phase::Object { context_seen: true };
                Ok(Some(Next::Unit(Unit::Context(context))))
            }
            "@graph" => match self.event(source).await? {
                JsonEvent::StartArray => {
                    self.phase = Phase::Graph;
                    Ok(None)
                }
                event => {
                    let member = self.tree(source, event, None).await?;
                    self.phase = Phase::AfterGraph;
                    Ok(Some(Next::Unit(Unit::GraphMember(member))))
                }
            },
            _ => {
                // The object is a node; buffer its remaining members.
                let tree = self.tree(source, JsonEvent::StartObject, Some(key)).await?;
                self.phase = Phase::End;
                Ok(Some(Next::Unit(Unit::Document(tree))))
            }
        }
    }

    async fn event<R: AsyncRead + Unpin>(
        &self,
        source: &mut EventSource<R>,
    ) -> Result<JsonEvent, DecodeError> {
        source.next().await?.ok_or(DecodeError::Json(
            crate::json::JsonSyntaxError::UnexpectedEof,
        ))
    }

    /// Assemble one bounded value starting with `first`.
    async fn tree<R: AsyncRead + Unpin>(
        &self,
        source: &mut EventSource<R>,
        first: JsonEvent,
        key: Option<String>,
    ) -> Result<crate::json::JsonValue, DecodeError> {
        let order = match self.form {
            InputForm::General => KeyOrder::Any,
            InputForm::Streaming => KeyOrder::Streaming,
        };
        let limits = TreeLimits {
            max_bytes: self.limits.max_item_bytes,
        };
        let mut builder = TreeBuilder::new(limits, order);
        let mut event = first;
        let mut pending_key = key;
        loop {
            if let Some(value) = builder.push(event).map_err(tree_error)? {
                return Ok(value);
            }
            event = match pending_key.take() {
                Some(key) => JsonEvent::Key(key),
                None => self.event(source).await?,
            };
        }
    }
}

fn tree_error(error: TreeError) -> DecodeError {
    match error {
        TreeError::TooLarge { limit } => {
            DecodeError::ResourceLimit(ResourceLimit::ItemBytes { limit })
        }
        TreeError::StreamingOrder { key } => DecodeError::StreamingOrder { key },
    }
}

pub(super) fn limit_error(kind: LimitKind, limits: &ReadLimits) -> DecodeError {
    match kind {
        LimitKind::ContextTerms => DecodeError::ResourceLimit(ResourceLimit::ContextTerms {
            limit: limits.max_context_terms,
        }),
    }
}
