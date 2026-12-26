//! [`DefineScope`] — how far the terms of one context are defined.

use std::collections::HashMap;
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::ProcessFlags;
use crate::json::JsonObject;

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
        }
    }

    /// Whether `term` has yet to be defined.
    pub(super) fn pending(&self, term: &str) -> bool {
        self.local.contains_key(term) && self.defined.get(term) != Some(&true)
    }
}
