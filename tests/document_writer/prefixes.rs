//! Prefixes that JSON-LD would read differently.

use rdf_jsonld_codec::{DocumentError, DocumentPrefixes};

use super::support::Document;

const PAGE: &str = r#"[{"@id":"http://a.example/x","http://p.example/p":{"@id":"geo:52.1,4.9"}},
    {"@id":"http://geo.example/x","http://p.example/p":{"@id":"http://b.example/x"}}]"#;

async fn page() -> Document {
    let mut document = Document::read(PAGE).await;
    document.declare("", "http://a.example/");
    document.declare("geo", "http://geo.example/");
    document.declare("p", "http://p.example/");
    document.declare("http", "http://b.example/");
    document
}

#[tokio::test]
async fn the_empty_prefix_and_a_scheme_get_another_name() {
    let document = page().await;
    let written = document.write().await;
    assert_eq!(
        written,
        r#"{
  "@context": {
    "geo1": "http://geo.example/",
    "http": "http://b.example/",
    "ns": "http://a.example/",
    "p": "http://p.example/"
  },
  "@graph": [
    {
      "@id": "ns:x",
      "p:p": { "@id": "geo:52.1,4.9" }
    },
    {
      "@id": "geo1:x",
      "p:p": { "@id": "http:x" }
    }
  ]
}
"#
    );
    let again = Document::read(&written).await;
    assert_eq!(again.fingerprint(), document.fingerprint());
    assert_eq!(again.write().await, written);
}

#[tokio::test]
async fn names_that_are_taken_are_not_given() {
    let mut document = page().await;
    document.declare("ns", "http://b.example/ns#");
    document.declare("ns1", "http://b.example/ns1#");
    document.declare("geo1", "http://b.example/geo1#");
    document.triples.extend(
        Document::read(r#"{"@id":"http://b.example/ns#a","http://b.example/ns1#p":{"@id":"http://b.example/geo1#a"}}"#)
            .await
            .triples,
    );
    let written = document.write().await;
    assert!(
        written.contains(r#""ns2": "http://a.example/""#),
        "{written}"
    );
    assert!(
        written.contains(r#""geo2": "http://geo.example/""#),
        "{written}"
    );
    let again = Document::read(&written).await;
    assert_eq!(again.fingerprint(), document.fingerprint());
}

/// Without the statements the prefixes cannot know, but nothing is written
/// that says something else.
#[tokio::test]
async fn an_iri_that_was_not_shown_is_refused() {
    let document = page().await;
    let prefixes = DocumentPrefixes::new(&document.used_prefixes());
    let error = Document::write_with(&document.trees().await, &prefixes).unwrap_err();
    assert_eq!(
        error,
        DocumentError::SchemeIsPrefix {
            iri: "geo:52.1,4.9".to_owned(),
            prefix: "geo".to_owned(),
        }
    );
}

/// The first character of a prefix can take more than one byte.
#[tokio::test]
async fn a_prefix_in_another_script_reads_back() {
    let mut document = Document::read(PAGE).await;
    document.declare("é", "http://p.example/");
    document.declare("本", "http://b.example/");
    let written = document.write().await;
    assert!(written.contains(r#""é:p": { "@id": "本:x" }"#), "{written}");
    let again = Document::read(&written).await;
    assert_eq!(again.fingerprint(), document.fingerprint());
    assert_eq!(again.write().await, written);
}
