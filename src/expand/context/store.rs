//! Remote context documents loaded for one input document.

use std::collections::HashMap;
use std::sync::Arc;

use iri_rfc3987::Iri;

use crate::json::JsonValue;

/// A loaded remote document: its final IRI and its parsed body, or the
/// error code its body produced.
#[derive(Debug)]
pub(crate) struct RemoteDocumentBody {
    pub(crate) document_url: Arc<Iri<String>>,
    pub(crate) body: Option<JsonValue>,
}

/// Remote documents of one input document, keyed by requested IRI.
#[derive(Debug, Default)]
pub(crate) struct RemoteStore {
    // bounded: at most `max_loads_per_document` entries of at most
    // `max_context_bytes` source bytes each.
    documents: HashMap<String, Arc<RemoteDocumentBody>>,
}

impl RemoteStore {
    pub(crate) fn get(&self, url: &str) -> Option<Arc<RemoteDocumentBody>> {
        self.documents.get(url).cloned()
    }

    pub(crate) fn insert(&mut self, url: String, document: RemoteDocumentBody) {
        self.documents.insert(url, Arc::new(document));
    }
}
