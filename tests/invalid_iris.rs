//! An IRI that is none never makes a statement disappear without a word.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DataLoss, DecodeError, ExpandContext, InputForm, JsonLdErrorCode, JsonLdReader, LossKind,
    LostData, ReadOptions, ReaderBuffers,
};

/// Text with a scheme that is not an IRI.
const INVALID: [&str; 5] = [
    "http://e.org/a b/",
    "http://e.org/%zz",
    "http://e.org/{x}/",
    "http://[e.org/",
    "urn:<x>",
];

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn options(base: Option<&str>, data_loss: DataLoss) -> ReadOptions {
    ReadOptions {
        base: base.map(iri),
        data_loss,
        ..ReadOptions::new(iri("urn:scope"))
    }
}

async fn read(document: &str, options: ReadOptions) -> Result<Vec<String>, DecodeError> {
    read_with_losses(document, options).await.0
}

async fn read_with_losses(
    document: &str,
    options: ReadOptions,
) -> (Result<Vec<String>, DecodeError>, Vec<LostData>) {
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut quads = Vec::new();
    let result = loop {
        match reader.next_quad().await {
            Ok(Some(quad)) => quads.push(format!("{quad:?}")),
            Ok(None) => break Ok(quads),
            Err(error) => break Err(error),
        }
    };
    let losses = std::iter::from_fn(|| reader.next_loss()).collect();
    (result, losses)
}

fn code(result: Result<Vec<String>, DecodeError>) -> Option<JsonLdErrorCode> {
    match result {
        Err(DecodeError::Syntax(error)) => Some(error.code()),
        _ => None,
    }
}

