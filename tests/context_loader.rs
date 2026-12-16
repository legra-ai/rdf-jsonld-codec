//! Asynchronous remote context loading through the public Tokio reader.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::Duration;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextLoadError, ContextResolver, DecodeError,
    DocumentLoader, DocumentRequest, InputForm, JsonLdReader, JsonLiteralForm, LoadRefusal,
    ProcessingMode, ReadOptions, RemoteDocument, RequestProfile,
};
use tokio::io::{AsyncRead, ReadBuf};
use tokio::sync::{Notify, Semaphore};
use tokio::time::timeout;

const LABEL: &[u8] = br#"{"@context":{"label":"urn:vocabulary:label"}}"#;

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn options() -> ReadOptions {
    ReadOptions {
        form: InputForm::General,
        processing_mode: ProcessingMode::JsonLd1_1,
        scope: Iri::parse_owned("urn:scope:loader".to_owned()).unwrap(),
        base: None,
        max_bytes: 64 * 1024,
        max_quads: 1024,
        json_literals: JsonLiteralForm::Engine,
        ..ReadOptions::new(Iri::parse_owned("urn:unused".to_owned()).unwrap())
    }
}

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

/// In-memory loader: request IRI to (final IRI, body). Records every call.
#[derive(Default)]
struct MemoryLoader {
    documents: BTreeMap<String, (String, Vec<u8>)>,
    calls: Arc<Mutex<Vec<String>>>,
    gate: Option<Arc<Semaphore>>,
    requested: Option<Arc<Notify>>,
}

impl MemoryLoader {
    fn serve(mut self, url: &str, document_url: &str, body: &[u8]) -> Self {
        self.documents
            .insert(url.to_owned(), (document_url.to_owned(), body.to_vec()));
        self
    }

    fn calls(&self) -> Arc<Mutex<Vec<String>>> {
        Arc::clone(&self.calls)
    }

    fn resolver(self, limits: ContextLimits, cache: ContextCacheLimits) -> ContextResolver<Self> {
        ContextResolver::new(self, limits, cache)
    }

    fn default_resolver(self) -> ContextResolver<Self> {
        self.resolver(
            ContextLimits::new(size(4096), size(64)),
            ContextCacheLimits::new(size(64), size(64 * 1024)),
        )
    }
}

impl DocumentLoader for MemoryLoader {
    type Body = Cursor<Vec<u8>>;

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        assert_eq!(request.profile(), RequestProfile::Context);
        let url = request.url().as_str();
        self.calls.lock().unwrap().push(url.to_owned());
        if let Some(requested) = &self.requested {
            requested.notify_one();
        }
        if let Some(gate) = &self.gate {
            gate.acquire().await.unwrap().forget();
        }
        let (document_url, body) = self
            .documents
            .get(url)
            .ok_or_else(|| LoadRefusal::new("not in the memory loader"))?;
        Ok(RemoteDocument::new(
            iri(document_url),
            Cursor::new(body.clone()),
        ))
    }
}

async fn read_all<L: DocumentLoader>(
    input: &[u8],
    resolver: &ContextResolver<L>,
) -> Result<Vec<rdf_structural_model::Quad>, DecodeError> {
    let mut reader = JsonLdReader::with_resolver(input, options(), resolver.clone())?;
    let mut quads = Vec::new();
    while let Some(quad) = reader.next_quad().await? {
        quads.push(quad);
    }
    Ok(quads)
}

fn documents(count: usize, context: impl Fn(usize) -> usize) -> Vec<u8> {
    let nodes: Vec<String> = (0..count)
        .map(|node| {
            format!(
                r#"{{"@context":"https://context.example/{}","@id":"urn:subject:{node}","label":"name"}}"#,
                context(node)
            )
        })
        .collect();
    format!("[{}]", nodes.join(",")).into_bytes()
}

fn numbered_loader(count: usize) -> MemoryLoader {
    (0..count).fold(MemoryLoader::default(), |loader, index| {
        let url = format!("https://context.example/{index}");
        loader.serve(&url, &url, LABEL)
    })
}

