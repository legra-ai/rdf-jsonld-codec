//! The deepest documents the limits allow, on a thread with a small stack.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DecodeError, DocumentLoader,
    DocumentRequest, JsonLdReader, JsonSyntaxError, LoadRefusal, ReadLimits, ReadOptions,
    RemoteDocument,
};

const STACK: usize = 2 * 1024 * 1024;

/// Remote contexts that continue one another.
const CHAIN: usize = 8;

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn options() -> ReadOptions {
    let mut options = ReadOptions::new(iri("urn:scope"));
    options.max_bytes = 1 << 30;
    options.limits = ReadLimits::default().with_max_depth(NonZeroUsize::MAX);
    options
}

fn nest(levels: usize, open: &str, inner: &str, close: &str) -> String {
    format!("{}{inner}{}", open.repeat(levels), close.repeat(levels))
}

/// Contexts loaded by their IRI.
#[derive(Default)]
struct Contexts(BTreeMap<String, String>);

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

/// Read `document` on a thread with [`STACK`]; the number of statements.
fn read(document: String, contexts: Contexts) -> Result<usize, DecodeError> {
    let size = |value| NonZeroUsize::new(value).unwrap();
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap();
            runtime.block_on(async {
                let resolver = ContextResolver::new(
                    contexts,
                    ContextLimits::new(size(1 << 20), size(1000)),
                    ContextCacheLimits::new(size(100), size(1 << 26)),
                );
                let mut reader =
                    JsonLdReader::with_resolver(document.as_bytes(), options(), resolver)?;
                let mut statements = 0;
                while reader.next_quad().await?.is_some() {
                    statements += 1;
                }
                Ok(statements)
            })
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn the_deepest_values_fit_a_small_stack() {
    let most = ReadLimits::MAX_DEPTH;
    let node = r#"{"@id":"urn:o"}"#;
    let labelled = r#"{"@id":"urn:x","urn:p":1}"#;
    // Levels of JSON per repetition, and what surrounds them.
    for (name, levels, open, inner, close) in [
        ("nodes", 1, r#"{"urn:p":"#, node, "}"),
        (
            "reverse",
            2,
            r#"{"@id":"urn:s","@reverse":{"urn:p":"#,
            node,
            "}}",
        ),
        ("lists", 3, r#"{"urn:p":{"@list":["#, "1", "]}}"),
        ("graphs", 1, r#"{"@id":"urn:g","@graph":"#, labelled, "}"),
        (
            "included",
            1,
            r#"{"@id":"urn:s","@included":"#,
            labelled,
            "}",
        ),
        (
            "sets",
            3,
            r#"{"@id":"urn:s","urn:p":[{"@set":"#,
            node,
            "}]}",
        ),
    ] {
        let document = nest((most - 2) / levels, open, inner, close);
        let result = read(document, Contexts::default());
        assert!(result.as_ref().is_ok_and(|&n| n > 0), "{name}: {result:?}");
    }
    let arrays = format!(
        r#"{{"@id":"urn:s","urn:p":{}}}"#,
        nest(most - 1, "[", "1", "]")
    );
    assert_eq!(read(arrays, Contexts::default()).unwrap(), 1);
    let json = nest(most - 2, "[", "1", "]");
    let json = format!(r#"{{"@id":"urn:s","urn:p":{{"@type":"@json","@value":{json}}}}}"#);
    assert_eq!(read(json, Contexts::default()).unwrap(), 1);
}

#[test]
fn a_higher_depth_counts_as_the_highest() {
    let document = nest(ReadLimits::MAX_DEPTH + 1, "[", "1", "]");
    assert!(matches!(
        read(document, Contexts::default()),
        Err(DecodeError::Json(JsonSyntaxError::DepthLimit { limit })) if limit == ReadLimits::MAX_DEPTH
    ));
}

/// A chain of remote contexts nests as deep as all its documents together.
#[test]
fn nested_contexts_that_continue_in_remote_ones_fit_a_small_stack() {
    let nested = |inner: &str| {
        let levels = (ReadLimits::MAX_DEPTH - 4) / 2;
        nest(levels, r#"{"u":{"@id":"urn:u","@context":"#, inner, "}}")
    };
    let mut contexts = Contexts::default();
    for index in 0..CHAIN {
        let inner = match index {
            last if last == CHAIN - 1 => "{}".to_owned(),
            _ => format!(r#""https://c.example/{}""#, index + 1),
        };
        let body = format!(r#"{{"@context":{}}}"#, nested(&inner));
        contexts
            .0
            .insert(format!("https://c.example/{index}"), body);
    }
    let node = r#"{"@context":"https://c.example/0","@id":"urn:x","urn:p":1}"#;
    let document = nest(ReadLimits::MAX_DEPTH - 2, r#"{"urn:p":"#, node, "}");
    assert_eq!(read(document, contexts).unwrap(), ReadLimits::MAX_DEPTH - 1);
}

/// Every `null` in a type-scoped context links to the context before it.
#[test]
fn a_long_list_of_null_contexts_fits_a_small_stack() {
    let document = format!(
        r#"{{"@context":{{"T":{{"@id":"urn:T","@context":[{}null]}}}},"@id":"urn:s","@type":"T"}}"#,
        "null,".repeat(200_000)
    );
    assert_eq!(read(document, Contexts::default()).unwrap(), 1);
}
