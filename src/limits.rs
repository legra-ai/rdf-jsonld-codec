//! Typed resource bounds of one JSON-LD read.

use std::num::NonZeroUsize;

use memory_budget::reader::{MemoryBudget, MemoryBudgetError};

use crate::allowance::Allowance;
use crate::budget::MemoryPlan;
use crate::expand::resolved_limit::ResolvedLimit;

/// Resource bounds applied while reading one document.
///
/// Every buffer the reader retains is bounded by one of these values or by
/// the remote context limits of its [`crate::ContextResolver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadLimits {
    pub(crate) max_depth: usize,
    pub(crate) max_value_bytes: usize,
    pub(crate) max_item_bytes: usize,
    pub(crate) max_item_memory_bytes: Option<usize>,
    pub(crate) max_context_terms: Option<usize>,
    pub(crate) max_context_steps: Option<usize>,
    pub(crate) max_context_bytes: Allowance,
    pub(crate) max_expanded_bytes: Allowance,
    pub(crate) max_resolved_iri_bytes: ResolvedLimit,
    pub(crate) max_remote_context_depth: usize,
    pub(crate) memory: MemoryPlan,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_depth: 256,
            max_value_bytes: 1024 * 1024,
            max_item_bytes: 16 * 1024 * 1024,
            max_item_memory_bytes: None,
            max_context_terms: None,
            max_context_steps: None,
            max_context_bytes: Allowance::Growing,
            max_expanded_bytes: Allowance::Growing,
            max_resolved_iri_bytes: ResolvedLimit::default(),
            max_remote_context_depth: 32,
            memory: MemoryPlan::DEFAULT_PLAN,
        }
    }
}

impl ReadLimits {
    /// The smallest memory budget: a 512-byte input window.
    pub const MINIMUM_MEMORY_BUDGET: MemoryBudget = MemoryPlan::MINIMUM;

    /// The default memory budget: a 2 KiB input window.
    pub const DEFAULT_MEMORY_BUDGET: MemoryBudget = MemoryPlan::DEFAULT;

    /// The bytes of the reader's input window. A window larger than 2 KiB
    /// starts at 2 KiB and doubles while reads fill it. The budget changes
    /// speed and memory, never which statements are read or when one is
    /// returned.
    ///
    /// It is *not* a cap on the reader's whole heap. What a document forces
    /// the reader to hold comes on top, under the other limits: the retained
    /// item and its expansion, a token longer than the window, contexts
    /// and up to 1024 names in each of three tables. The
    /// README lists every part.
    ///
    /// # Errors
    ///
    /// A budget below [`ReadLimits::MINIMUM_MEMORY_BUDGET`].
    pub fn with_memory_budget(mut self, budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        self.memory = MemoryPlan::try_new(budget)?;
        Ok(self)
    }

    /// The most terms in a chain where each is defined with the next, as in
    /// `{"a": "b:a", "b": "c:b", "c": "urn:c:"}`. It goes on in the context of
    /// a term. Such chains have two or three terms; a longer one than this is
    /// [`crate::ResourceLimit::TermChain`].
    pub const MAX_TERM_CHAIN: usize = 256;

    /// The highest [`Self::with_max_depth`]. Documents nested this deep are
    /// read within a 2 MiB stack, which grows on the heap; the README says by
    /// how much.
    pub const MAX_DEPTH: usize = 10_000;

    /// Deepest nesting of JSON arrays and objects; the default is 256. A
    /// value above [`Self::MAX_DEPTH`] counts as that.
    #[must_use]
    pub fn with_max_depth(mut self, value: NonZeroUsize) -> Self {
        self.max_depth = value.get().min(Self::MAX_DEPTH);
        self
    }

