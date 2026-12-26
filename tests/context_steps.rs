//! The limit on the work that the contexts of a document are.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DecodeError, DocumentLoader,
    DocumentRequest, InputForm, JsonLdReader, LoadRefusal, ReadLimits, ReadOptions, RemoteDocument,
    ResourceLimit,
};

const FREE: usize = 1 << 20;
const PER_BYTE: usize = 2;

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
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

/// The number of statements of `document`, or the limit on steps that it
/// exceeds, when `context` is at every address.
async fn read(
    document: &str,
    context: &str,
    form: InputForm,
    steps: Option<usize>,
) -> Result<usize, usize> {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.form = form;
    if let Some(steps) = steps {
        options.limits = ReadLimits::default().with_max_context_steps(size(steps));
    }
    let resolver = ContextResolver::new(
        OneContext(format!(r#"{{"@context":{context}}}"#)),
        ContextLimits::new(size(4 << 20), size(4)),
        ContextCacheLimits::new(size(4), size(8 << 20)),
    );
    let mut reader = JsonLdReader::with_resolver(document.as_bytes(), options, resolver).unwrap();
    let mut quads = 0;
    loop {
        match reader.next_quad().await {
            Ok(Some(_)) => quads += 1,
            Ok(None) => return Ok(quads),
            Err(DecodeError::ResourceLimit(ResourceLimit::ContextSteps { limit })) => {
                return Err(limit);
            }
            Err(error) => panic!("{error}"),
        }
    }
}

async fn read_whole(document: &str, steps: Option<usize>) -> Result<usize, usize> {
    read(document, "{}", InputForm::General, steps).await
}

/// `count` terms with short IRIs.
fn terms(count: usize) -> String {
    let terms: Vec<String> = (0..count)
        .map(|index| format!(r#""t{index}":"urn:{index}""#))
        .collect();
    format!("{{{}}}", terms.join(","))
}

fn repeat(count: usize, node: impl Fn(usize) -> String) -> String {
    (0..count).map(node).collect::<Vec<_>>().join(",")
}

/// Each step counts, and a context that applies again takes none.
#[tokio::test]
async fn a_limit_that_the_caller_sets_is_exact() {
    // The context, its ten terms, and the one inside the term that has one.
    let document = r#"{"@context":{"a":"urn:a","p":{"@id":"urn:p","@context":{"b":"urn:b"}}},
        "p":[{"b":1},{"b":2},{"b":3}]}"#;
    // Three for the context and its terms; two for the inner one when it is
    // defined, at the first use and at the second.
    assert_eq!(read_whole(document, Some(9)).await, Ok(6));
    assert_eq!(read_whole(document, Some(8)).await, Err(8));
}

/// Another context around each use makes all of them count.
#[tokio::test]
async fn a_small_document_cannot_take_long() {
    let uses = repeat(2000, |index| {
        format!(r#"{{"@context":{{"x":"urn:{index}"}},"p":{{"t1":1}}}}"#)
    });
    let context = format!(r#"{{"p":{{"@context":{},"@id":"urn:p"}}}}"#, terms(4000));
    let document = format!(r#"{{"@context":{context},"@graph":[{uses}]}}"#);
    let limit = FREE + PER_BYTE * document.len();
    let most = read_whole(&document, None).await.unwrap_err();
    assert!(most <= limit && most > limit - 100, "{most} of {limit}");
    // One item at a time, too.
    let result = read(&document, "{}", InputForm::Streaming, None).await;
    assert!(result.unwrap_err() <= limit);
}

/// All that takes time counts: a list of contexts, long texts, and copies.
#[tokio::test]
async fn work_other_than_definitions() {
    let nodes = |context: &str| {
        let nodes = repeat(100, |index| {
            format!(r#"{{"@context":[{{"x":"urn:{index}"}},{context}],"@id":"urn:s","x":1}}"#)
        });
        format!("[{nodes}]")
    };
    let long = "v".repeat(256 * 100);
    let import = r#"{"@import":"https://c.example/"}"#;
    for (context, inner) in [
        (format!("{}{{}}", "null,".repeat(100)), "{}".to_owned()),
        (r#""https://c.example/""#.to_owned(), terms(100)),
        (
            r#""https://c.example/""#.to_owned(),
            format!(r#"{{"@vocab":"urn:{long}"}}"#),
        ),
        (
            r#""https://c.example/""#.to_owned(),
            format!(r#"{{"@language":"{long}"}}"#),
        ),
        (
            r#""https://c.example/""#.to_owned(),
            format!(r#"{{"a":"urn:{long}"}}"#),
        ),
        (
            r#""https://c.example/""#.to_owned(),
            format!(r#"{{"p":"urn:{long}:","b":"p:b"}}"#),
        ),
    ] {
        let document = nodes(&context);
        let result = read(&document, &inner, InputForm::General, Some(100 * 100)).await;
        assert_eq!(result, Err(100 * 100), "{context}");
        let result = read(&document, &inner, InputForm::General, Some(100 * 250)).await;
        assert_eq!(result, Ok(if context.contains("null") { 0 } else { 100 }));
    }
    // Merging counts besides defining.
    let result = read(
        &nodes(import),
        &terms(100),
        InputForm::General,
        Some(20_000),
    )
    .await;
    assert_eq!(result, Err(20_000));
}

/// A context from elsewhere is processed once, for all nodes that name it where
/// the same context applies.
#[tokio::test]
async fn an_address_in_many_nodes() {
    let context = terms(3000).replacen('{', r#"{"@vocab":"urn:v:","#, 1);
    for node in [
        r#"{"@context":"https://c.example/NAME","@id":"urn:NUMBER","t1":1}"#,
        r#"{"@context":["https://c.example/NAME",{"x":"urn:NUMBER"}],"x":1}"#,
        r#"{"@context":"https://c.example/NAME","t1":{
            "@context":"https://c.example/NAME","@id":"urn:NUMBER"}}"#,
    ] {
        let nodes = repeat(5000, |index| {
            node.replace("NAME", ["a", "b"][index % 2])
                .replace("NUMBER", &index.to_string())
        });
        let document = format!("[{nodes}]");
        // Two addresses, at two depths, and a few steps for each node.
        let steps = Some(4 * 3010 + 4 * 5000);
        let result = read(&document, &context, InputForm::General, steps).await;
        assert_eq!(result, Ok(5000), "{node}");
    }
}

/// There is no other limit on the number of terms, by default.
#[tokio::test]
async fn a_context_of_many_terms() {
    let context = terms(131_072);
    let document = format!(r#"{{"@context":{context},"@id":"urn:s","t1":1}}"#);
    assert_eq!(read_whole(&document, None).await, Ok(1));
    assert_eq!(ReadLimits::default().max_context_terms(), None);
    assert_eq!(ReadLimits::default().max_context_steps(), None);
}
