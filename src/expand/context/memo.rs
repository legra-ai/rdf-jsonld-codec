//! What earlier context processing resulted in.

use std::cell::RefCell;
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::ActiveContext;
use super::scope_memo::ScopeMemo;
use crate::budget::Retained;
use crate::expand::iri::is_absolute;
use crate::json::JsonValue;
use crate::limits::ReadLimits;

/// The last context, and what it resulted in.
pub(super) struct Entry {
    pub(super) input: ActiveContext,
    pub(super) local: JsonValue,
    /// What `local` takes of memory.
    pub(super) local_bytes: usize,
    pub(super) base_url: Option<Arc<Iri<String>>>,
    pub(super) output: ActiveContext,
    /// The term limit the output was accepted under.
    pub(super) max_terms: Option<usize>,
    /// Whether the context lost nothing, so that there is nothing to tell in
    /// another document.
    pub(super) is_whole: bool,
    /// Whether an earlier document left this entry; see
    /// [`ContextMemo::recycled`].
    pub(super) inherited: bool,
}

impl Entry {
    /// The output for `input`, if processing would produce exactly it.
    fn output_for(
        &self,
        input: &ActiveContext,
        local: &JsonValue,
        base_url: Option<&Arc<Iri<String>>>,
        limits: &ReadLimits,
        max_bytes: usize,
    ) -> Option<ActiveContext> {
        if self.max_terms != limits.max_context_terms || !self.input.same_mappings(input) {
            return None;
        }
        let same_base = self.input.same_base(input) && self.base_url.as_ref() == base_url;
        if !(same_base || self.inherited) || self.local != *local {
            return None;
        }
        let added = self.output.bytes - self.input.bytes;
        let bytes = input.bytes.saturating_add(added);
        if bytes > max_bytes {
            return None;
        }
        let mut output = self.output.clone();
        output.bytes = bytes;
        if !same_base {
            // An inherited result passes the base IRIs through.
            output.base.clone_from(&input.base);
            output.original_base.clone_from(&input.original_base);
        }
        Some(output)
    }

    /// Whether another document may use this entry: processing it read no
    /// base IRI and no remote document, and it is small enough to keep.
    fn outlives_document(&self) -> bool {
        self.inherited
            || (self.is_whole
                && self.input.terms.is_empty()
                && self.input.previous.get().is_none()
                && self.local.items().iter().all(JsonValue::is_self_contained)
                && self.local.text_within(Retained::TEXT).is_some())
    }
}

/// Repeated embedded contexts, such as one `@context` per top-level array
/// element, are processed once, and so are the contexts of terms. Processing
/// is pure, so reuse is exact.
#[derive(Default)]
pub(crate) struct ContextMemo {
    // bounded: one entry, whose local context is within what
    // `ReadLimits::max_context_bytes` leaves.
    entry: RefCell<Option<Entry>>,
    // bounded: by what `ReadLimits::max_context_bytes` leaves.
    pub(super) scopes: RefCell<ScopeMemo>,
}

impl ContextMemo {
    pub(super) fn get(
        &self,
        input: &ActiveContext,
        local: &JsonValue,
        base_url: Option<&Arc<Iri<String>>>,
        limits: &ReadLimits,
        max_bytes: usize,
    ) -> Option<ActiveContext> {
        let entry = self.entry.borrow();
        entry
            .as_ref()?
            .output_for(input, local, base_url, limits, max_bytes)
    }

    /// What `local` takes, if it fits within `max_bytes` beside active contexts of
    /// `bytes`. The last context has made place for it then.
    pub(super) fn room_for(
        &self,
        local: &JsonValue,
        bytes: usize,
        max_bytes: usize,
    ) -> Option<usize> {
        *self.entry.borrow_mut() = None;
        let local_bytes = local.retained_bytes();
        (local_bytes <= max_bytes.saturating_sub(bytes)).then_some(local_bytes)
    }

    pub(super) fn put(&self, entry: Entry) {
        *self.entry.borrow_mut() = Some(entry);
    }

    /// Give up the last context, and then the results for terms, unless they fit
    /// within `max_bytes` beside active contexts of `bytes`.
    ///
    /// The last context stays if it can: without it the next item that repeats it
    /// gets a new active context, for which no result is known.
    pub(super) fn leave_room_for(&self, bytes: usize, max_bytes: usize) {
        let most = max_bytes.saturating_sub(bytes);
        if self.local_bytes() > most {
            *self.entry.borrow_mut() = None;
        }
        self.scopes
            .borrow_mut()
            .shrink_to(most - self.local_bytes());
    }

    /// What the last context takes, as it was written.
    pub(super) fn local_bytes(&self) -> usize {
        let entry = self.entry.borrow();
        entry.as_ref().map_or(0, |entry| entry.local_bytes)
    }

    /// An item of `bytes` of JSON is done. The results may still hold it.
    pub(crate) fn finish_item(&self, bytes: usize, max_bytes: usize) {
        let most = max_bytes.saturating_sub(self.local_bytes());
        self.scopes.borrow_mut().finish_item(bytes, most);
    }

    /// The memo for another document, whose base IRI, loaded documents and
    /// limits may differ. It keeps its entry only when the result depends on
    /// none of them but the term limit, which is compared on use.
    pub(crate) fn recycled(self) -> Self {
        let entry = self
            .entry
            .into_inner()
            .filter(Entry::outlives_document)
            .map(|entry| Entry {
                inherited: true,
                ..entry
            });
        Self {
            entry: RefCell::new(entry),
            ..Self::default()
        }
    }
}

impl JsonValue {
    /// Whether this local context maps terms from its own text alone: an
    /// object that names no other context, at any depth, does not read or
    /// change the base IRI, and leaves no previous context behind.
    fn is_self_contained(&self) -> bool {
        // `null` and strings reset to the original base or load a document.
        let Self::Object(context) = self else {
            return false;
        };
        context.iter().all(|(key, value)| match key.as_str() {
            "@base" | "@import" | "@propagate" => false,
            // Anything else resolves against the base.
            "@vocab" => value.as_str().is_some_and(is_absolute),
            _ => !value
                .as_object()
                .is_some_and(|definition| definition.contains_key("@context")),
        })
    }

    /// What is left of `budget` after this value's text and nodes, or
    /// `None` when they exceed it.
    fn text_within(&self, budget: usize) -> Option<usize> {
        self.descendants().try_fold(budget, |rest, (key, value)| {
            let text = value.as_str().map_or(0, str::len) + key.map_or(0, |key| key.len());
            rest.checked_sub(Self::weight(text))
        })
    }
}

impl ActiveContext {
    /// Whether two contexts share their term map and agree on every other
    /// part but the base IRIs.
    fn same_mappings(&self, other: &Self) -> bool {
        self.terms.is_same(&other.terms)
            && self.vocab == other.vocab
            && self.language == other.language
            && self.direction == other.direction
            && self.mode == other.mode
            && self.keywords == other.keywords
            && self.data_loss == other.data_loss
            && self.expanded_term_prefixes == other.expanded_term_prefixes
            && match (self.previous.get(), other.previous.get()) {
                (None, None) => true,
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                _ => false,
            }
    }

    fn same_base(&self, other: &Self) -> bool {
        self.base == other.base && self.original_base == other.original_base
    }
}
