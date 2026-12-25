//! Terms with an expanded definition as prefixes, which JSON-LD 1.1 has not.

use std::num::NonZeroUsize;

use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DocumentLoader, DocumentRequest,
    ExpandContext, JsonLdReader, LoadRefusal, ProcessingMode, ReadOptions, ReaderBuffers,
    RemoteDocument,
};
use rdf_structural_model::{Quad, Subject, Term};

mod common;

use common::writing::iri;

fn options(expanded_term_prefixes: bool) -> ReadOptions {
    ReadOptions {
        expanded_term_prefixes,
        ..ReadOptions::new(iri("urn:scope"))
    }
}

/// Serves one context: `x`, defined as `{"@id": "urn:x#"}`.
struct Remote;

impl DocumentLoader for Remote {
    type Body = &'static [u8];

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        let body: &[u8] = br#"{"@context":{"x":{"@id":"urn:x#"}}}"#;
        Ok(RemoteDocument::new(request.url().clone(), body))
    }
}

/// What a document says: its triples, its prefixes and its error, if any.
#[derive(Debug, PartialEq)]
struct Reading {
    triples: Vec<String>,
    prefixes: Vec<String>,
    error: Option<String>,
}

impl Reading {
    async fn of(text: &str, options: ReadOptions) -> Self {
        Self::take(text, options, ReaderBuffers::new()).await.0
    }

    async fn take(
        text: &str,
        options: ReadOptions,
        buffers: ReaderBuffers,
    ) -> (Self, ReaderBuffers) {
        let size = |value| NonZeroUsize::new(value).unwrap();
        let resolver = ContextResolver::new(
            Remote,
            ContextLimits::new(size(4096), size(8)),
            ContextCacheLimits::new(size(8), size(4096)),
        );
        let mut reader =
            JsonLdReader::with_resolver_and_buffers(text.as_bytes(), options, resolver, buffers)
                .unwrap();
        let mut triples = Vec::new();
        let error = loop {
            match reader.next_quad().await {
                Ok(Some(quad)) => triples.push(Self::triple(&quad)),
                Ok(None) => break None,
                Err(error) => break Some(error.to_string()),
            }
        };
        let prefixes = reader
            .prefixes()
            .map(|(label, namespace)| format!("{label}={namespace}"))
            .collect();
        let reading = Self {
            triples,
            prefixes,
            error,
        };
        (reading, reader.into_buffers())
    }

    fn triple(quad: &Quad) -> String {
        let subject = match quad.triple().subject() {
            Subject::Iri(iri) => iri.as_str(),
            _ => "_",
        };
        let object = match quad.triple().object() {
            Term::Iri(iri) => iri.as_str(),
            Term::Literal(literal) => literal.lexical(),
            _ => "_",
        };
        format!("{subject} {} {object}", quad.triple().predicate())
    }

    /// The triples of a document that has to read without error.
    #[track_caller]
    fn triples(&self) -> Vec<&str> {
        assert_eq!(self.error, None);
        self.triples.iter().map(String::as_str).collect()
    }
}

const COMPACT: &str = r#"{"@context":{"x":{"@id":"urn:x#"}},"@id":"urn:s","x:p":"1"}"#;

#[tokio::test]
async fn an_expanded_definition_makes_a_prefix_on_request() {
    let reading = Reading::of(COMPACT, options(true)).await;
    assert_eq!(reading.triples(), ["urn:s urn:x#p 1"]);
    assert_eq!(reading.prefixes, ["x=urn:x#"]);
}

#[tokio::test]
async fn by_default_an_expanded_definition_makes_no_prefix() {
    assert!(!ReadOptions::new(iri("urn:scope")).expanded_term_prefixes);
    let reading = Reading::of(COMPACT, options(false)).await;
    assert_eq!(reading.triples(), ["urn:s x:p 1"]);
    assert!(reading.prefixes.is_empty());
}

