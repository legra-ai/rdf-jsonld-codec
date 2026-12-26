//! The default limits on contexts and expanded text grow with what was read.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DecodeError, DocumentLoader,
    DocumentRequest, ExpandContext, InputForm, JsonLdReader, LoadRefusal, ReadLimits, ReadOptions,
    RemoteDocument, ResourceLimit,
};

const MIB: usize = 1 << 20;
const FREE: usize = 16 * MIB;
const PER_BYTE: usize = 32;

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn options() -> ReadOptions {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.limits = ReadLimits::default()
        .with_max_depth(NonZeroUsize::MAX)
        .with_max_context_terms(NonZeroUsize::MAX);
    options
}

/// Serves one context for every address.
struct OneContext(String);

impl DocumentLoader for OneContext {
    type Body = std::io::Cursor<Vec<u8>>;

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        Ok(RemoteDocument::new(
            request.url().clone(),
            std::io::Cursor::new(self.0.clone().into_bytes()),
        ))
    }
}

fn resolver(context: String) -> ContextResolver<OneContext> {
    ContextResolver::new(
        OneContext(context),
        ContextLimits::new(size(4 * MIB), size(4)),
        ContextCacheLimits::new(size(4), size(8 * MIB)),
    )
}

/// The number of statements of `document`, or its error.
async fn count(document: &str, options: ReadOptions) -> Result<usize, DecodeError> {
    let resolver = resolver(format!(r#"{{"@context":{}}}"#, flat(80_000)));
    let mut reader = JsonLdReader::with_resolver(document.as_bytes(), options, resolver)?;
    let mut quads = 0;
    while reader.next_quad().await?.is_some() {
        quads += 1;
    }
    Ok(quads)
}

/// One context with `terms` terms of about 20 bytes each.
fn flat(terms: usize) -> String {
    let terms: Vec<String> = (0..terms)
        .map(|index| format!(r#""t{index}":"urn:{index}""#))
        .collect();
    format!("{{{}}}", terms.join(","))
}

/// Nodes in one another, each with a `@vocab` that continues the one around
/// it: together they have the square of the text of the document.
fn nested_vocabularies(levels: usize) -> String {
    let open = format!(
        r#"{{"@context":{{"@vocab":"{}"}},"urn:p":"#,
        "v".repeat(500)
    );
    format!(
        r#"{{"@context":{{"@vocab":"urn:"}},"urn:q":{}1{}}}"#,
        open.repeat(levels),
        "}".repeat(levels)
    )
}

#[test]
fn a_default_is_no_number() {
    let limits = ReadLimits::default();
    assert_eq!(limits.max_context_bytes(), None);
    assert_eq!(limits.max_expanded_bytes(), None);
    let limits = limits
        .with_max_context_bytes(size(5))
        .with_max_expanded_bytes(size(6));
    assert_eq!(limits.max_context_bytes(), Some(5));
    assert_eq!(limits.max_expanded_bytes(), Some(6));
}

/// A definition counts as 256 bytes, so this needs more than 20 MiB.
#[tokio::test]
async fn a_large_flat_context() {
    let document = format!(r#"{{"@context":{},"t7":1}}"#, flat(80_000));
    assert_eq!(count(&document, options()).await.unwrap(), 1);
    let mut fixed = options();
    fixed.limits = fixed.limits.with_max_context_bytes(size(FREE));
    let result = count(&document, fixed).await;
    assert!(
        matches!(
            result,
            Err(DecodeError::ResourceLimit(ResourceLimit::ContextBytes {
                limit: FREE
            }))
        ),
        "{result:?}"
    );
}

/// The bytes of a context count wherever it comes from.
#[tokio::test]
async fn a_large_context_from_elsewhere() {
    let loaded = r#"{"@context":"http://e/context","t7":1}"#;
    assert_eq!(count(loaded, options()).await.unwrap(), 1);
    let given = ReadOptions {
        expand_context: Some(ExpandContext::Json(flat(80_000))),
        ..options()
    };
    assert_eq!(count(r#"{"t7":1}"#, given).await.unwrap(), 1);
}

/// The limit is a multiple of the document, not of its square.
#[tokio::test]
async fn contexts_that_grow_with_the_square() {
    for levels in [500, 2000] {
        let document = nested_vocabularies(levels);
        let most = FREE + PER_BYTE * document.len();
        let result = count(&document, options()).await;
        assert!(
            matches!(
                result,
                Err(DecodeError::ResourceLimit(ResourceLimit::ContextBytes { limit }))
                    if limit == most
            ),
            "{result:?}, not {most}"
        );
    }
}

/// `names` different names that continue a long `@vocab`.
fn long_names(length: usize, names: usize) -> String {
    let names: Vec<String> = (0..names).map(|name| format!(r#""a{name}":1"#)).collect();
    format!(
        r#"{{"@context":{{"@vocab":"urn:{}"}},{}}}"#,
        "v".repeat(length),
        names.join(",")
    )
}

#[tokio::test]
async fn expanded_text() {
    // 15 MiB is free, and 25 MiB is in proportion to 5 MB.
    assert_eq!(
        count(&long_names(15 * MIB / 100, 100), options())
            .await
            .unwrap(),
        100
    );
    let padding = " ".repeat(5_000_000);
    let document = long_names(25 * MIB / 100, 100);
    let result = count(&document, options()).await;
    assert!(
        matches!(
            result,
            Err(DecodeError::ResourceLimit(ResourceLimit::ExpandedBytes { limit }))
                if limit == FREE + PER_BYTE * document.len()
        ),
        "{result:?}"
    );
    let result = count(&format!("{padding}{document}"), options()).await;
    assert_eq!(result.unwrap(), 100);
}

/// An item of a long stream gets no more than one of a document that is as
/// long as an item may be.
#[tokio::test]
async fn a_long_stream_does_not_raise_a_limit_without_end() {
    let item = 400_000;
    let mut options = options();
    options.form = InputForm::Streaming;
    options.limits = options.limits.with_max_item_bytes(size(item));
    let before = r#"{"urn:p":1},"#.repeat(100_000);
    let document = format!("[{before}{}]", long_names(300_000, 1000));
    let resolver = resolver(String::new());
    let mut reader = JsonLdReader::with_resolver(document.as_bytes(), options, resolver).unwrap();
    for _ in 0..100_000 {
        assert!(reader.next_quad().await.unwrap().is_some());
    }
    let result = reader.next_quad().await;
    assert!(
        matches!(
            result,
            Err(DecodeError::ResourceLimit(ResourceLimit::ExpandedBytes { limit }))
                if limit == FREE + PER_BYTE * item
        ),
        "{result:?}"
    );
}
