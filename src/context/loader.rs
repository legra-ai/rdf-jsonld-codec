use std::future::Future;

use iri_rfc3987::Iri;
use tokio::io::AsyncRead;

use super::LoadRefusal;

/// The JSON-LD profile requested for a remote document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RequestProfile {
    /// `http://www.w3.org/ns/json-ld#context`: a remote context document.
    Context,
    /// Any other JSON-LD document.
    Document,
}

/// A resolved request for a remote JSON-LD document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocumentRequest {
    url: Iri<String>,
    profile: RequestProfile,
}

impl DocumentRequest {
    pub(crate) fn new(url: Iri<String>, profile: RequestProfile) -> Self {
        Self { url, profile }
    }

    /// Absolute IRI, already resolved against the referring document.
    pub fn url(&self) -> &Iri<String> {
        &self.url
    }

    pub fn profile(&self) -> RequestProfile {
        self.profile
    }
}

/// A loader response: its final IRI after redirects and a streamed body.
///
/// Relative references in the body resolve against `document_url`.
pub struct RemoteDocument<B> {
    document_url: Iri<String>,
    body: B,
}

impl<B: AsyncRead + Unpin + Send> RemoteDocument<B> {
    pub fn new(document_url: Iri<String>, body: B) -> Self {
        Self { document_url, body }
    }

    pub(crate) fn into_parts(self) -> (Iri<String>, B) {
        (self.document_url, self.body)
    }
}

/// Caller-supplied asynchronous transport for remote JSON-LD documents.
///
/// The reader calls `load` only while a `next_quad` call is pending, with at
/// most one request in flight per reader. Dropping that call drops the
/// returned future. The body is read up to the configured context size
/// limit, so an implementation can stream it rather than buffer it.
pub trait DocumentLoader: Send + Sync + 'static {
    type Body: AsyncRead + Unpin + Send;

    fn load(
        &self,
        request: &DocumentRequest,
    ) -> impl Future<Output = Result<RemoteDocument<Self::Body>, LoadRefusal>> + Send;
}

/// The loader type of a reader that refuses every remote context.
#[derive(Debug, Clone, Copy)]
pub enum NoDocumentLoader {}

impl DocumentLoader for NoDocumentLoader {
    type Body = tokio::io::Empty;

    async fn load(&self, _: &DocumentRequest) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        match *self {}
    }
}
