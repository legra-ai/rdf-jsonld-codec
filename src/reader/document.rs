//! The top-level document driver: decides what to buffer and what to stream.

mod held;
mod whole;

use std::sync::Arc;

use iri_rfc3987::Iri;
use tokio::io::AsyncRead;

use super::input::{EventSource, ItemRoom};
use super::unit::{Outcome, Unit};
use super::{DecodeError, InputForm, ResourceLimit};
use crate::expand::context::{
    ActiveContext, ContextMemo, ContextProcessor, ContextSteps, NameMemo, RemoteDocumentBody,
    RemoteStore,
};
use crate::expand::{AddedText, Expander, Halt};
use crate::indexes::{IgnoredIndexes, IndexTally};
use crate::jcs::JsonLiteralForm;
use crate::json::{JsonEvent, Key, KeyOrder, TreeBuilder, TreeError, TreeLimits, TreeScratch};
use crate::limits::ReadLimits;
use crate::losses::{LossLog, LossTally};
use crate::memory::Parsed;
use whole::Backlog;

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
    compound_literals: bool,
    pub(super) rdflib_scoped_contexts: bool,
    pub(super) ignore_null_datatypes: bool,
    pub(super) json_literals: JsonLiteralForm,
    /// Present if they are counted.
    indexes: Option<IgnoredIndexes>,
    base: Option<Arc<Iri<String>>>,
    pub(super) active: Arc<ActiveContext>,
    /// The context of a top-level object expanded whole, once processed.
    whole: Option<Arc<ActiveContext>>,
    store: RemoteStore,
    /// The JSON of the contexts that came from elsewhere.
    loaded_bytes: usize,
    /// The bytes until the end of the last item.
    finished: usize,
    /// Those and the loaded ones that already gave steps.
    counted: usize,
    memo: ContextMemo,
    steps: ContextSteps,
    names: NameMemo,
    builder: TreeBuilder,
    /// The memory of the unit that comes next, before it is expanded.
    parsed: Parsed,
    /// Units of a top-level object that began to stream, before the next
    /// read.
    backlog: Backlog,
}

/// A unit ready to expand, or the end of the document.
pub(super) enum Next {
    Unit(Unit),
    End,
}

impl Document {
    /// A document read with the memos and scratch of an earlier one.
    pub(super) fn new(
        form: InputForm,
        limits: ReadLimits,
        compound_literals: bool,
        active: ActiveContext,
        memo: ContextMemo,
        names: NameMemo,
        scratch: TreeScratch,
    ) -> Self {
        let repeats = active.data_loss;
        Self {
            phase: Phase::Start,
            form,
            limits,
            compound_literals,
            rdflib_scoped_contexts: false,
            ignore_null_datatypes: false,
            json_literals: JsonLiteralForm::default(),
            indexes: None,
            base: active.base.clone(),
            active: Arc::new(active),
            whole: None,
            store: RemoteStore::default(),
            loaded_bytes: 0,
            finished: 0,
            counted: 0,
            memo,
            steps: ContextSteps::new(limits.max_context_steps),
            names,
            builder: TreeBuilder::with_scratch(
                TreeLimits {
                    max_bytes: limits.max_item_bytes,
                    max_memory: limits.max_item_memory_bytes.unwrap_or(usize::MAX),
                    repeats,
                },
                match form {
                    InputForm::General => KeyOrder::Any,
                    InputForm::Streaming => KeyOrder::Streaming,
                },
                scratch,
            ),
            parsed: Parsed::default(),
            backlog: Backlog::default(),
        }
    }

    /// Count the indexes that are left out.
    pub(super) fn counting_indexes(mut self) -> Self {
        self.indexes = Some(IgnoredIndexes::default());
        self
    }

    /// The indexes left out so far, if they are counted.
    pub(super) const fn indexes(&self) -> Option<IgnoredIndexes> {
        self.indexes
    }

    /// What another document may use: nothing that depends on this one.
    pub(super) fn into_parts(self) -> (ContextMemo, NameMemo, TreeScratch) {
        (
            self.memo.recycled(),
            self.names.recycled(),
            self.builder.into_scratch(),
        )
    }

    /// Count the JSON of a context that is not in the document.
    pub(super) fn count_loaded(&mut self, bytes: usize) {
        self.loaded_bytes = self.loaded_bytes.saturating_add(bytes);
    }

    /// Keep the context that `bytes` of JSON at `url` hold.
    pub(super) fn load(&mut self, url: &Iri<String>, bytes: usize, document: RemoteDocumentBody) {
        self.count_loaded(bytes);
        self.store.insert(url.as_str().to_owned(), document);
    }

    /// What was lost when the JSON values of the document were made, since
    /// this was last asked.
    pub(super) fn take_losses(&mut self) -> LossLog {
        self.builder.take_losses()
    }

    /// The context in force at the top level of the document.
    pub(super) fn context(&self) -> &ActiveContext {
        self.whole.as_ref().unwrap_or(&self.active)
    }