    /// Largest single JSON token, such as one string without its quotes, in
    /// bytes as the document has them.
    #[must_use]
    pub fn with_max_value_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_value_bytes = value.get();
        self
    }

    /// Largest retained item. An item is one top-level array element, one
    /// streamed `@graph` member, a context, or a whole top-level object that
    /// cannot stream; it is measured as decoded payload plus 16 bytes per token.
    /// A reader that keeps the places of member names, to tell where a loss is,
    /// counts 32 bytes more for each new name.
    #[must_use]
    pub fn with_max_item_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_item_bytes = value.get();
        self
    }

    /// Most memory of one item, as it is parsed and expanded. By default there is
    /// no such limit: then [`Self::with_max_item_bytes`] bounds it at a
    /// multiple, up to about 30 times. Items of many small values take
    /// the most.
    ///
    /// A JSON literal in the form of RFC 8785 counts up to about three times what it
    /// takes while it is written.
    ///
    /// All that the item takes counts before it is taken: its text, the places of
    /// its members and values, and larger places while a list moves to one. So
    /// one long literal can take most of the limit, and many small members reach
    /// it with little text. A value that expands to null gives back all that it
    /// held. What the reader keeps from item to item is not a part
    /// of it, such as its input window and tables of names, and neither are
    /// processed contexts, which have [`Self::with_max_context_bytes`].
    ///
    /// The nodes of a top-level `@graph` wait for its end, for an `@id` can follow
    /// that names it. They may take a quarter of the limit, besides the node that
    /// is being read. With more, the array streams as it does when it is larger
    /// than an item, and each node has the limit to itself.
    ///
    /// While such an array begins to stream, the reader can hold up to 2¼ times this
    /// limit: the nodes that waited, the node read last, and the one being
    /// expanded.
    ///
    /// The reader also remembers the JSON of the context that it processed last, for
    /// the next item may repeat it. That counts towards
    /// [`Self::with_max_context_bytes`], and can take up to this limit once more.
    ///
    /// Then nothing may follow such an array. If a `@context`, an `@id` or another
    /// member does, the document is refused with
    /// [`DecodeError::StreamingOrder`](crate::DecodeError::StreamingOrder), which
    /// names the member, and
    /// [`JsonLdReader::error_position`](crate::JsonLdReader::error_position) tells
    /// where it is. The statements before that error were made without that
    /// member, so do not keep them. Put `@context` first and `@graph` last, or
    /// set a higher limit.
    #[must_use]
    pub fn with_max_item_memory_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_item_memory_bytes = Some(value.get());
        self
    }

    /// Most term definitions in one active context, with those that it has from
    /// the contexts around it. By default there is no such
    /// limit: [`Self::with_max_context_bytes`] and
    /// [`Self::with_max_context_steps`] bound what the terms cost.
    #[must_use]
    pub fn with_max_context_terms(mut self, value: NonZeroUsize) -> Self {
        self.max_context_terms = Some(value.get());
        self
    }

    /// Most steps that processing the contexts of the whole document may take,
    /// however long it is.
    ///
    /// Defining a term is a step, and so is every 256 bytes of its text. They
    /// count each time a context is processed. A context that applies again
    /// where it did before takes none, as long as the reader remembers the
    /// result. A step takes about a microsecond.
    ///
    /// The default depends on the document: 1,048,576 steps, and 2 for each byte
    /// of it and of the contexts loaded for it. In a stream each item has the
    /// steps for its own bytes, and can use what is left of the first million.
    /// Later items fill that up again. So a stream may have any length, but does
    /// not save up steps for one item.
    #[must_use]
    pub fn with_max_context_steps(mut self, value: NonZeroUsize) -> Self {
        self.max_context_steps = Some(value.get());
        self
    }

    /// Most memory of the active contexts that are in use at the same time: a
    /// context and all those that it is nested in or made from.
    ///
    /// The default is 16 MiB and 32 bytes for each byte read so far, of the
    /// document and of the contexts loaded for it. Bytes beyond
    /// [`Self::with_max_item_bytes`] do not count, so that a long stream does
    /// not raise it without end.
    ///
    /// A context shares with the ones around it whatever it does not change.
    /// What it adds counts: about 256 bytes for each term it defines, and all
    /// text, such as an IRI that a relative `@vocab` makes longer at each
    /// level.
    ///
    /// What is left is for the results of the contexts of terms, which the
    /// reader remembers for the next use. They give way to contexts in use, so
    /// they never make a document exceed this limit.
    ///
    /// The JSON of the context processed last is remembered too, if it fits beside
    /// the contexts in use. If it does not, an item that repeats that context has
    /// it processed again, which takes more time and more of
    /// [`Self::with_max_context_steps`].
    #[must_use]
    pub fn with_max_context_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_context_bytes = Allowance::Fixed(value.get());
        self
    }

    /// Most text that expansion may add to one item, which is measured as in
    /// [`Self::with_max_item_bytes`]. The default is as for
    /// [`Self::with_max_context_bytes`].
    ///
    /// Expansion joins what the document writes to a `@vocab`, a prefix or a
    /// base IRI: `name` can become `http://schema.org/name`, and here adds 18
    /// bytes. Only what is added counts, so the size of a literal does not
    /// matter. Text that several places share counts once: the IRI of a term, a
    /// language, a datatype, and a property that nodes repeat.
    #[must_use]
    pub fn with_max_expanded_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_expanded_bytes = Allowance::Fixed(value.get());
        self
    }

    /// Longest IRI that a term, a prefix, `@vocab` or a base makes longer than
    /// what the document has in its place. By default there is no such limit.
    ///
    /// An IRI that is written in full is not longer than that, so only
    /// [`Self::with_max_value_bytes`] applies to it. When the base itself is
    /// longer than this, a relative reference is
    /// [`ResourceLimit::BaseIri`](crate::ResourceLimit::BaseIri), however short
    /// its IRI.
    #[must_use]
    pub fn with_max_resolved_iri_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_resolved_iri_bytes = ResolvedLimit::new(value.get());
        self
    }

    /// Deepest chain of remote contexts; beyond it a `context overflow`.
    #[must_use]
    pub fn with_max_remote_context_depth(mut self, value: NonZeroUsize) -> Self {
        self.max_remote_context_depth = value.get();
        self
    }

    /// The bytes that raise a growing limit after `read` bytes of JSON: an item
    /// has no more.
    pub(crate) fn growth(&self, read: usize) -> usize {
        read.min(self.max_item_bytes)
    }

    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    pub fn max_value_bytes(&self) -> usize {
        self.max_value_bytes
    }

    pub fn max_item_bytes(&self) -> usize {
        self.max_item_bytes
    }

    /// `None` for the default: no limit of its own.
    pub fn max_item_memory_bytes(&self) -> Option<usize> {
        self.max_item_memory_bytes
    }

    /// `None` for the default: no limit of its own.
    pub fn max_context_terms(&self) -> Option<usize> {
        self.max_context_terms
    }

    /// `None` for the default, which grows with the document.
    pub fn max_context_steps(&self) -> Option<usize> {
        self.max_context_steps
    }

    /// `None` for the default, which grows with the document.
    pub fn max_context_bytes(&self) -> Option<usize> {
        self.max_context_bytes.fixed()
    }

    /// `None` for the default, which grows with the document.
    pub fn max_expanded_bytes(&self) -> Option<usize> {
        self.max_expanded_bytes.fixed()
    }

    /// `None` for the default: no limit of its own.
    pub fn max_resolved_iri_bytes(&self) -> Option<usize> {
        self.max_resolved_iri_bytes.bytes()
    }

    pub fn max_remote_context_depth(&self) -> usize {
        self.max_remote_context_depth
    }
}
