//! An IRI that is longer than what the document has in its place has a limit of
//! its own.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdReader, ReadLimits, ReadOptions, ResourceLimit};

const MOST: usize = 64 << 10;

fn options(limits: ReadLimits) -> ReadOptions {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.limits = limits;
    options
}

async fn read(document: &str, options: ReadOptions) -> Result<usize, DecodeError> {
    let mut reader = JsonLdReader::new(document.as_bytes(), options)?;
    let mut quads = 0;
    while reader.next_quad().await?.is_some() {
        quads += 1;
    }
    Ok(quads)
}

fn limits() -> ReadLimits {
    ReadLimits::default().with_max_resolved_iri_bytes(NonZeroUsize::new(MOST).unwrap())
}

/// The number of statements of `document`, or its error, with the limit.
async fn limited(document: &str) -> Result<usize, DecodeError> {
    read(document, options(limits())).await
}

/// The same without it.
async fn unlimited(document: &str) -> usize {
    read(document, options(ReadLimits::default()))
        .await
        .unwrap()
}

fn refusal(result: Result<usize, DecodeError>) -> ResourceLimit {
    match result {
        Err(DecodeError::ResourceLimit(limit)) => limit,
        other => panic!("{other:?}"),
    }
}

fn x(count: usize) -> String {
    "x".repeat(count)
}

/// An absolute IRI of 100 KiB.
fn long() -> String {
    format!("http://e.org/{}/", x(100 << 10))
}

#[tokio::test]
async fn an_expanded_iri_may_have_exactly_the_limit() {
    // Each document has `$` in the place of the text that makes the IRI long,
    // beside the bytes given here.
    for (document, others) in [
        // A prefix: of a node, a property, a type and a datatype.
        (r#"{"@context":{"p":"urn:p:"},"@id":"p:$","urn:q":1}"#, 6),
        (r#"{"@context":{"p":"urn:p:"},"p:$":1}"#, 6),
        (r#"{"@context":{"p":"urn:p:"},"@type":"p:$"}"#, 6),
        (
            r#"{"@context":{"p":"urn:p:"},"urn:q":{"@type":"p:$","@value":"1"}}"#,
            6,
        ),
        // `@vocab`.
        (r#"{"@context":{"@vocab":"urn:v/"},"$":1}"#, 6),
        (r#"{"@context":{"@vocab":"urn:v/"},"@type":"$"}"#, 6),
        // A base, for a node, `@vocab` and another base.
        (
            r#"{"@context":{"@base":"http://e.org/"},"@id":"$","urn:q":1}"#,
            13,
        ),
        (
            r#"{"@context":[{"@base":"http://e.org/"},{"@vocab":"$"}],"@id":"urn:a","urn:q":1}"#,
            13,
        ),
        (
            r#"{"@context":[{"@base":"http://e.org/"},{"@base":"$"}],"@id":"urn:a","urn:q":1}"#,
            13,
        ),
        // Terms that are defined with a prefix, from their own name, and with
        // `@vocab`.
        (
            r#"{"@context":{"p":"urn:p:","t":{"@id":"p:$"}},"urn:q":1}"#,
            6,
        ),
        (
            r#"{"@context":{"p":"urn:p:","p:$":{"@type":"@id"}},"urn:q":1}"#,
            6,
        ),
        (
            r#"{"@context":{"@vocab":"urn:v/","$":{"@type":"@id"}},"urn:q":1}"#,
            6,
        ),
        // Uses of a term whose IRI or datatype is written in full.
        (r#"{"@context":{"t":"urn:t:$"},"t":1}"#, 6),
        (
            r#"{"@context":{"t":{"@id":"urn:t","@type":"urn:t:$"}},"t":"1"}"#,
            6,
        ),
    ] {
        let fits = document.replace('$', &x(MOST - others));
        let exceeds = document.replace('$', &x(MOST - others + 1));
        assert_eq!(limited(&fits).await.unwrap(), 1, "{document}");
        assert_eq!(
            refusal(limited(&exceeds).await),
            ResourceLimit::ResolvedIri { limit: MOST },
            "{document}"
        );
        assert_eq!(unlimited(&exceeds).await, 1, "{document}");
    }
}

#[tokio::test]
async fn an_iri_that_is_written_in_full_has_no_such_limit() {
    let long = long();
    for document in [
        format!(r#"{{"@id":"{long}","{long}":{{"@id":"{long}"}}}}"#),
        format!(r#"{{"@context":{{"@base":"http://e.org/"}},"@id":"{long}","urn:q":1}}"#),
        format!(r#"{{"urn:q":{{"@type":"{long}","@value":"1"}}}}"#),
        // Declared and not used.
        format!(
            r#"{{"@context":{{"@base":"{long}","@vocab":"{long}","t":"{long}"}},"@id":"{long}","urn:q":1}}"#
        ),
    ] {
        assert_eq!(limited(&document).await.unwrap(), 1);
    }
}

#[tokio::test]
async fn nothing_is_resolved_against_a_base_above_the_limit() {
    let long = long();
    // The last two leave nearly all of the base out.
    for reference in ["a", "", "#a", "//e.org/a", "/a"] {
        for document in [
            format!(r#"{{"@context":{{"@base":"{long}"}},"@id":"{reference}","urn:q":1}}"#),
            format!(
                r#"{{"@context":[{{"@base":"{long}"}},{{"@vocab":"{reference}"}}],"@id":"urn:a","urn:q":1}}"#
            ),
            format!(
                r#"{{"@context":[{{"@base":"{long}"}},{{"@base":"{reference}"}}],"@id":"urn:a","urn:q":1}}"#
            ),
        ] {
            let refused = refusal(limited(&document).await);
            assert_eq!(refused, ResourceLimit::BaseIri { limit: MOST });
            assert!(refused.to_string().len() < 100, "without the base's text");
            assert_eq!(unlimited(&document).await, 1);
        }
    }
    // The same for a base that the caller gives, also for a context's place.
    for (document, is_refused) in [
        (r#"{"@id":"/a","urn:q":1}"#, true),
        (r#"{"@context":"/c","@id":"urn:a","urn:q":1}"#, true),
        (r#"{"@id":"urn:a","urn:q":1}"#, false),
    ] {
        let mut options = options(limits());
        options.base = Some(Iri::parse_owned(long.clone()).unwrap());
        let result = read(document, options).await;
        if is_refused {
            assert_eq!(refusal(result), ResourceLimit::BaseIri { limit: MOST });
        } else {
            assert_eq!(result.unwrap(), 1);
        }
    }
}

#[tokio::test]
async fn languages_and_indexes_are_no_iris() {
    let vocabulary = format!("http://e.org/{}/", x(MOST));
    let document = format!(
        r#"{{"@context":{{"@vocab":"{vocabulary}",
            "l":{{"@id":"urn:l","@container":"@language"}},
            "i":{{"@id":"urn:i","@container":"@index"}},
            "none":"@none"}},
        "@id":"urn:a","l":{{"en":"a","none":"b"}},"i":{{"one":"c"}}}}"#
    );
    assert_eq!(limited(&document).await.unwrap(), 3);
}
