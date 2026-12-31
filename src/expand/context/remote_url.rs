//! The IRIs of the contexts that a context refers to.

use std::sync::Arc;

use iri_rfc3987::Iri;

use super::ContextProcessor;
use crate::expand::halt::Expanded;

impl ContextProcessor<'_> {
    /// The document that `reference` stands for, if it is an IRI.
    pub(super) fn url(
        &self,
        reference: &str,
        base_url: Option<&Arc<Iri<String>>>,
    ) -> Expanded<Option<Iri<String>>> {
        let limit = self.limits.max_resolved_iri_bytes;
        limit.resolve_absolute(reference, base_url.map(Arc::as_ref))
    }

    /// Take the steps for resolving a reference to `url`.
    pub(super) fn take_url(
        &self,
        url: &Iri<String>,
        base_url: Option<&Arc<Iri<String>>>,
    ) -> Expanded<()> {
        let base = base_url.map_or(0, |base| base.as_str().len());
        self.steps.take_text(url.as_str().len() + base)
    }
}
