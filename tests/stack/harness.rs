//! Reading on a thread with a small stack, and documents to read there.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DecodeError, DocumentLoader,
    DocumentRequest, JsonLdReader, LoadRefusal, ReadLimits, ReadOptions, RemoteDocument,
};
use rdf_structural_model::Quad;

const STACK: usize = 2 * 1024 * 1024;

pub fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

/// Options that ask for more depth than there is.
pub fn options() -> ReadOptions {
    let mut options = ReadOptions::new(iri("urn:scope"));
    options.max_bytes = 1 << 30;
    options.limits = ReadLimits::default().with_max_depth(NonZeroUsize::MAX);
    options
}

/// `inner` in `levels` pairs of `open` and `close`.
pub fn nest(levels: usize, open: &str, inner: &str, close: &str) -> String {
    format!("{}{inner}{}", open.repeat(levels), close.repeat(levels))
}

/// Contexts loaded by their IRI.
#[derive(Default)]
pub struct Contexts(pub BTreeMap<String, String>);

impl DocumentLoader for Contexts {
    type Body = Cursor<Vec<u8>>;

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        let url = request.url();
        let body = self
            .0
            .get(url.as_str())
            .ok_or_else(|| LoadRefusal::new("unknown"))?;
        Ok(RemoteDocument::new(
            url.clone(),
            Cursor::new(body.clone().into_bytes()),
        ))
    }
}

impl Contexts {
    pub fn resolver(self) -> ContextResolver<Self> {
        let size = |value| NonZeroUsize::new(value).unwrap();
        ContextResolver::new(
            self,
            ContextLimits::new(size(1 << 20), size(1000)),
            ContextCacheLimits::new(size(100), size(1 << 26)),
        )
    }
}

/// Run `work` on a Tokio runtime of a thread with [`STACK`].
pub fn on_small_stack<T, F>(work: impl FnOnce() -> F + Send + 'static) -> T
where
    T: Send + 'static,
    F: Future<Output = T>,
{
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(work())
        })
        .unwrap()
        .join()
        .unwrap()
}

/// The statements of `document`, read under `options` on a small stack.
pub fn quads_with(
    document: String,
    contexts: Contexts,
    options: ReadOptions,
) -> Result<Vec<Quad>, DecodeError> {
    on_small_stack(move || async move {
        let mut reader =
            JsonLdReader::with_resolver(document.as_bytes(), options, contexts.resolver())?;
        let mut quads = Vec::new();
        while let Some(quad) = reader.next_quad().await? {
            quads.push(quad);
        }
        Ok(quads)
    })
}

/// The number of statements of `document`.
pub fn read(document: String, contexts: Contexts) -> Result<usize, DecodeError> {
    quads_with(document, contexts, options()).map(|quads| quads.len())
}

/// As [`read`], without remote contexts.
pub fn count(document: String) -> Result<usize, DecodeError> {
    read(document, Contexts::default())
}
