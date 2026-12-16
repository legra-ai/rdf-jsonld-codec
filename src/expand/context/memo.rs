//! A one-entry memo of the most recent context processing result.

use std::cell::RefCell;
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::ActiveContext;
use crate::json::JsonValue;

struct Entry {
    input: ActiveContext,
    local: JsonValue,
    base_url: Option<Iri<String>>,
    output: ActiveContext,
}

/// Repeated embedded contexts, such as one `@context` per top-level array
/// element, are processed once. Processing is pure, so reuse is exact.
#[derive(Default)]
pub(crate) struct ContextMemo {
    // bounded: one entry, holding one bounded local context.
    entry: RefCell<Option<Entry>>,
}

impl ContextMemo {
    pub(super) fn get(
        &self,
        input: &ActiveContext,
        local: &JsonValue,
        base_url: Option<&Iri<String>>,
    ) -> Option<ActiveContext> {
        let entry = self.entry.borrow();
        let entry = entry.as_ref()?;
        (entry.input.same_as(input) && entry.base_url.as_ref() == base_url && entry.local == *local)
            .then(|| entry.output.clone())
    }

    pub(super) fn put(
        &self,
        input: &ActiveContext,
        local: &JsonValue,
        base_url: Option<&Iri<String>>,
        output: &ActiveContext,
    ) {
        *self.entry.borrow_mut() = Some(Entry {
            input: input.clone(),
            local: local.clone(),
            base_url: base_url.cloned(),
            output: output.clone(),
        });
    }
}

impl ActiveContext {
    /// Identity of two contexts that share their term map.
    fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.terms, &other.terms)
            && self.base == other.base
            && self.original_base == other.original_base
            && self.vocab == other.vocab
            && self.language == other.language
            && self.direction == other.direction
            && self.mode == other.mode
            && match (&self.previous, &other.previous) {
                (None, None) => true,
                (Some(left), Some(right)) => Arc::ptr_eq(left, right),
                _ => false,
            }
    }
}
