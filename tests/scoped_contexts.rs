//! Contexts of terms that are used again and again.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DecodeError, JsonLdReader, RdfDirection, ReadLimits, ReadOptions, ResourceLimit,
};

const SCOPES: &str = r#""@vocab":"urn:v:",
    "p":{"@id":"urn:p","@context":{"a":"urn:pa","rel":{"@id":"urn:rel","@type":"@id"}}},
    "off":{"@id":"urn:off","@context":[null,{"a":"urn:null"}]},
    "stays":{"@id":"urn:stays","@context":{"@propagate":false,"a":"urn:stays-a"}},
    "in":{"@id":"@nest","@context":{"a":"urn:in"}},
    "map":{"@id":"urn:map","@container":"@type"},
    "T":{"@id":"urn:T","@context":{"a":"urn:Ta","p":{"@id":"urn:Tp"}}},
    "U":{"@id":"urn:U","@context":{"@propagate":true,"@language":"nl","a":"urn:Ua"}}"#;

fn options(limits: ReadLimits) -> ReadOptions {
    ReadOptions {
        base: Some(Iri::parse_owned("http://base.example/dir/".to_owned()).unwrap()),
        rdf_direction: Some(RdfDirection::I18nDatatype),
        limits,
        ..ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    }
}

/// The statements of `document`, and its error if there is one.
async fn read(document: &str, limits: ReadLimits) -> (Vec<String>, Option<DecodeError>) {
    let mut reader = JsonLdReader::new(document.as_bytes(), options(limits)).unwrap();
    let mut quads = Vec::new();
    loop {
        match reader.next_quad().await {
            Ok(Some(quad)) => quads.push(format!("{quad:?}")),
            Ok(None) => return (quads, None),
            Err(error) => return (quads, Some(error)),
        }
    }
}

/// Nodes that use the terms in every way, under contexts that differ in one
/// part each.
fn nodes() -> Vec<String> {
    let contexts = [
        r#"{}"#,
        r#"{"@vocab":"urn:other:"}"#,
        r#"{"@language":"en"}"#,
        r#"{"@language":"de"}"#,
        r#"{"@direction":"rtl"}"#,
        r#"{"@direction":"ltr"}"#,
        r#"{"@base":"http://other.example/"}"#,
        r#"{"a":"urn:mine"}"#,
        r#"{"@propagate":false,"a":"urn:here"}"#,
        r#"{"p":{"@id":"urn:p","@context":{"a":"urn:changed"}}}"#,
    ];
    let uses = [
        r#""p":{"@id":"x","a":"1","b":"2","rel":"y"}"#,
        r#""p":[{"@id":"x","a":"1"},{"@id":"y","p":{"@id":"z","a":"2"}}],"a":"3""#,
        r#""p":"text","a":"1""#,
        r#""off":{"@id":"x","a":"1","b":"2"}"#,
        r#""stays":{"@id":"x","a":"1","p":{"@id":"y","a":"2","b":"3"}}"#,
        r#""in":{"a":"1","b":"2"},"a":"3""#,
        r#""map":{"T":{"@id":"x","a":"1"},"U":{"@id":"y","a":"2"}}"#,
        r#""@type":"T","a":"1","p":{"@id":"y","a":"2"}"#,
        r#""@type":["U","T"],"a":"1","p":{"@id":"y","a":"2"}"#,
    ];
    let mut nodes = Vec::new();
    for context in contexts {
        for (index, usage) in uses.iter().enumerate() {
            nodes.push(format!(
                r#"{{"@context":{context},"@id":"n{index}",{usage}}}"#
            ));
        }
    }
    nodes
}

/// A node says the same after others as it does alone.
#[tokio::test]
async fn use_after_use_gives_the_same_statements() {
    let nodes = nodes();
    let mut alone = Vec::new();
    for node in &nodes {
        let document = format!(r#"{{"@context":{{{SCOPES}}},"@graph":[{node}]}}"#);
        let (quads, error) = read(&document, ReadLimits::default()).await;
        assert!(error.is_none() && !quads.is_empty(), "{node}: {error:?}");
        alone.push(quads);
    }
    // Neighbours, then nodes far apart, three times each.
    for step in [1, 7, 31] {
        let order: Vec<usize> = (0..3 * nodes.len())
            .map(|index| index * step % nodes.len())
            .flat_map(|index| [index, index])
            .collect();
        let members: Vec<&str> = order.iter().map(|&index| nodes[index].as_str()).collect();
        let expected: Vec<&String> = order.iter().flat_map(|&index| &alone[index]).collect();
        let members = members.join(",");
        // Whole, and one item at a time.
        for form in [
            format!(r#"{{"@context":{{{SCOPES}}},"@graph":[{members}]}}"#),
            format!(r#"{{"@graph":[{members}],"@context":{{{SCOPES}}}}}"#),
        ] {
            let (quads, error) = read(&form, ReadLimits::default()).await;
            assert!(error.is_none(), "{error:?}");
            assert!(quads.iter().eq(expected.iter().copied()), "step {step}");
        }
    }
}

/// `terms` terms with IRIs that start with `urn:` and `name`.
fn terms(name: &str, terms: usize) -> String {
    let terms: Vec<String> = (0..terms)
        .map(|index| format!(r#""t{index}":"urn:{name}{index}""#))
        .collect();
    terms.join(",")
}

/// What is remembered never makes a document exceed the limit.
#[tokio::test]
async fn a_document_needs_no_more_memory_for_contexts() {
    let scopes: Vec<String> = (0..20)
        .map(|index| {
            let terms = terms(&format!("s{index}-"), 100);
            format!(r#""p{index}":{{"@id":"urn:p{index}","@context":{{{terms}}}}}"#)
        })
        .collect();
    let uses: Vec<String> = (0..200)
        .map(|index| format!(r#"{{"@id":"urn:{index}","p{}":{{"t1":1}}}}"#, index % 20))
        .collect();
    let document = format!(
        r#"{{"@context":{{{}}},"@graph":[{}]}}"#,
        scopes.join(","),
        uses.join(",")
    );
    // One context of 100 terms, and little more.
    let limits =
        |bytes| ReadLimits::default().with_max_context_bytes(NonZeroUsize::new(bytes).unwrap());
    let (quads, error) = read(&document, limits(60_000)).await;
    assert!(error.is_none(), "{error:?}");
    let (roomy, _) = read(&document, limits(16 << 20)).await;
    assert_eq!(quads, roomy);
    assert_eq!(quads.len(), 400);
    let (_, error) = read(&document, limits(20_000)).await;
    assert!(matches!(
        error,
        Some(DecodeError::ResourceLimit(
            ResourceLimit::ContextBytes { .. }
        ))
    ));
}

/// Many uses of a large context, of which only the first takes long. Without
/// reuse this processes 40 million definitions.
#[tokio::test]
async fn repeated_use_of_a_large_context() {
    let terms = terms("", 4000);
    let nodes = [r#"{"p":{"t1":1}}"#, r#"{"@type":"T"}"#, r#"{"p":1}"#]
        .repeat(5000)
        .join(",");
    let document = format!(
        r#"{{"@context":{{"p":{{"@id":"urn:p","@context":{{{terms}}}}},
            "T":{{"@id":"urn:T","@context":{{{terms}}}}}}},"@graph":[{nodes}]}}"#
    );
    let (quads, error) = read(&document, ReadLimits::default()).await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(quads.len(), 20_000);
}