#[tokio::test]
async fn a_term_with_a_type_is_reported_as_a_prefix() {
    let text = r#"{
        "@context": {"issue": {"@id": "http://example.com/issue/", "@type": "@id"}},
        "issue": "/issue/1"
    }"#;
    for (on, expected) in [
        (false, &[][..]),
        (true, &["issue=http://example.com/issue/"][..]),
    ] {
        let mut options = options(on);
        options.base = Some(iri("http://example.com/"));
        let reading = Reading::of(text, options).await;
        assert_eq!(
            reading.triples(),
            ["_ http://example.com/issue/ http://example.com/issue/1"]
        );
        assert_eq!(reading.prefixes, expected);
    }
}

#[tokio::test]
async fn only_an_iri_that_ends_in_a_gen_delim_counts() {
    for (definition, namespace) in [
        (r#"{"@id":"urn:x:"}"#, Some("urn:x:")),
        (r#"{"@id":"urn:x/"}"#, Some("urn:x/")),
        (r#"{"@id":"urn:x?"}"#, Some("urn:x?")),
        (r#"{"@id":"urn:x#"}"#, Some("urn:x#")),
        // The compact IRI of another prefix, and the vocabulary mapping.
        (r#"{"@id":"y:x#"}"#, Some("urn:y/x#")),
        (r#"{"@id":"x#"}"#, Some("urn:v/x#")),
        (r#"{"@id":"urn:x#","@prefix":true}"#, Some("urn:x#")),
        (r#"{"@id":"urn:x#","@prefix":false}"#, None),
        (r#"{"@id":"urn:xa"}"#, None),
        (r#"{"@id":"_:x"}"#, None),
        (r#"{"@id":"@type"}"#, None),
        (r#"{"@id":null}"#, None),
        (r#"{"@reverse":"urn:x#"}"#, None),
        (r#"{"@type":"@id"}"#, None),
        ("null", None),
    ] {
        let text = format!(
            r#"{{"@context":{{"@vocab":"urn:v/","y":{{"@id":"urn:y/"}},"x":{definition}}},
                "@id":"urn:s","x:p":"1"}}"#
        );
        let reading = Reading::of(&text, options(true)).await;
        let expected = format!("urn:s {}p 1", namespace.unwrap_or("x:"));
        assert_eq!(reading.triples(), [expected], "{definition}");
        let mut prefixes: Vec<_> = namespace.iter().map(|iri| format!("x={iri}")).collect();
        prefixes.push("y=urn:y/".to_owned());
        assert_eq!(reading.prefixes, prefixes, "{definition}");
    }
}

#[tokio::test]
async fn compact_iris_expand_in_every_position() {
    let text = r#"{
        "@context": {
            "x": {"@id": "urn:x#"},
            "typed": {"@id": "x:typed", "@type": "x:datatype"},
            "link": {"@id": "x:link", "@type": "@id"},
            "word": {"@id": "x:word", "@type": "@vocab"},
            "x:own": {"@id": "urn:x#own"}
        },
        "@id": "x:s", "@type": "x:T",
        "typed": "1", "link": "x:o", "word": "x:w", "x:own": "2"
    }"#;
    let reading = Reading::of(text, options(true)).await;
    let mut triples = reading.triples();
    triples.sort_unstable();
    assert_eq!(
        triples,
        [
            "urn:x#s http://www.w3.org/1999/02/22-rdf-syntax-ns#type urn:x#T",
            "urn:x#s urn:x#link urn:x#o",
            "urn:x#s urn:x#own 2",
            "urn:x#s urn:x#typed 1",
            "urn:x#s urn:x#word urn:x#w",
        ]
    );
    // JSON-LD 1.1 refuses `x:own`, which does not expand to its own IRI.
    let reading = Reading::of(text, options(false)).await;
    assert!(reading.error.unwrap().contains("invalid IRI mapping"));

    let vocab = r#"{"@context":[{"x":{"@id":"urn:x#"}},{"@vocab":"x:v/"}],"@id":"urn:s","p":"1"}"#;
    let reading = Reading::of(vocab, options(true)).await;
    assert_eq!(reading.triples(), ["urn:s urn:x#v/p 1"]);
}

/// Every way for a node to get its context, with the prefixes that the top
/// level reports.
#[tokio::test]
async fn every_context_of_a_document_follows_the_option() {
    const X: &str = r#"{"x":{"@id":"urn:x#"}}"#;
    for (name, text, top_level) in [
        (
            "embedded",
            format!(r#"{{"@id":"urn:t","urn:q":{{"@context":{X},"@id":"urn:s","x:p":"1"}}}}"#),
            false,
        ),
        (
            "scoped to a property",
            format!(
                r#"{{"@context":{{"q":{{"@id":"urn:q","@context":{X}}}}},
                    "@id":"urn:t","q":{{"@id":"urn:s","x:p":"1"}}}}"#
            ),
            false,
        ),
        (
            "scoped to a type",
            format!(
                r#"{{"@context":{{"T":{{"@id":"urn:T","@context":{X}}}}},
                    "@id":"urn:s","@type":"T","x:p":"1"}}"#
            ),
            false,
        ),
        (
            "after null",
            format!(r#"{{"@context":[{{"y":"urn:y"}},null,{X}],"@id":"urn:s","x:p":"1"}}"#),
            true,
        ),
        (
            "remote",
            r#"{"@context":"urn:remote","@id":"urn:s","x:p":"1"}"#.to_owned(),
            true,
        ),
        (
            "imported",
            r#"{"@context":{"@import":"urn:remote"},"@id":"urn:s","x:p":"1"}"#.to_owned(),
            true,
        ),
    ] {
        for (on, predicate) in [(true, "urn:x#p"), (false, "x:p")] {
            let reading = Reading::of(&text, options(on)).await;
            let expected = format!("urn:s {predicate} 1");
            assert!(
                reading.triples().contains(&expected.as_str()),
                "{name}: {reading:?}"
            );
            let prefixes = if on && top_level {
                &["x=urn:x#"][..]
            } else {
                &[]
            };
            assert_eq!(reading.prefixes, prefixes, "{name}");
        }
    }
}

#[tokio::test]
async fn the_expand_context_follows_the_option() {
    let mut options = options(true);
    options.expand_context = Some(ExpandContext::Json(r#"{"x":{"@id":"urn:x#"}}"#.to_owned()));
    let reading = Reading::of(r#"{"@id":"urn:s","x:p":"1"}"#, options).await;
    assert_eq!(reading.triples(), ["urn:s urn:x#p 1"]);
    assert_eq!(reading.prefixes, ["x=urn:x#"]);
}

#[tokio::test]
async fn a_context_that_does_not_propagate_takes_its_prefixes_along() {
    let text = r#"{
        "@context": {"@propagate": false, "x": {"@id": "urn:x#"}},
        "@id": "urn:s", "x:p": {"@id": "urn:o", "x:p": "1"}
    }"#;
    let reading = Reading::of(text, options(true)).await;
    let mut triples = reading.triples();
    triples.sort_unstable();
    assert_eq!(triples, ["urn:o x:p 1", "urn:s urn:x#p urn:o"]);
}

/// Definitions of a protected term are the same when they map alike.
#[tokio::test]
async fn protected_terms_are_compared_with_the_option_in_effect() {
    const SIMPLE: &str = r#""urn:x#""#;
    const EXPANDED: &str = r#"{"@id":"urn:x#"}"#;
    const PREFIX: &str = r#"{"@id":"urn:x#","@prefix":true}"#;
    const NO_PREFIX: &str = r#"{"@id":"urn:x#","@prefix":false}"#;
    for (first, second, off, on) in [
        (EXPANDED, EXPANDED, true, true),
        (SIMPLE, EXPANDED, false, true),
        (EXPANDED, SIMPLE, false, true),
        (EXPANDED, PREFIX, false, true),
        (EXPANDED, NO_PREFIX, true, false),
        (SIMPLE, NO_PREFIX, false, false),
    ] {
        let text = format!(
            r#"{{"@context":[{{"@protected":true,"x":{first}}},{{"x":{second}}}],
                "@id":"urn:s","urn:p":"1"}}"#
        );
        for (option, accepted) in [(false, off), (true, on)] {
            let reading = Reading::of(&text, options(option)).await;
            match reading.error {
                None => assert!(accepted, "{first} then {second}, {option}"),
                Some(error) => {
                    assert!(!accepted, "{first} then {second}, {option}: {error}");
                    assert!(error.contains("protected term redefinition"), "{error}");
                }
            }
        }
    }
}

/// JSON-LD 1.0 expands a compact IRI with any term, so there the option
/// changes the report alone.
#[tokio::test]
async fn json_ld_1_0_expands_alike_and_reports_on_request() {
    for (on, prefixes) in [(false, &[][..]), (true, &["x=urn:x#"][..])] {
        let mut options = options(on);
        options.processing_mode = ProcessingMode::JsonLd1_0;
        let reading = Reading::of(COMPACT, options).await;
        assert_eq!(reading.triples(), ["urn:s urn:x#p 1"]);
        assert_eq!(reading.prefixes, prefixes);
    }
}

/// Buffers remember the last context, which the option gives another meaning.
#[tokio::test]
async fn reused_buffers_follow_the_option_of_each_document() {
    for on in [true, false] {
        let (_, buffers) = Reading::take(COMPACT, options(!on), ReaderBuffers::new()).await;
        let (reused, _) = Reading::take(COMPACT, options(on), buffers).await;
        assert_eq!(reused, Reading::of(COMPACT, options(on)).await, "{on}");
    }
}

/// W3C ToRDF inputs with such terms, read in the default JSON-LD 1.1 mode.
#[tokio::test]
async fn w3c_inputs_report_their_expanded_terms() {
    for (text, simple, expanded) in [
        (
            include_str!("w3c/toRdf/e014-in.jsonld"),
            &["ex=http://example.org/test#"][..],
            &[
                "ex=http://example.org/test#",
                "xsd=http://www.w3.org/2001/XMLSchema#",
            ][..],
        ),
        (
            include_str!("w3c/toRdf/e050-in.jsonld"),
            &[],
            &["issue=http://example.com/issue/"],
        ),
        (include_str!("w3c/toRdf/e109-in.jsonld"), &[], &["u=urn:u:"]),
    ] {
        for (on, prefixes) in [(false, simple), (true, expanded)] {
            let mut options = options(on);
            options.base = Some(iri("https://example.org/"));
            let reading = Reading::of(text, options).await;
            assert!(!reading.triples().is_empty());
            assert_eq!(reading.prefixes, prefixes);
        }
    }
}

/// A term may itself end in a gen-delim; its IRI decides, as for any other.
#[tokio::test]
async fn a_term_that_ends_in_a_gen_delim_is_a_prefix() {
    let text = r##"{"@context":{"x#":"urn:x#"},"@id":"urn:s","x#:p":"1"}"##;
    for on in [false, true] {
        let reading = Reading::of(text, options(on)).await;
        assert_eq!(reading.triples(), ["urn:s urn:x#p 1"], "{on}");
        assert_eq!(reading.prefixes, ["x#=urn:x#"], "{on}");
    }
}

/// Context Processing sets `@vocab` before it defines the terms of the same
/// context, wherever the member stands, so only an earlier context gives it a
/// prefix.
#[tokio::test]
async fn the_vocabulary_uses_the_prefixes_of_earlier_contexts_only() {
    for (context, predicate) in [
        (r#"{"x":"urn:x#","@vocab":"x:v/"}"#, "x:v/p"),
        (r#"{"@vocab":"x:v/","x":"urn:x#"}"#, "x:v/p"),
        (r#"[{"x":"urn:x#"},{"@vocab":"x:v/"}]"#, "urn:x#v/p"),
        (
            r#"[{"x":"urn:old#"},{"x":"urn:x#","@vocab":"x:v/"}]"#,
            "urn:old#v/p",
        ),
    ] {
        let text = format!(r#"{{"@context":{context},"@id":"urn:s","p":"1"}}"#);
        for on in [false, true] {
            let reading = Reading::of(&text, options(on)).await;
            let expected = format!("urn:s {predicate} 1");
            assert_eq!(reading.triples(), [expected], "{context}, {on}");
            assert_eq!(reading.prefixes, ["x=urn:x#"], "{context}, {on}");
        }
    }
}