#[tokio::test]
async fn resolves_nested_contexts_against_the_final_document_url() {
    let resolver = MemoryLoader::default()
        .serve(
            "https://request.example/context",
            "https://final.example/directory/context.jsonld",
            br#"{"@context":"terms.jsonld"}"#,
        )
        .serve(
            "https://final.example/directory/terms.jsonld",
            "https://final.example/directory/terms.jsonld",
            LABEL,
        )
        .default_resolver();
    let input = br#"{"@context":"https://request.example/context","@id":"urn:s","label":"name"}"#;
    let quads = read_all(input, &resolver).await.unwrap();
    assert_eq!(quads.len(), 1);
    assert_eq!(
        quads[0].triple().predicate().as_str(),
        "urn:vocabulary:label"
    );
}

#[tokio::test]
async fn sequential_contexts_load_once_per_document_and_share_the_cache() {
    let loader = numbered_loader(32);
    let calls = loader.calls();
    let resolver = loader.default_resolver();
    let input = documents(33, |node| node % 32);
    assert_eq!(read_all(&input, &resolver).await.unwrap().len(), 33);
    let expected: Vec<_> = (0..32)
        .map(|index| format!("https://context.example/{index}"))
        .collect();
    assert_eq!(*calls.lock().unwrap(), expected);
    // A second document reuses the shared cache without calling the loader.
    assert_eq!(read_all(&input, &resolver).await.unwrap().len(), 33);
    assert_eq!(calls.lock().unwrap().len(), 32);
    assert_eq!(resolver.cache_usage().0, 32);
}

#[tokio::test]
async fn the_shared_cache_stays_within_its_count_and_byte_limits() {
    let loader = numbered_loader(8);
    let calls = loader.calls();
    let resolver = loader.resolver(
        ContextLimits::new(size(4096), size(64)),
        ContextCacheLimits::new(size(3), size(250)),
    );
    let input = documents(8, |node| node);
    assert_eq!(read_all(&input, &resolver).await.unwrap().len(), 8);
    let (entries, bytes) = resolver.cache_usage();
    assert!(
        entries <= 3 && bytes <= 250,
        "{entries} entries, {bytes} bytes"
    );
    assert!(entries > 0);
    // Evicted contexts are loaded again by the next document.
    assert_eq!(read_all(&input, &resolver).await.unwrap().len(), 8);
    assert!(calls.lock().unwrap().len() > 8);
}

#[tokio::test]
async fn refuses_a_context_body_over_the_per_context_limit() {
    let url = "https://context.example/large";
    let mut body = LABEL.to_vec();
    body.extend(std::iter::repeat_n(b' ', 64));
    let resolver = MemoryLoader::default().serve(url, url, &body).resolver(
        ContextLimits::new(size(LABEL.len() + 63), size(4)),
        ContextCacheLimits::new(size(4), size(4096)),
    );
    let input = format!(r#"{{"@context":"{url}","@id":"urn:s","label":"name"}}"#);
    let error = read_all(input.as_bytes(), &resolver).await.unwrap_err();
    assert!(
        matches!(
            &error,
            DecodeError::ContextLoad { url: failed, source: ContextLoadError::TooLarge { limit } }
                if failed == url && *limit == LABEL.len() + 63
        ),
        "{error:?}"
    );
    assert_eq!(resolver.cache_usage(), (0, 0));
}

#[tokio::test]
async fn stops_after_the_per_document_load_limit() {
    let resolver = numbered_loader(3).resolver(
        ContextLimits::new(size(4096), size(2)),
        ContextCacheLimits::new(size(8), size(4096)),
    );
    let input = documents(3, |node| node);
    let mut reader = JsonLdReader::with_resolver(&input[..], options(), resolver).unwrap();
    assert!(reader.next_quad().await.unwrap().is_some());
    assert!(reader.next_quad().await.unwrap().is_some());
    let error = reader.next_quad().await.unwrap_err();
    assert!(
        matches!(
            error,
            DecodeError::ContextLoad {
                source: ContextLoadError::LoadLimit { limit: 2 },
                ..
            }
        ),
        "{error:?}"
    );
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::Stopped)
    ));
}

