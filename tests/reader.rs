use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, InputForm, JsonLdReader, JsonLiteralForm, ReadOptions};
use rdf_structural_model::{GraphName, Subject, Term};
use tokio::io::{AsyncRead, AsyncWriteExt, ReadBuf, duplex};
use tokio::time::timeout;

fn options(form: InputForm, max_bytes: usize, max_quads: usize) -> ReadOptions {
    ReadOptions {
        form,
        processing_mode: rdf_jsonld_codec::ProcessingMode::JsonLd1_1,
        scope: Iri::parse_owned("urn:scope:one".to_owned()).unwrap(),
        base: None,
        max_bytes,
        max_quads,
        json_literals: JsonLiteralForm::Engine,
    }
}

const TRIPLE: &str = r#"{"@id":"urn:s","urn:p":[{"@value":"hello"}]}"#;

#[tokio::test]
async fn emits_before_document_eof_in_streaming_form() {
    let (mut source, input) = duplex(256);
    source
        .write_all(format!("[{TRIPLE},").as_bytes())
        .await
        .unwrap();
    let mut reader = JsonLdReader::new(input, options(InputForm::Streaming, 512, 2)).unwrap();
    let first = timeout(Duration::from_secs(1), reader.next_quad())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(first.graph(), GraphName::Default));
    assert!(matches!(first.triple().object(), Term::Literal(v) if v.lexical() == "hello"));

    source
        .write_all(format!("{TRIPLE}]").as_bytes())
        .await
        .unwrap();
    source.shutdown().await.unwrap();
    assert!(reader.next_quad().await.unwrap().is_some());
    assert!(reader.next_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn scopes_blank_graphs_and_subjects_together() {
    let source = br#"{"@id":"_:g","@graph":[{"@id":"_:g","urn:p":{"@id":"urn:o"}}]}"#;
    let mut reader = JsonLdReader::new(&source[..], options(InputForm::General, 512, 2)).unwrap();
    let quad = reader.next_quad().await.unwrap().unwrap();
    let GraphName::BlankNode(graph) = quad.graph() else {
        panic!("expected a blank graph")
    };
    let Subject::BlankNode(subject) = quad.triple().subject() else {
        panic!("expected a blank subject")
    };
    assert_eq!(subject, graph);
    assert_eq!(graph.scope().as_str(), "urn:scope:one");
    assert!(reader.next_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn reads_late_inline_context_and_rejects_remote_context() {
    let source = br#"{"@id":"urn:s","p":{"@value":"hello"},"@context":{"p":"urn:expanded"}}"#;
    let mut reader = JsonLdReader::new(&source[..], options(InputForm::General, 512, 2)).unwrap();
    let quad = reader.next_quad().await.unwrap().unwrap();
    assert_eq!(quad.triple().predicate().as_str(), "urn:expanded");
    let remote = br#"{"@context":"https://example.invalid/context","@id":"urn:s","urn:p":"value"}"#;
    let mut reader = JsonLdReader::new(&remote[..], options(InputForm::General, 512, 2)).unwrap();
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::RemoteContext(_))
    ));
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::Stopped)
    ));
}

#[tokio::test]
async fn distinguishes_exact_input_limit_overflow_and_quad_limit() {
    let mut exact = JsonLdReader::new(
        TRIPLE.as_bytes(),
        options(InputForm::General, TRIPLE.len(), 1),
    )
    .unwrap();
    assert!(exact.next_quad().await.unwrap().is_some());
    assert!(exact.next_quad().await.unwrap().is_none());
    let oversized = format!("{TRIPLE} ");
    let mut reader = JsonLdReader::new(
        oversized.as_bytes(),
        options(InputForm::General, TRIPLE.len(), 1),
    )
    .unwrap();
    loop {
        match reader.next_quad().await {
            Ok(Some(_)) => {}
            Err(DecodeError::InputLimit { limit }) => {
                assert_eq!(limit, TRIPLE.len());
                break;
            }
            other => panic!("expected input-limit error, got {other:?}"),
        }
    }
    let mut reader =
        JsonLdReader::new(TRIPLE.as_bytes(), options(InputForm::General, 512, 0)).unwrap();
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::QuadLimit { limit: 0 })
    ));
}

#[tokio::test]
async fn cancellation_and_io_failure_stay_typed() {
    let (_source, input) = duplex(8);
    let mut reader = JsonLdReader::new(input, options(InputForm::Streaming, 512, 2)).unwrap();
    assert!(
        timeout(Duration::from_millis(10), reader.next_quad())
            .await
            .is_err()
    );
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::Interrupted)
    ));

    struct Broken;
    impl AsyncRead for Broken {
        fn poll_read(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
            _: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::Error::new(io::ErrorKind::BrokenPipe, "fixture")))
        }
    }
    let mut reader = JsonLdReader::new(Broken, options(InputForm::General, 512, 2)).unwrap();
    assert!(
        matches!(reader.next_quad().await, Err(DecodeError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe)
    );
}

