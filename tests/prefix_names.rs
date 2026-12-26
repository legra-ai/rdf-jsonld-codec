//! Where a name splits into a prefix and a suffix, whatever its characters.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdErrorCode, JsonLdReader, ReadOptions};

const V: &str = "http://example.org/v#";

fn code(error: DecodeError) -> JsonLdErrorCode {
    match error {
        DecodeError::Syntax(error) => error.code(),
        other => panic!("{other}"),
    }
}

/// The predicates of one node with `member` in the context `context`.
async fn predicates(context: &str, member: &str) -> Result<Vec<String>, JsonLdErrorCode> {
    let text = format!(r#"{{"@context":{{{context}}},"@id":"urn:s","{member}":1}}"#);
    let options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    let mut reader = JsonLdReader::new(text.as_bytes(), options).unwrap();
    let mut found = Vec::new();
    while let Some(quad) = reader.next_quad().await.map_err(code)? {
        found.push(quad.triple().predicate().as_str().to_owned());
    }
    Ok(found)
}

#[tokio::test]
async fn a_prefix_starts_with_any_character() {
    for prefix in ["a", "é", "éé", "ж", "本", "😀", "xé", "é1"] {
        let context = format!(r#""{prefix}":"urn:p:""#);
        for suffix in ["a", "é", "", "a:b"] {
            let found = predicates(&context, &format!("{prefix}:{suffix}")).await;
            assert_eq!(found, Ok(vec![format!("urn:p:{suffix}")]), "{prefix}");
        }
        // Also in a definition, before and after the prefix itself.
        for context in [
            format!(r#"{context},"t":"{prefix}:t""#),
            format!(r#""t":{{"@id":"{prefix}:t"}},{context}"#),
        ] {
            let found = predicates(&context, "t").await;
            assert_eq!(found, Ok(vec!["urn:p:t".to_owned()]), "{context}");
        }
        // And in a term that is itself a compact IRI.
        let context = format!(r#"{context},"{prefix}:t":{{"@type":"@id"}}"#);
        let found = predicates(&context, &format!("{prefix}:t")).await;
        assert_eq!(found, Ok(vec!["urn:p:t".to_owned()]), "{context}");
    }
}

/// `//` after the colon means an IRI, not a prefix.
#[tokio::test]
async fn an_authority_follows_no_prefix() {
    let context = r#""é":"urn:p:","http":"urn:p:""#;
    assert_eq!(predicates(context, "é://a").await, Ok(vec![]));
    let found = predicates(context, "http://a").await;
    assert_eq!(found, Ok(vec!["http://a".to_owned()]));
}

/// A colon that comes first is part of the name.
#[tokio::test]
async fn a_colon_at_the_start_splits_nothing() {
    let vocab = format!(r#""@vocab":"{V}""#);
    for name in [":a", ":", ":é"] {
        let found = predicates(&vocab, name).await;
        assert_eq!(found, Ok(vec![format!("{V}{name}")]));
    }
    // The second colon does split, but such a term is no prefix.
    let context = format!(r#"{vocab},":a":"urn:p:""#);
    let found = predicates(&context, ":a:b").await;
    assert_eq!(found, Ok(vec![format!("{V}:a:b")]));
    // A blank node is no predicate here, even with a term `_`.
    let context = format!(r#"{vocab},"_":"urn:p:""#);
    assert_eq!(predicates(&context, "_:a").await, Ok(vec![]));
}

/// A term with a colon inside must mean what it says as a compact IRI.
#[tokio::test]
async fn a_term_that_looks_compact_keeps_its_meaning() {
    for (prefix, suffix) in [("a", "b"), ("é", "b"), ("a", "é"), ("é", "é"), ("本", "😀")] {
        let context = format!(r#""{prefix}":"urn:p:","{prefix}:{suffix}":"urn:other""#);
        let found = predicates(&context, &format!("{prefix}:{suffix}")).await;
        let expected = Err(JsonLdErrorCode::InvalidIriMapping);
        assert_eq!(found, expected, "{context}");
    }
    // At the ends a colon says nothing.
    for term in [":é", "é:", ":a", "a:", ":"] {
        let found = predicates(&format!(r#""{term}":"urn:other""#), term).await;
        assert_eq!(found, Ok(vec!["urn:other".to_owned()]), "{term}");
    }
}