    /// Run one unit against the current context and loaded documents, after
    /// `read` bytes of this one.
    pub(super) fn run(
        &mut self,
        unit: &Unit,
        read: usize,
        losses: &LossTally<'_>,
    ) -> Result<Outcome, Halt> {
        let bytes = read.saturating_add(self.loaded_bytes);
        self.steps.begin(bytes - self.counted);
        self.counted = bytes;
        let growth = self.limits.growth(bytes);
        let indexes = self.indexes.map(IndexTally::new);
        let max_context_bytes = self.limits.max_context_bytes.after(growth);
        // An earlier attempt is gone.
        let memory = self.builder.memory();
        memory.restart(self.parsed);
        let added = AddedText::new(self.limits.max_expanded_bytes.after(growth), memory);
        let expander = Expander {
            in_list: false,
            contexts: ContextProcessor {
                store: &self.store,
                memo: &self.memo,
                steps: &self.steps,
                limits: &self.limits,
                max_bytes: max_context_bytes,
                losses,
            },
            names: &self.names,
            added: &added,
            memory,
            json_literals: self.json_literals,
            compound_literals: self.compound_literals,
            rdflib_scoped_contexts: self.rdflib_scoped_contexts,
            ignore_null_datatypes: self.ignore_null_datatypes,
            indexes: indexes.as_ref(),
        };
        let base = self.base.as_ref();
        if self.whole.is_none() {
            self.whole = unit
                .document_context(expander, &self.active, base)?
                .map(Arc::new);
        }
        let outcome = unit.run(expander, &self.active, base)?;
        memory.finish(self.parsed)?;
        self.indexes = indexes.map(|indexes| indexes.total());
        self.memo
            .finish_item(read.saturating_sub(self.finished), max_context_bytes);
        self.finished = read;
        self.steps.finish();
        Ok(outcome)
    }

    /// Pull events until the next unit of work is complete.
    pub(super) async fn next_unit<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut EventSource<R>,
    ) -> Result<Next, DecodeError> {
        self.builder.memory().restart(Parsed::default());
        let next = self.read_unit(source).await?;
        self.parsed = self.builder.memory().parsed();
        Ok(next)
    }

    async fn read_unit<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut EventSource<R>,
    ) -> Result<Next, DecodeError> {
        if let Some((unit, parsed)) = self.backlog.next() {
            self.builder.memory().restart(parsed);
            return Ok(Next::Unit(unit));
        }
        loop {
            let Some(event) = source.next_of_item(self.room(0)).await? else {
                self.phase = Phase::End;
                return Ok(Next::End);
            };
            match (self.phase, event) {
                (Phase::Start, JsonEvent::StartArray) => self.phase = Phase::Array,
                (Phase::Start, JsonEvent::StartObject) => {
                    if self.form == InputForm::General {
                        return self.top_level_object(source).await.map(Next::Unit);
                    }
                    self.phase = Phase::Object {
                        context_seen: false,
                    };
                }
                (Phase::Start, scalar) => {
                    self.phase = Phase::End;
                    return Ok(Next::Unit(Unit::Document(
                        self.tree(source, scalar, None).await?,
                    )));
                }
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
                    return Err(DecodeError::StreamingOrder { key: key.into() });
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
        key: Key,
    ) -> Result<Option<Next>, DecodeError> {
        match &*key {
            "@context" if !context_seen => {
                let event = Self::event(source, self.room(0)).await?;
                let context = self.tree(source, event, None).await?;
                self.phase = Phase::Object { context_seen: true };
                Ok(Some(Next::Unit(Unit::Context(
                    context.into_shared_context(),
                ))))
            }
            "@graph" => match Self::event(source, self.room(0)).await? {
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

    /// The next event of an item that has no more than `room`.
    async fn event<R: AsyncRead + Unpin>(
        source: &mut EventSource<R>,
        room: ItemRoom,
    ) -> Result<JsonEvent, DecodeError> {
        let event = source.next_of_item(room).await?;
        event.ok_or(DecodeError::Json(
            crate::json::JsonSyntaxError::UnexpectedEof,
        ))
    }

    /// Assemble one bounded value starting with `first`.
    async fn tree<R: AsyncRead + Unpin>(
        &mut self,
        source: &mut EventSource<R>,
        first: JsonEvent,
        key: Option<Key>,
    ) -> Result<crate::json::JsonValue, DecodeError> {
        // The name before it, or another one that came with it.
        self.hold_names(source.take_name_bytes())?;
        if let Some(value) = self.builder.push(first).map_err(tree_error)? {
            return Ok(value);
        }
        if let Some(key) = key
            && let Some(value) = self.builder.push(JsonEvent::Key(key)).map_err(tree_error)?
        {
            return Ok(value);
        }
        // Events already in the window are assembled without awaiting.
        loop {
            while let Some(event) = source.buffered(self.room(self.builder.bytes()))? {
                self.hold_names(source.take_name_bytes())?;
                if let Some(value) = self.builder.push(event).map_err(tree_error)? {
                    return Ok(value);
                }
            }
            source.fill_item(self.room(self.builder.bytes())).await?;
        }
    }
}

fn tree_error(error: TreeError) -> DecodeError {
    match error {
        TreeError::TooLarge { limit } => {
            DecodeError::ResourceLimit(ResourceLimit::ItemBytes { limit })
        }
        TreeError::TooMuchMemory(limit) => DecodeError::ResourceLimit(limit),
        TreeError::StreamingOrder { key } => DecodeError::StreamingOrder { key },
        TreeError::Repeated(lost) => DecodeError::DataLoss(lost),
    }
}