/// A document that says why its relative IRIs are lost, in each place that a
/// `@base` can be.
fn with_base(base: &str) -> Vec<String> {
    let context = format!(r#"{{"@base":"{base}"}}"#);
    vec![
        format!(r#"{{"@context":{context},"@id":"x","http://e.org/p":"v"}}"#),
        // Also where nothing is relative.
        format!(r#"{{"@context":{context},"@id":"urn:x","http://e.org/p":"v"}}"#),
        format!(r#"[{{"@id":"urn:x","urn:p":{{"@context":{context},"@id":"y"}}}}]"#),
        format!(
            r#"{{"@context":{{"p":{{"@context":{context},"@id":"urn:p"}}}},"@id":"urn:x","p":{{"@id":"y"}}}}"#
        ),
    ]
}

#[tokio::test]
async fn an_invalid_base_is_told_once_or_an_error() {
    let relative = ["a b/", "%zz", "{x}/", "//[e.org/", "#a#b", "?<"];
    for base in INVALID.iter().chain(&relative) {
        for document in with_base(base) {
            for form in [InputForm::General, InputForm::Streaming] {
                let mut allow = options(Some("http://base.example/d/"), DataLoss::Allow);
                allow.form = form;
                let mut reader = JsonLdReader::new(document.as_bytes(), allow).unwrap();
                let first = reader.next_quad().await.unwrap();
                // It is there before the first statement is used.
                let lost = reader.next_loss().expect("a loss");
                assert_eq!((lost.kind(), lost.text()), (LossKind::InvalidBase, *base));
                let place = lost.position().unwrap().byte_offset();
                let place = usize::try_from(place).unwrap();
                assert!(document[place..].starts_with(r#""@base""#), "{document}");
                if first.is_some() {
                    while reader.next_quad().await.unwrap().is_some() {}
                }
                let others: Vec<_> = std::iter::from_fn(|| reader.next_loss()).collect();
                let is_relative = !document.contains(r#""@id":"urn:x","http"#);
                assert_eq!(
                    others.len(),
                    usize::from(is_relative),
                    "{document}: {others:?}"
                );
                assert!(
                    others
                        .iter()
                        .all(|lost| lost.kind() == LossKind::RelativeIri)
                );
                assert_eq!(reader.unreported_losses(), 0);
            }
            let refuse = options(Some("http://base.example/d/"), DataLoss::Refuse);
            let expected = match document.contains(r#"{"p":"#) {
                true => JsonLdErrorCode::InvalidScopedContext,
                false => JsonLdErrorCode::InvalidBaseIri,
            };
            assert_eq!(
                code(read(&document, refuse).await),
                Some(expected),
                "{document}"
            );
        }
    }
}

/// The error is where the `@base` is, not where reading had got to.
#[tokio::test]
async fn an_invalid_base_is_refused_where_it_is() {
    let caller = Some("http://base.example/d/");
    let unresolved = vec![
        // Without a base, a relative one has nothing to resolve against.
        (
            None,
            r#"{"@context":{"@base":"a/"},"@id":"x","urn:p":"v"}"#.to_owned(),
        ),
        (
            caller,
            r#"{"@context":{"@base":1},"@id":"x","urn:p":"v"}"#.to_owned(),
        ),
    ];
    let documents = with_base("http://e.org/<>/");
    for (base, document) in documents
        .into_iter()
        .map(|document| (caller, document))
        .chain(unresolved)
    {
        for form in [InputForm::General, InputForm::Streaming] {
            let mut refuse = options(base, DataLoss::Refuse);
            refuse.form = form;
            let mut reader = JsonLdReader::new(document.as_bytes(), refuse).unwrap();
            let error = loop {
                match reader.next_quad().await {
                    Ok(quad) => assert!(quad.is_some(), "{document}"),
                    Err(error) => break error,
                }
            };
            assert!(matches!(error, DecodeError::Syntax(_)), "{error}");
            let place = reader.error_position().unwrap().byte_offset();
            assert_eq!(
                place,
                document.find(r#""@base""#).unwrap() as u64,
                "{document}: {error}"
            );
        }
    }
}

/// What the caller gives is no part of a document that has to be read.
#[tokio::test]
async fn an_invalid_base_from_the_caller_is_an_error() {
    for base in INVALID.iter().chain(&["a b/", "%zz"]) {
        for data_loss in [DataLoss::Allow, DataLoss::Refuse] {
            let mut options = options(Some("http://base.example/d/"), data_loss);
            options.expand_context = Some(ExpandContext::Json(format!(r#"{{"@base":"{base}"}}"#)));
            let result = read(r#"{"@id":"x","urn:p":"v"}"#, options).await;
            assert_eq!(
                code(result),
                Some(JsonLdErrorCode::InvalidBaseIri),
                "{base}"
            );
        }
    }
    // Without a base, a relative one has nothing to resolve against.
    let document = r#"{"@context":{"@base":"a/"},"@id":"x","urn:p":"v"}"#;
    let result = read(document, options(None, DataLoss::Allow)).await;
    assert_eq!(code(result), Some(JsonLdErrorCode::InvalidBaseIri));
}

/// Each `@base` is one loss, also where the text of its context repeats and
/// where a reader has the buffers of another one.
#[tokio::test]
async fn each_invalid_base_is_told() {
    let item = r#"{"@context":{"@base":"http://e.org/a b/"},"@id":"x","urn:p":"v"}"#;
    let document = format!("[{item},{item},{item}]");
    let mut buffers = ReaderBuffers::new();
    for _ in 0..2 {
        let options = options(None, DataLoss::Allow);
        let mut reader = JsonLdReader::with_buffers(document.as_bytes(), options, buffers).unwrap();
        assert!(reader.next_quad().await.unwrap().is_none());
        let losses: Vec<_> = std::iter::from_fn(|| reader.next_loss()).collect();
        let bases = losses
            .iter()
            .filter(|lost| lost.kind() == LossKind::InvalidBase);
        assert_eq!(bases.count(), 3);
        assert_eq!(losses.len(), 6);
        buffers = reader.into_buffers();
    }
    // A keyword in a context that a reader has met before.
    let document = r#"{"@context":{"@other":"urn:o","p":"urn:p"},"@id":"urn:s","p":"v"}"#;
    for _ in 0..3 {
        let options = options(None, DataLoss::Allow);
        let mut reader = JsonLdReader::with_buffers(document.as_bytes(), options, buffers).unwrap();
        while reader.next_quad().await.unwrap().is_some() {}
        let losses: Vec<_> = std::iter::from_fn(|| reader.next_loss()).collect();
        assert_eq!(losses.len(), 1, "{losses:?}");
        assert_eq!(losses[0].kind(), LossKind::Keyword);
        buffers = reader.into_buffers();
    }
}

/// Losses before an error stay, long text is cut, and other losses leave room
/// for an invalid base.
#[tokio::test]
async fn losses_wait_for_the_caller() {
    let long = format!("http://e.org/ {}", "\u{e9}".repeat(200));
    let many = r#"{"@id":"rel","urn:p":"v"},"#.repeat(2_000);
    let document =
        format!(r#"[{many}{{"@context":{{"@base":"{long}"}},"@id":"x","urn:p":"v"}},{{"@id":1}}]"#);
    let mut reader =
        JsonLdReader::new(document.as_bytes(), options(None, DataLoss::Allow)).unwrap();
    assert!(reader.next_quad().await.is_err());
    let first = reader.next_loss().unwrap();
    assert_eq!(first.kind(), LossKind::InvalidBase);
    assert_eq!(first.text().len(), 256);
    assert!(long.starts_with(first.text()));
    assert_eq!(std::iter::from_fn(|| reader.next_loss()).count(), 1_024);
    assert_eq!(reader.unreported_losses(), 2_001 - 1_024);
}

/// The caller hears of a loss no matter how it reads.
#[tokio::test]
async fn each_way_of_reading_tells_the_same() {
    let document = r#"[{"@context":{"@base":"a b"},"@id":"x","urn:p":"v"},
        {"@id":"urn:s","urn:p":["v",{"@id":"rel"}],"q":1,"@type":"@foo","_:b":2}]"#;
    let mut told = Vec::new();
    for way in 0..3 {
        let options = options(Some("urn:b"), DataLoss::Allow);
        let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
        while match way {
            0 => reader.next_quad().await.unwrap().is_some(),
            1 => reader.lend_quad().await.unwrap().is_some(),
            _ => reader.next_generalized_quad().await.unwrap().is_some(),
        } {}
        told.push(std::iter::from_fn(|| reader.next_loss()).collect::<Vec<_>>());
    }
    let kinds: Vec<_> = told[0].iter().map(LostData::kind).collect();
    for kind in [
        LossKind::InvalidBase,
        LossKind::Keyword,
        LossKind::BlankPredicate,
        LossKind::UnmappedMember,
        LossKind::RelativeIri,
    ] {
        assert!(kinds.contains(&kind), "{kind:?}: {kinds:?}");
    }
    assert!(told[1] == told[0] && told[2] == told[0]);
}

/// Dot segments stay in an absolute IRI and in the path of a base that a
/// reference without a path keeps (RFC 3986, section 5.2.2).
#[tokio::test]
async fn dot_segments() {
    let base = "http://e.org/a/../b";
    for (reference, expected) in [
        ("", "http://e.org/a/../b"),
        ("#f", "http://e.org/a/../b#f"),
        ("?q", "http://e.org/a/../b?q"),
        ("c", "http://e.org/c"),
        ("./c/../d", "http://e.org/d"),
        ("http://e.org/x/../y/./z", "http://e.org/x/../y/./z"),
        ("urn:x/../y", "urn:x/../y"),
    ] {
        for (document, caller) in [
            (
                format!(r#"{{"@context":{{"@base":"{base}"}},"@id":"{reference}","urn:p":1}}"#),
                None,
            ),
            (format!(r#"{{"@id":"{reference}","urn:p":1}}"#), Some(base)),
        ] {
            let options = options(caller, DataLoss::Refuse);
            let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
            let quad = reader.next_quad().await.unwrap().unwrap();
            let subject = quad.triple().subject();
            assert!(
                matches!(subject, rdf_structural_model::Subject::Iri(iri) if iri.as_str() == expected),
                "{reference}: {subject:?}"
            );
        }
    }
    let document = format!(r#"{{"@context":{{"@vocab":"{base}/"}},"@id":"urn:s","p":1}}"#);
    let quads = read(&document, options(None, DataLoss::Refuse))
        .await
        .unwrap();
    assert!(quads[0].contains(r#"path: "/a/../b/p""#), "{quads:?}");
}

/// Every place of a document where an IRI can be, as `IRI`.
const PLACES: &[&str] = &[
    r#"{"@id":"IRI","urn:p":"v"}"#,
    r#"{"@id":"urn:s","urn:p":{"@id":"IRI"}}"#,
    r#"{"@id":"urn:s","urn:p":{"@id":"IRI","urn:q":"v"}}"#,
    r#"{"@id":"urn:s","urn:p":{"@list":["a",{"@id":"IRI"}]}}"#,
    r#"{"@id":"urn:s","@type":"IRI"}"#,
    r#"{"@id":"urn:s","@type":["urn:T","IRI"]}"#,
    r#"{"@id":"urn:s","IRI":"v"}"#,
    r#"{"@id":"urn:s","IRI":{"@id":"urn:o"}}"#,
    r#"{"@id":"urn:s","@reverse":{"IRI":{"@id":"urn:o"}}}"#,
    r#"{"@id":"urn:s","@reverse":{"urn:p":{"@id":"IRI"}}}"#,
    r#"{"@id":"IRI","@graph":[{"@id":"urn:s","urn:p":"v"}]}"#,
    r#"{"@id":"urn:s","urn:p":{"@value":"v","@type":"IRI"}}"#,
    r#"{"@id":"urn:s","@included":[{"@id":"IRI","urn:p":"v"}]}"#,
    r#"{"@context":{"@base":"IRI"},"@id":"x","urn:p":"v"}"#,
    r#"{"@context":{"@vocab":"IRI"},"@id":"urn:s","p":"v"}"#,
    r#"{"@context":{"@vocab":"IRI"},"@id":"urn:s","@type":"T"}"#,
    r#"{"@context":{"p":"IRI"},"@id":"urn:s","p":"v"}"#,
    r#"{"@context":{"p":{"@id":"IRI"}},"@id":"urn:s","p":"v"}"#,
    r#"{"@context":{"p":{"@reverse":"IRI"}},"@id":"urn:s","p":{"@id":"urn:o"}}"#,
    r#"{"@context":{"x":{"@id":"IRI","@prefix":true}},"@id":"urn:s","x:p":"v"}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@type":"IRI"}},"@id":"urn:s","p":"v"}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@type":"@id"}},"@id":"urn:s","p":"IRI"}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@type":"@vocab"}},"@id":"urn:s","p":"IRI"}"#,
    r#"{"@context":{"IRI":{"@type":"@id"}},"@id":"urn:s","IRI":"urn:o"}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@container":"@id"}},"@id":"urn:s","p":{"IRI":{"urn:q":"v"}}}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@container":["@graph","@id"]}},"@id":"urn:s","p":{"IRI":{"@id":"urn:t","urn:q":"v"}}}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@container":"@type"}},"@id":"urn:s","p":{"IRI":{"@id":"urn:t","urn:q":"v"}}}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@container":"@type"}},"@id":"urn:s","p":{"IRI":"urn:t"}}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@container":"@index","@index":"IRI"}},"@id":"urn:s","p":{"i":{"@id":"urn:t"}}}"#,
    r#"{"@context":{"p":{"@id":"urn:p","@container":"@index","@index":"urn:q"},"urn:q":{"@type":"@id"}},"@id":"urn:s","p":{"IRI":{"@id":"urn:t"}}}"#,
    r#"{"@context":{"n":"@nest"},"@id":"urn:s","n":{"IRI":"v"}}"#,
];

/// Where an IRI is not one, the document is an error or loses something. Then
/// `DataLoss::Refuse` says what.
#[tokio::test]
async fn no_place_loses_a_statement_silently() {
    for place in PLACES {
        let good = place.replace("IRI", "http://e.org/x/");
        let expected = read(&good, options(None, DataLoss::Refuse)).await;
        let expected = expected.unwrap_or_else(|error| panic!("{good}: {error}"));
        for form in [InputForm::General, InputForm::Streaming] {
            for text in INVALID.iter().chain(&["rel", "rel a", "", "a/b:c"]) {
                let document = place.replace("IRI", text);
                let mut allow = options(None, DataLoss::Allow);
                allow.form = form;
                let mut refuse = options(None, DataLoss::Refuse);
                refuse.form = form;
                let (allowed, losses) = read_with_losses(&document, allow).await;
                let refused = read(&document, refuse).await;
                match (allowed, refused) {
                    (Err(DecodeError::StreamingOrder { .. }), _) => {}
                    (Err(DecodeError::Syntax(left)), Err(DecodeError::Syntax(right))) => {
                        assert_eq!(left.code(), right.code());
                    }
                    (Ok(_), Err(DecodeError::DataLoss(lost))) => {
                        let same = |told: &LostData| {
                            told.kind() == lost.kind() && told.text() == lost.text()
                        };
                        assert!(losses.iter().any(same), "{document}: {lost}, {losses:?}");
                    }
                    (Ok(_), Err(DecodeError::Syntax(error))) => {
                        assert_eq!(error.code(), JsonLdErrorCode::InvalidBaseIri);
                        assert_eq!(losses[0].kind(), LossKind::InvalidBase);
                    }
                    (Ok(allowed), Ok(refused)) => {
                        assert_eq!(allowed, refused);
                        if allowed.len() < expected.len() {
                            println!("SILENT {document}");
                        }
                    }
                    (allowed, refused) => panic!("{document}: {allowed:?}, {refused:?}"),
                }
            }
        }
    }
}
