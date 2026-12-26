//! The limit on the memory of the active contexts in use.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdReader, ReadLimits, ReadOptions, ResourceLimit};

const MIB: usize = 1 << 20;

/// The number of statements of `document`, or its error, when contexts can
/// take `limit` bytes.
async fn count(document: &str, limit: usize) -> Result<usize, DecodeError> {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.limits = ReadLimits::default()
        .with_max_depth(NonZeroUsize::MAX)
        .with_max_context_bytes(NonZeroUsize::new(limit).unwrap());
    let mut reader = JsonLdReader::new(document.as_bytes(), options)?;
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
            Err(DecodeError::ResourceLimit(ResourceLimit::ContextBytes { limit })) if limit == bytes
        ),
        "{result:?}"
    );
}

/// `levels` nodes in one another, each with `context`.
fn nested(levels: usize, context: &str) -> String {
    let open = format!(r#"{{"@context":{context},"urn:p":"#).repeat(levels);
    format!("{open}1{}", "}".repeat(levels))
}

/// Terms with names and IRIs that start with `name`.
fn terms(name: &str, number: usize) -> String {
    let terms: Vec<String> = (0..number)
        .map(|index| format!(r#""{name}{index}":"urn:{name}{index}""#))
        .collect();
    format!("{{{}}}", terms.join(","))
}

#[test]
fn the_default_is_16_mib() {
    assert_eq!(ReadLimits::default().max_context_bytes(), 16 * MIB);
}

/// Each `@vocab` continues the one around it, so all of them together have
/// the square of the text of the document.
#[tokio::test]
async fn relative_vocabularies_that_add_up() {
    let step = "v".repeat(500);
    let context = format!(r#"{{"@vocab":"{step}"}}"#);
    let document = format!(
        r#"{{"@context":{{"@vocab":"urn:"}},"urn:q":{}}}"#,
        nested(400, &context)
    );
    refuses(&document, 16 * MIB).await;
    assert_eq!(count(&document, 128 * MIB).await.unwrap(), 401);
}

#[tokio::test]
async fn relative_base_iris_that_add_up() {
    let context = format!(r#"{{"@base":"{}/"}}"#, "b".repeat(500));
    let document = format!(
        r#"{{"@context":{{"@base":"http://example.com/"}},"urn:q":{}}}"#,
        nested(400, &context)
    );
    refuses(&document, 16 * MIB).await;
    assert_eq!(count(&document, 128 * MIB).await.unwrap(), 401);
}

#[tokio::test]
async fn terms_that_make_one_another_longer() {
    let step = "s".repeat(500);
    let terms: Vec<String> = (1..400)
        .map(|index| format!(r#""t{index}":"t{}:{step}:""#, index - 1))
        .collect();
    let document = format!(
        r#"{{"@context":{{"t0":"urn:t:",{}}},"t9:p":1}}"#,
        terms.join(",")
    );
    refuses(&document, 16 * MIB).await;
    assert_eq!(count(&document, 128 * MIB).await.unwrap(), 1);
}

/// Contexts beside one another are not in use at the same time.
#[tokio::test]
async fn contexts_of_siblings_do_not_add_up() {
    let nodes: Vec<String> = (0..200)
        .map(|index| nested(2, &terms(&format!("n{index}_"), 100)))
        .collect();
    let document = format!(r#"{{"urn:q":[{}]}}"#, nodes.join(","));
    assert_eq!(count(&document, MIB / 8).await.unwrap(), 600);
    refuses(&document, MIB / 64).await;
}

/// A context that says again what the one around it says takes no memory.
#[tokio::test]
async fn the_same_context_at_every_level() {
    let context = terms("t", 100);
    let same = nested(1000, &context);
    assert_eq!(count(&same, MIB / 16).await.unwrap(), 1000);
}

/// A document can name a large context at every level with few bytes.
#[tokio::test]
async fn a_large_context_that_a_term_brings_back() {
    let large = |value: &str| {
        let terms = terms("t", 500);
        format!(
            r#"{{"@id":"urn:p","@context":{{"x":"urn:{value}",{}}}}}"#,
            &terms[1..terms.len() - 1]
        )
    };
    let document = |open: &str| {
        let levels = 100;
        format!(
            r#"{{"@context":{{"p":{},"q":{}}},"p":{}1{}}}"#,
            large("p"),
            large("q"),
            open.repeat(levels),
            "}".repeat(open.matches('{').count() * levels)
        )
    };
    let same = count(&document(r#"{"p":"#), MIB / 2).await;
    assert_eq!(same.unwrap(), 101);
    let other = document(r#"{"p":{"q":"#);
    refuses(&other, MIB / 2).await;
    assert_eq!(count(&other, 16 * MIB).await.unwrap(), 201);
}

/// What a context replaces stays in use around it.
#[tokio::test]
async fn a_null_context_does_not_forget_what_is_around_it() {
    let contexts = (0..200).map(|index| terms(&format!("n{index}_"), 10));
    let open: String = contexts
        .map(|context| format!(r#"{{"@context":[null,{context}],"urn:p":"#))
        .collect();
    let document = format!("{open}1{}", "}".repeat(200));
    refuses(&document, MIB / 4).await;
    assert_eq!(count(&document, MIB).await.unwrap(), 200);
}
