//! The limit on the text that expansion adds to one item.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DataLoss, DecodeError, DocumentLoader,
    DocumentRequest, JsonLdReader, LoadRefusal, ReadLimits, ReadOptions, ReaderBuffers,
    RemoteDocument, ResourceLimit,
};

const MIB: usize = 1 << 20;

fn options(limit: usize) -> ReadOptions {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.limits =
        ReadLimits::default().with_max_expanded_bytes(NonZeroUsize::new(limit).unwrap());
    options
}

/// The number of statements of `document`, or its error, when expansion can
/// add `limit` bytes to an item.
async fn count(document: &str, limit: usize) -> Result<usize, DecodeError> {
    let mut reader = JsonLdReader::new(document.as_bytes(), options(limit))?;
    let mut quads = 0;
    while reader.next_quad().await?.is_some() {
        quads += 1;
    }
    Ok(quads)
}

async fn refuses(document: &str, bytes: usize) {
    let result = count(document, bytes).await;
    assert!(
        matches!(
            result,
            Err(DecodeError::ResourceLimit(ResourceLimit::ExpandedBytes { limit })) if limit == bytes
        ),
        "{result:?}"
    );
}

/// `document` adds exactly `bytes` bytes and has `quads` statements.
async fn adds(document: &str, bytes: usize, quads: usize) {
    assert_eq!(count(document, bytes).await.unwrap(), quads, "{document}");
    refuses(document, bytes - 1).await;
}

/// `document` adds nothing that the limit counts.
async fn adds_nothing(document: &str, quads: usize) {
    assert_eq!(count(document, 1).await.unwrap(), quads, "{document}");
}

/// `number` copies of `text` with their index in the place of `#`.
fn repeat(number: usize, text: &str) -> String {
    let copies: Vec<String> = (0..number)
        .map(|index| text.replace('#', &index.to_string()))
        .collect();
    copies.join(",")
}

#[test]
fn the_default_is_64_mib() {
    assert_eq!(ReadLimits::default().max_expanded_bytes(), 64 * MIB);
}