#[tokio::test]
async fn resolves_base_and_retains_iri_named_graph() {
    let source = br#"{"@id":"graph","@graph":[{"@id":"s","urn:p":{"@id":"o"}}]}"#;
    let mut options = options(InputForm::General, 512, 2);
    options.base = Some(Iri::parse_owned("https://example.org/".to_owned()).unwrap());
    let mut reader = JsonLdReader::new(&source[..], options).unwrap();
    let quad = reader.next_quad().await.unwrap().unwrap();
    assert!(
        matches!(quad.graph(), GraphName::Iri(iri) if iri.as_str() == "https://example.org/graph")
    );
    assert!(
        matches!(quad.triple().subject(), Subject::Iri(iri) if iri.as_str() == "https://example.org/s")
    );
    assert!(
        matches!(quad.triple().object(), Term::Iri(iri) if iri.as_str() == "https://example.org/o")
    );
    assert!(reader.next_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn rejects_bad_streaming_member_order() {
    let source = br#"{"@id":"urn:s","urn:p":"value","@context":{"p":"urn:other"}}"#;
    let mut reader = JsonLdReader::new(&source[..], options(InputForm::Streaming, 512, 2)).unwrap();
    loop {
        match reader.next_quad().await {
            Ok(Some(_)) => {}
            Err(DecodeError::Syntax(_)) => break,
            other => panic!("expected a streaming order error, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn explicit_jsonld_10_mode_rejects_propagate_from_w3c_tc029() {
    // W3C ToRDF tc029, json-ld-api revision fd4f7eb41f679fb73a54923143c473c3a1d06093.
    let input = br#"{"@context":{"@propagate":true}}"#;
    let mut configuration = options(InputForm::General, 512, 4);
    configuration.processing_mode = rdf_jsonld_codec::ProcessingMode::JsonLd1_0;
    let mut reader = JsonLdReader::new(&input[..], configuration).unwrap();
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::Syntax(error))
            if matches!(error.code(), Some(oxjsonld::JsonLdErrorCode::InvalidContextEntry))
    ));

    let mut configuration = options(InputForm::General, 512, 4);
    configuration.processing_mode = rdf_jsonld_codec::ProcessingMode::JsonLd1_1;
    let mut reader = JsonLdReader::new(&input[..], configuration).unwrap();
    assert!(reader.next_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn remote_context_requires_a_loader_on_the_tokio_parser() {
    use oxjsonld::{JsonLdParser, JsonLdRemoteDocument};

    const CONTEXT: &str = "https://example.invalid/context";
    const DOCUMENT: &[u8] =
        br#"{"@context":"https://example.invalid/context","@id":"urn:s","p":"value"}"#;
    const PAYLOAD: &[u8] = br#"{"@context":{"p":"urn:expanded"}}"#;

    // Establish that expansion accepts the same document and context when the
    // upstream parser variant has a loader. This is a control, not a codec path.
    let result = JsonLdParser::new()
        .for_slice(&DOCUMENT)
        .with_load_document_callback(|url, _| {
            assert_eq!(url, CONTEXT);
            Ok(JsonLdRemoteDocument {
                document: PAYLOAD.to_vec(),
                document_url: CONTEXT.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].predicate.as_str(), "urn:expanded");

    let mut reader = JsonLdReader::new(DOCUMENT, options(InputForm::General, 512, 2)).unwrap();
    let Err(DecodeError::RemoteContext(error)) = reader.next_quad().await else {
        panic!("expected unsupported remote context from the Tokio reader");
    };
    assert!(matches!(
        error.code(),
        Some(oxjsonld::JsonLdErrorCode::LoadingRemoteContextFailed)
    ));
    assert!(matches!(
        reader.next_quad().await,
        Err(DecodeError::Stopped)
    ));
}

#[tokio::test]
async fn canonicalizes_json_literals_with_jcs_on_request() {
    // UTF-8 byte order puts U+FB01 before U+1F600; UTF-16 order (RFC 8785) does not.
    let source = "{\"urn:p\":{\"@type\":\"@json\",\"@value\":{\"\u{fb01}\":1,\"\u{1f600}\":2}}}";
    let mut lexical = Vec::new();
    for form in [JsonLiteralForm::Engine, JsonLiteralForm::Jcs] {
        let settings = ReadOptions {
            json_literals: form,
            ..options(InputForm::General, 512, 1)
        };
        let mut reader = JsonLdReader::new(source.as_bytes(), settings).unwrap();
        let quad = reader.next_quad().await.unwrap().unwrap();
        let Term::Literal(literal) = quad.triple().object() else {
            panic!("expected a JSON literal")
        };
        lexical.push(literal.lexical().to_owned());
    }
    assert_eq!(lexical[0], "{\"\u{fb01}\":1,\"\u{1f600}\":2}");
    assert_eq!(lexical[1], "{\"\u{1f600}\":2,\"\u{fb01}\":1}");
}
