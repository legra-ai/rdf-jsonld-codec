//! What a context may hold: its terms, and how many build on one another.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdReader, ReadLimits, ReadOptions, ResourceLimit};

async fn read(context: &str, limit: Option<usize>) -> Result<usize, DecodeError> {
    let document = format!(r#"{{"@context":{context},"@id":"urn:a","urn:p":1}}"#);
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.ignore_invalid_terms = true;
    if let Some(limit) = limit {
        options.limits =
            ReadLimits::default().with_max_context_terms(NonZeroUsize::new(limit).unwrap());
    }
    let mut reader = JsonLdReader::new(document.as_bytes(), options)?;
    let mut quads = 0;
    while reader.next_quad().await?.is_some() {
        quads += 1;
    }
    Ok(quads)
}

/// A context of `length` terms, each defined with the next. The last has
/// `end` for its definition.
fn chain(length: usize, end: &str) -> String {
    let mut terms: Vec<String> = (1..length)
        .map(|number| format!(r#""t{number}":"t{}""#, number + 1))
        .collect();
    terms.push(format!(r#""t{length}":{end}"#));
    format!("{{{}}}", terms.join(","))
}

fn is_limit(result: &Result<usize, DecodeError>, most: usize) -> bool {
    matches!(
        result,
        Err(DecodeError::ResourceLimit(ResourceLimit::ContextTerms { limit })) if *limit == most
    )
}

/// The end of the chain is an error, which only a reader that goes there sees.
#[tokio::test]
async fn a_chain_of_terms_is_followed_no_further_than_the_limit() {
    let result = read(&chain(100, "5"), Some(100)).await;
    assert!(matches!(result, Err(DecodeError::Syntax(_))), "{result:?}");
    for length in [101, 5_000] {
        let result = read(&chain(length, "5"), Some(100)).await;
        assert!(is_limit(&result, 100), "{result:?}");
    }
    let fits = read(&chain(100, r#""urn:t""#), Some(100)).await;
    assert_eq!(fits.unwrap(), 1);
}

/// What a context may hold is what it has at its end, as before.
#[tokio::test]
async fn terms_count_as_they_are_at_the_end() {
    for (context, terms) in [
        (r#"{"a":"urn:a","b":"urn:b"}"#, 2),
        // Of an earlier context too, and once if it is defined again.
        (r#"[{"a":"urn:a","b":"urn:b"},{"c":"urn:c"}]"#, 3),
        (r#"[{"a":"urn:a","b":"urn:b"},{"b":"urn:c"}]"#, 2),
        (r#"[{"a":"urn:a","b":"urn:b"},{"a":"b","b":"urn:c"}]"#, 2),
        (r#"[{"a":"urn:a","b":"urn:b"},null,{"c":"urn:c"}]"#, 2),
        // Without an IRI, and ignored for want of a valid one.
        (r#"{"a":null,"b":{"@id":null}}"#, 2),
        (r#"{"a":"no IRI","b":"urn:b"}"#, 2),
        // In the form of a keyword, or defined as that: no term. The latter
        // also takes an earlier definition away.
        (r#"{"@foo":"urn:a","b":"urn:b","c":"urn:c"}"#, 2),
        (r#"{"a":"@foo","b":"urn:b","c":"urn:c"}"#, 2),
        (r#"{"a":"@foo","b":"@foo","c":"@foo","d":"urn:d"}"#, 1),
        (r#"[{"a":"urn:a","b":"urn:b"},{"c":"urn:c","a":"@foo"}]"#, 2),
        // One that others need first counts once.
        (r#"{"a":"c:a","b":"c:b","c":"urn:c/"}"#, 3),
        (r#"{"@type":{"@container":"@set"},"a":"urn:a"}"#, 2),
        // The context of a term has those around it that are defined by then.
        (r#"{"a":{"@id":"urn:a","@context":{"b":"urn:b"}}}"#, 1),
        (
            r#"[{"a":"urn:a"},{"b":{"@id":"urn:b","@context":{"c":"urn:c","a":"c"}}}]"#,
            2,
        ),
    ] {
        assert_eq!(read(context, None).await.unwrap(), 1, "{context}");
        let fits = read(context, Some(terms)).await;
        assert!(fits.is_ok(), "{context}: {fits:?}");
        if terms > 1 {
            let result = read(context, Some(terms - 1)).await;
            assert!(is_limit(&result, terms - 1), "{context}: {result:?}");
        }
    }
}

/// Contexts of terms, each inside the one before and with a chain of `length`
/// terms. The end of each chain has the next context.
fn nested(contexts: usize, length: usize) -> String {
    (0..contexts).fold(r#"{"end":"urn:end"}"#.to_owned(), |inner, _| {
        chain(length, &format!(r#"{{"@id":"urn:t","@context":{inner}}}"#))
    })
}

fn chain_is_too_long(result: &Result<usize, DecodeError>) -> bool {
    matches!(
        result,
        Err(DecodeError::ResourceLimit(ResourceLimit::TermChain {
            limit: 256
        }))
    )
}

/// The stack is that of a thread by default.
fn in_2_mib(test: impl Future<Output = ()> + Send + 'static) {
    let run = || {
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        runtime.unwrap().block_on(test);
    };
    let thread = std::thread::Builder::new().stack_size(2 * 1024 * 1024);
    thread.spawn(run).unwrap().join().unwrap();
}

#[test]
fn a_chain_has_a_limit_of_its_own() {
    assert_eq!(ReadLimits::MAX_TERM_CHAIN, 256);
    in_2_mib(async {
        assert_eq!(read(&chain(256, r#""urn:t""#), None).await.unwrap(), 1);
        for length in [257, 50_000] {
            let result = read(&chain(length, r#""urn:t""#), None).await;
            assert!(chain_is_too_long(&result), "{length}: {result:?}");
        }
        // Many terms that build on one, or on none, are no chain.
        let many: String = (0..5_000).map(|n| format!(r#""a{n}":"z:{n}","#)).collect();
        let many = format!(r#"{{{many}"z":"urn:z/"}}"#);
        assert_eq!(read(&many, None).await.unwrap(), 1);
    });
}

#[test]
fn a_chain_goes_on_in_the_context_of_a_term() {
    in_2_mib(async {
        assert_eq!(read(&nested(20, 13), None).await.unwrap(), 1);
        let result = read(&nested(20, 14), None).await;
        assert!(chain_is_too_long(&result), "{result:?}");
        // Contexts without a chain nest as deep as the document may.
        assert_eq!(read(&nested(100, 1), None).await.unwrap(), 1);
    });
}