#[tokio::test]
async fn reports_a_loader_refusal_as_a_typed_context_load_failure() {
    let resolver = MemoryLoader::default().default_resolver();
    let input = br#"{"@context":"https://context.example/missing","@id":"urn:s","label":"x"}"#;
    let error = read_all(input, &resolver).await.unwrap_err();
    let DecodeError::ContextLoad {
        url,
        source: ContextLoadError::Refused(refusal),
    } = error
    else {
        panic!("unexpected {error:?}");
    };
    assert_eq!(url, "https://context.example/missing");
    assert_eq!(refusal.to_string(), "not in the memory loader");
}

#[tokio::test]
async fn reports_a_malformed_context_with_its_json_ld_error_code() {
    let url = "https://context.example/list";
    let resolver = MemoryLoader::default()
        .serve(url, url, b"[]")
        .default_resolver();
    let input = format!(r#"{{"@context":"{url}","@id":"urn:s","label":"name"}}"#);
    let error = read_all(input.as_bytes(), &resolver).await.unwrap_err();
    let DecodeError::Syntax(error) = error else {
        panic!("unexpected {error:?}");
    };
    assert_eq!(error.code().as_str(), "invalid remote context");
}

/// Counts bytes handed to the engine from the main document.
struct CountingInput {
    bytes: &'static [u8],
    delivered: Arc<AtomicUsize>,
}

impl AsyncRead for CountingInput {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        output: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let count = self.bytes.len().min(output.remaining()).min(16);
        output.put_slice(&self.bytes[..count]);
        self.bytes = &self.bytes[count..];
        self.delivered.fetch_add(count, Ordering::SeqCst);
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn a_suspended_load_holds_the_source_until_the_response_arrives() {
    const INPUT: &[u8] = concat!(
        r#"[{"@context":"https://context.example/0","@id":"urn:s","label":"name"},"#,
        r#"{"@id":"urn:t","urn:p":"0123456789012345678901234567890123456789"},"#,
        r#"{"@id":"urn:u","urn:p":"0123456789012345678901234567890123456789"}]"#
    )
    .as_bytes();
    let gate = Arc::new(Semaphore::new(0));
    let requested = Arc::new(Notify::new());
    let mut loader = numbered_loader(1);
    loader.gate = Some(Arc::clone(&gate));
    loader.requested = Some(Arc::clone(&requested));
    let resolver = loader.default_resolver();
    let delivered = Arc::new(AtomicUsize::new(0));
    let input = CountingInput {
        bytes: INPUT,
        delivered: Arc::clone(&delivered),
    };
    let mut reader = JsonLdReader::with_resolver(input, options(), resolver).unwrap();

    {
        let read = reader.next_quad();
        tokio::pin!(read);
        tokio::select! {
            _ = &mut read => panic!("the quad arrived before the context response"),
            () = requested.notified() => {}
        }
        let at_request = delivered.load(Ordering::SeqCst);
        assert!(timeout(Duration::from_millis(50), &mut read).await.is_err());
        assert_eq!(delivered.load(Ordering::SeqCst), at_request);
        assert!(at_request < INPUT.len());

        gate.add_permits(1);
        let quad = read.await.unwrap().unwrap();
        assert_eq!(quad.triple().predicate().as_str(), "urn:vocabulary:label");
    }
    assert!(reader.next_quad().await.unwrap().is_some());
    assert!(reader.next_quad().await.unwrap().is_some());
    assert!(reader.next_quad().await.unwrap().is_none());
    assert_eq!(delivered.load(Ordering::SeqCst), INPUT.len());
}

#[tokio::test]
async fn cancelling_a_pending_load_invalidates_the_reader() {
    let gate = Arc::new(Semaphore::new(0));
    let mut loader = numbered_loader(1);
    loader.gate = Some(gate);
    let resolver = loader.default_resolver();
    let input = br#"{"@context":"https://context.example/0","@id":"urn:s","label":"name"}"#;
    let mut reader = JsonLdReader::with_resolver(&input[..], options(), resolver).unwrap();
    assert!(
        timeout(Duration::from_millis(50), reader.next_quad())
            .await
            .is_err()
    );
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::Interrupted)
    ));
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::Stopped)
    ));
}
