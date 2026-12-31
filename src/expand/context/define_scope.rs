//! [`DefineScope`] — how far the terms of one context are defined.

use std::collections::HashMap;
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::ProcessFlags;
use super::terms::Terms;
use crate::expand::halt::{Expanded, Halt};
use crate::json::JsonObject;
use crate::reader::ResourceLimit;

/// The local context being defined and the per-term progress markers.
pub(crate) struct DefineScope<'a> {
    pub(super) local: &'a JsonObject,
    // bounded: one marker per key of the bounded local context.
    pub(super) defined: HashMap<String, bool>,
    pub(super) base_url: Option<&'a Arc<Iri<String>>>,
    pub(super) protected: bool,
    pub(super) flags: ProcessFlags,
    pub(super) remote: Vec<String>,
    /// Whether a definition is not what it was before.
    pub(super) has_changes: bool,
    /// The terms that the active context has once all that are started have a
    /// definition: those of the contexts around this one count too.
    terms: usize,
    /// The most that it may have.
    most: Option<usize>,
}

impl<'a> DefineScope<'a> {
    pub(crate) fn new(
        local: &'a JsonObject,
        base_url: Option<&'a Arc<Iri<String>>>,
        protected: bool,
        flags: ProcessFlags,
        remote: &[String],
    ) -> Self {
        Self {
            local,
            defined: HashMap::new(),
            base_url,
            protected,
            flags,
            remote: remote.to_vec(),
            has_changes: false,
            terms: 0,
            most: None,
        }
    }

    /// Allow the active context no more than `most` terms. It has those of
    /// `around` now, and keeps the ones that this context does not define.
    pub(super) fn with_most_terms(mut self, most: Option<usize>, around: &Terms) -> Self {
        if most.is_some() && !around.is_empty() {
            let again = self.local.keys().filter(|key| around.get(key).is_some());
            self.terms = around.len() - again.count();
        }
        self.most = most;
        self
    }

    /// Count the term whose definition starts, before it asks for others.
    pub(super) fn start(&mut self) -> Expanded<()> {
        self.terms += 1;
        match self.most {
            Some(limit) if self.terms > limit => {
                Err(Halt::Limit(ResourceLimit::ContextTerms { limit }))
            }
            _ => Ok(()),
        }
    }

    /// `term` was started and gets no definition, which it `had` before.
    pub(super) fn leave_out(&mut self, term: &str, had: bool) {
        self.terms -= 1;
        self.has_changes |= had;
        self.defined.insert(term.to_owned(), true);
    }

    /// Whether `term` has yet to be defined.
    pub(super) fn pending(&self, term: &str) -> bool {
        self.local.contains_key(term) && self.defined.get(term) != Some(&true)
    }
}