/// Each of these documents has 0.05 MB, and took 20 to 40 MiB. The benchmark
/// checks the memory for larger ones.
#[tokio::test]
async fn long_text_that_many_names_continue() {
    let long = "v".repeat(50_000);
    for document in [
        format!(
            r#"{{"@context":{{"@vocab":"urn:{long}"}},{}}}"#,
            repeat(400, r#""a#":1"#)
        ),
        format!(
            r#"{{"@context":{{"p":"urn:{long}:"}},{}}}"#,
            repeat(400, r#""p:a#":1"#)
        ),
        format!(
            r#"{{"@context":{{"@base":"http://e/{long}/"}},"urn:p":[{}]}}"#,
            repeat(400, r##"{"@id":"a#"}"##)
        ),
        format!(
            r#"{{"@context":{{"@vocab":"urn:{long}"}},"@type":[{}]}}"#,
            repeat(400, r#""a#""#)
        ),
    ] {
        refuses(&document, 8 * MIB).await;
        assert_eq!(count(&document, 20 * MIB).await.unwrap(), 400);
    }
}

#[tokio::test]
async fn only_what_expansion_adds_counts() {
    // "urn:v:" is six bytes.
    let context = r#""@context":{"@vocab":"urn:v:","x":"urn:v:","@base":"http://e/f/"}"#;
    adds(&format!(r#"{{{context},"a":1,"b":2}}"#), 12, 2).await;
    adds(&format!(r#"{{{context},"@type":["a","b"]}}"#), 12, 2).await;
    // The prefix goes: "x:a" becomes "urn:v:a".
    adds(&format!(r#"{{{context},"x:a":1}}"#), 4, 1).await;
    adds(&format!(r#"{{{context},"@id":"c","x:a":1}}"#), 4 + 11, 1).await;
    adds(
        &format!(r#"{{{context},"urn:p":[{{"@id":"x:a"}},{{"@id":"c"}}]}}"#),
        4 + 9 + 2,
        2,
    )
    .await;
}

/// The size of a literal or an IRI of the document does not matter.
#[tokio::test]
async fn text_of_the_document_does_not_count() {
    let long = "v".repeat(900_000);
    let document = format!(
        r#"{{"@id":"urn:{long}","urn:p":["{long}",{{"@value":"{long}","@language":"en"}},
            {{"@id":"urn:o{long}"}},{{"@type":"@json","@value":["{long}"]}}]}}"#
    );
    adds_nothing(&document, 4).await;
}

/// One key of a map, a term, a language or a datatype can be used by many
/// values, which then share its text.
#[tokio::test]
async fn text_that_values_share_does_not_count() {
    let map = |container: &str, items: &str| {
        format!(
            r#"{{"@context":{{"p":{{"@id":"urn:p",{container}}}}},"p":{{"urn:key":[{items}]}}}}"#
        )
    };
    let nodes = repeat(50, r#"{"urn:q":#}"#);
    let strings = repeat(50, r#""a#""#);
    adds_nothing(&map(r#""@container":"@index""#, &strings), 50).await;
    adds_nothing(&map(r#""@container":"@id""#, &nodes), 100).await;
    adds_nothing(&map(r#""@container":"@type""#, &nodes), 150).await;
    adds_nothing(
        &map(r#""@container":"@index","@index":"urn:i""#, &nodes),
        150,
    )
    .await;
    for definition in [
        r#""@language":"en""#,
        r#""@type":"urn:type""#,
        r#""@type":"@vocab""#,
    ] {
        let document = format!(
            r#"{{"@context":{{"p":{{"@id":"urn:p",{definition}}},"a":"urn:a"}},"p":[{}]}}"#,
            repeat(50, r#""a""#)
        );
        adds_nothing(&document, 50).await;
    }
    let types = repeat(50, r#"{"@type":"T"}"#);
    adds_nothing(
        &format!(r#"{{"@context":{{"T":"urn:T"}},"urn:p":[{types}]}}"#),
        100,
    )
    .await;
}

/// The key of a map is expanded once for all its values.
#[tokio::test]
async fn a_key_that_is_expanded_counts_once() {
    let document = format!(
        r#"{{"@context":{{"@base":"http://e/","p":{{"@id":"urn:p","@container":"@id"}}}},
            "p":{{"a":[{}]}}}}"#,
        repeat(50, r#"{"urn:q":#}"#)
    );
    adds(&document, 9, 100).await;
    let document = format!(
        r#"{{"@context":{{"@base":"http://e/","p":{{"@id":"urn:p","@container":"@index",
            "@index":"urn:q"}},"urn:q":{{"@type":"@id"}}}},"p":{{"a":[{}]}}}}"#,
        repeat(50, r#"{"urn:r":#}"#)
    );
    adds(&document, 9, 150).await;
}

/// Nodes that repeat a member name share what it expands to.
#[tokio::test]
async fn a_repeated_name_counts_once() {
    let long = "v".repeat(100_000);
    let document = format!(
        r#"{{"@context":{{"@vocab":"urn:{long}"}},"urn:p":[{}]}}"#,
        repeat(1000, r#"{"a":#}"#)
    );
    adds(&document, long.len() + 4, 2000).await;
    let document = format!(
        r#"{{"@context":{{"x":"urn:{long}:"}},"urn:p":[{}]}}"#,
        repeat(1000, r#"{"x:a":#}"#)
    );
    adds(&document, long.len() + 3, 2000).await;
}

/// The same name can follow a vocabulary, and have a prefix with that IRI.
#[tokio::test]
async fn a_name_that_expands_in_two_ways() {
    let document = r#"[{"@context":{"@vocab":"urn:v:"},"xé:a":1},
        {"@context":{"xé":"urn:v:"},"xé:a":1},{"@context":{"@vocab":"urn:v:"},"xé:a":1}]"#;
    let mut reader = JsonLdReader::new(document.as_bytes(), options(MIB)).unwrap();
    let mut predicates = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        predicates.push(quad.triple().predicate().as_str().to_owned());
    }
    assert_eq!(predicates, ["urn:v:xé:a", "urn:v:a", "urn:v:xé:a"]);
}

/// Only one item is held at a time.
#[tokio::test]
async fn items_do_not_add_up() {
    let context = r#""@context":{"@vocab":"urn:v:"}"#;
    let array = format!("[{}]", repeat(100, &format!(r#"{{{context},"a#":1}}"#)));
    adds(&array, 6, 100).await;
    // Bytes of the first item that is too large for the object: it streams.
    let graph = format!(r#"{{{context},"@graph":[{}]}}"#, repeat(100, r#"{"a#":1}"#));
    let mut options = options(6);
    options.limits = options
        .limits
        .with_max_item_bytes(NonZeroUsize::new(1000).unwrap());
    let mut reader = JsonLdReader::new(graph.as_bytes(), options).unwrap();
    let mut quads = 0;
    while reader.next_quad().await.unwrap().is_some() {
        quads += 1;
    }
    assert_eq!(quads, 100);
}

/// Buffers know names of the last document, but nothing of its count.
#[tokio::test]
async fn buffers_do_not_carry_the_count() {
    let document = r#"{"@context":{"@vocab":"urn:v:"},"a":1,"@type":"b"}"#;
    let mut buffers = ReaderBuffers::new();
    for _ in 0..3 {
        let mut reader =
            JsonLdReader::with_buffers(document.as_bytes(), options(12), buffers).unwrap();
        while reader.next_quad().await.unwrap().is_some() {}
        buffers = reader.into_buffers();
    }
    let mut reader = JsonLdReader::with_buffers(document.as_bytes(), options(5), buffers).unwrap();
    let result = reader.next_quad().await;
    assert!(
        matches!(
            result,
            Err(DecodeError::ResourceLimit(ResourceLimit::ExpandedBytes {
                limit: 5
            }))
        ),
        "{result:?}"
    );
}

/// A nested node repeats the property around it while that has more values.
#[tokio::test]
async fn a_long_property_that_nests() {
    let long = "v".repeat(50_000);
    let document = format!(
        r#"{{"@context":{{"p":"urn:{long}"}},"@graph":[{}1{}]}}"#,
        r#"{"p":[1,"#.repeat(120),
        ",2]}".repeat(120)
    );
    adds_nothing(&document, 360).await;
}

/// The text of a loss is cut off, also when many wait for the end.
#[tokio::test]
async fn an_empty_graph_with_a_long_name() {
    let long = "v".repeat(50_000);
    let document = format!(r#"{{"@id":"urn:{long}","@graph":[]}}"#);
    let mut options = options(1);
    options.data_loss = DataLoss::Refuse;
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let Err(DecodeError::DataLoss(lost)) = reader.next_quad().await else {
        panic!("not a loss");
    };
    assert_eq!(lost.text(), &format!("urn:{long}")[..256]);
}

/// Every remote context is empty.
struct EmptyContexts;

impl DocumentLoader for EmptyContexts {
    type Body = &'static [u8];

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        Ok(RemoteDocument::new(
            request.url().clone(),
            br#"{"@context":{}}"#,
        ))
    }
}

/// An item is expanded again after each remote context that it waits for.
#[tokio::test]
async fn attempts_do_not_add_up() {
    let document = format!(
        r#"{{"@context":{{"x":"urn:v:"}},"x:a":1,"x:b":[{}]}}"#,
        repeat(10, r#"{"@context":"http://c/#.jsonld","x:c":1}"#)
    );
    let size = |value| NonZeroUsize::new(value).unwrap();
    let resolver = ContextResolver::new(
        EmptyContexts,
        ContextLimits::new(size(1024), size(16)),
        ContextCacheLimits::new(size(16), size(4096)),
    );
    let mut reader =
        JsonLdReader::with_resolver(document.as_bytes(), options(12 * 4), resolver).unwrap();
    let mut quads = 0;
    while reader.next_quad().await.unwrap().is_some() {
        quads += 1;
    }
    assert_eq!(quads, 21);
}
