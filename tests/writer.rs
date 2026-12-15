use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    EncodeError, InputForm, JsonLdReader, JsonLdWriter, ReadOptions, WriteOptions,
};
use rdf_structural_model::{BlankNodeId, GraphName, Literal, Quad, Subject, Term, Triple};
use tokio::io::{AsyncWrite, duplex};
use tokio::time::timeout;

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn options(max_item_bytes: usize) -> WriteOptions {
    WriteOptions {
        scope: iri("urn:private:scope"),
        max_item_bytes,
    }
}

fn triple(object: Term) -> Triple {
    Triple::new(Subject::Iri(iri("urn:s")), iri("urn:p"), object)
}

#[tokio::test]
async fn round_trips_expanded_quads_and_does_not_serialize_blank_scope() {
    let blank =
        BlankNodeId::try_new(iri("urn:private:scope"), "unusual label!".to_owned()).unwrap();
    let quads = [
        Quad::new(
            triple(Term::Literal(Literal::string(
                "a quote: \"\nand a backslash: \\",
            ))),
            GraphName::Default,
        ),
        Quad::new(
            Triple::new(
                Subject::BlankNode(blank.clone()),
                iri("urn:p"),
                Term::Iri(iri("urn:o")),
            ),
            GraphName::BlankNode(blank),
        ),
        Quad::new(
            triple(Term::Iri(iri("urn:o"))),
            GraphName::Iri(iri("urn:graph")),
        ),
    ];
    let mut writer = JsonLdWriter::new(Vec::new(), options(256));
    for quad in &quads {
        writer.write_quad(quad).await.unwrap();
    }
    let bytes = writer.finish().await.unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(!text.contains("urn:private:scope"));
    let mut reader = JsonLdReader::new(
        bytes.as_slice(),
        ReadOptions {
            form: InputForm::Streaming,
            processing_mode: rdf_jsonld_codec::ProcessingMode::JsonLd1_1,
            scope: iri("urn:read:scope"),
            base: None,
            max_bytes: 1024,
            max_quads: 3,
        },
    )
    .unwrap();
    assert_eq!(reader.next_quad().await.unwrap().unwrap(), quads[0]);
    let quad = reader.next_quad().await.unwrap().unwrap();
    let Subject::BlankNode(subject) = quad.triple().subject() else {
        panic!("expected blank subject")
    };
    let GraphName::BlankNode(graph) = quad.graph() else {
        panic!("expected blank graph")
    };
    assert_eq!(graph, subject);
    assert_eq!(reader.next_quad().await.unwrap().unwrap(), quads[2]);
    assert!(reader.next_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn oversized_item_and_foreign_scope_leave_valid_empty_output() {
    let mut writer = JsonLdWriter::new(Vec::new(), options(64));
    let oversized = Quad::new(
        triple(Term::Literal(Literal::string("q".repeat(200)))),
        GraphName::Default,
    );
    assert!(matches!(
        writer.write_quad(&oversized).await,
        Err(EncodeError::ItemLimit { limit: 64 })
    ));
    let foreign = BlankNodeId::try_new(iri("urn:foreign"), "id".to_owned()).unwrap();
    let foreign = Quad::new(triple(Term::BlankNode(foreign)), GraphName::Default);
    assert!(matches!(
        writer.write_quad(&foreign).await,
        Err(EncodeError::ForeignBlankScope)
    ));
    assert_eq!(writer.finish().await.unwrap(), b"[]");
}

#[tokio::test]
async fn a_blocked_sink_backpressures_and_cancellation_poisoning_is_typed() {
    let (output, _sink) = duplex(8);
    let mut writer = JsonLdWriter::new(output, options(256));
    let quad = Quad::new(triple(Term::Iri(iri("urn:o"))), GraphName::Default);
    assert!(
        timeout(Duration::from_millis(10), writer.write_quad(&quad))
            .await
            .is_err()
    );
    assert!(matches!(
        writer.write_quad(&quad).await,
        Err(EncodeError::Interrupted)
    ));
    assert!(matches!(
        writer.finish().await,
        Err(EncodeError::Interrupted)
    ));
}

#[tokio::test]
async fn short_writes_and_flush_failure_are_observed() {
    #[derive(Default)]
    struct ShortSink {
        bytes: Vec<u8>,
        flushed: bool,
        fail_flush: bool,
    }
    impl AsyncWrite for ShortSink {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _: &mut Context<'_>,
            data: &[u8],
        ) -> Poll<io::Result<usize>> {
            let count = 2.min(data.len());
            self.bytes.extend_from_slice(&data[..count]);
            Poll::Ready(Ok(count))
        }
        fn poll_flush(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            if self.fail_flush {
                return Poll::Ready(Err(io::Error::new(io::ErrorKind::BrokenPipe, "fixture")));
            }
            self.flushed = true;
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
            panic!("the writer must not shut down the caller's sink");
        }
    }
    let mut writer = JsonLdWriter::new(ShortSink::default(), options(128));
    let quad = Quad::new(triple(Term::Iri(iri("urn:o"))), GraphName::Default);
    writer.write_quad(&quad).await.unwrap();
    let sink = writer.finish().await.unwrap();
    assert!(sink.flushed);
    assert_eq!(
        sink.bytes,
        br#"[{"@id":"urn:s","urn:p":[{"@id":"urn:o"}]}]"#
    );
    let writer = JsonLdWriter::new(
        ShortSink {
            fail_flush: true,
            ..ShortSink::default()
        },
        options(128),
    );
    assert!(
        matches!(writer.finish().await, Err(EncodeError::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe)
    );
}

#[tokio::test]
async fn round_trips_language_and_typed_lexical_value() {
    use rdf_structural_model::{BaseDirection, LanguageTag};
    let language = LanguageTag::try_new("en".to_owned()).unwrap();
    let typed = Literal::typed("007", iri("http://www.w3.org/2001/XMLSchema#integer")).unwrap();
    let values = [Literal::language_tagged("hello", language.clone()), typed];
    let mut writer = JsonLdWriter::new(Vec::new(), options(256));
    let directional = Literal::directional("hello", language, BaseDirection::Ltr);
    let directional = Quad::new(triple(Term::Literal(directional)), GraphName::Default);
    assert!(matches!(
        writer.write_quad(&directional).await,
        Err(EncodeError::UnsupportedTerm)
    ));
    for value in &values {
        let quad = Quad::new(triple(Term::Literal(value.clone())), GraphName::Default);
        writer.write_quad(&quad).await.unwrap();
    }
    let bytes = writer.finish().await.unwrap();
    let settings = ReadOptions {
        form: InputForm::Streaming,
        processing_mode: rdf_jsonld_codec::ProcessingMode::JsonLd1_1,
        scope: iri("urn:read:scope"),
        base: None,
        max_bytes: 1024,
        max_quads: 2,
    };
    let mut reader = JsonLdReader::new(bytes.as_slice(), settings).unwrap();
    for value in values {
        let quad = reader.next_quad().await.unwrap().unwrap();
        assert_eq!(quad.triple().object(), &Term::Literal(value));
    }
    assert!(reader.next_quad().await.unwrap().is_none());
}

fn json_quad(lexical: &str) -> Quad {
    let datatype = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON");
    let literal = Literal::typed(lexical, datatype).unwrap();
    Quad::new(triple(Term::Literal(literal)), GraphName::Default)
}

#[tokio::test]
async fn emits_native_json_values_for_rdf_json_literals() {
    // W3C FromRDF tjs01–tjs07, tjs10 and tjs11, json-ld-api fd4f7eb41f679fb73a54923143c473c3a1d06093.
    for lexical in [
        "true",
        "false",
        "1.23",
        "0",
        "123",
        r#"{"foo":"bar"}"#,
        r#"[{"foo":"bar"}]"#,
        r#""string""#,
        "null",
    ] {
        let quad = json_quad(lexical);
        let mut writer = JsonLdWriter::new(Vec::new(), options(256));
        writer.write_quad(&quad).await.unwrap();
        let bytes = writer.finish().await.unwrap();
        let value: serde_json::Value = serde_json::from_str(lexical).unwrap();
        let document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            document,
            serde_json::json!([{"@id":"urn:s","urn:p":[{"@type":"@json","@value":value}]}])
        );

        let mut reader = JsonLdReader::new(
            bytes.as_slice(),
            ReadOptions {
                form: InputForm::Streaming,
                processing_mode: rdf_jsonld_codec::ProcessingMode::JsonLd1_1,
                scope: iri("urn:read:scope"),
                base: None,
                max_bytes: 256,
                max_quads: 1,
            },
        )
        .unwrap();
        assert_eq!(reader.next_quad().await.unwrap(), Some(quad));
        assert!(reader.next_quad().await.unwrap().is_none());
    }
}

#[tokio::test]
async fn invalid_json_literal_leaves_the_output_unchanged() {
    // W3C FromRDF tjs08 and tjs09 plus a trailing-token guard.
    for lexical in ["bareword", "[{]", "null null"] {
        let invalid = json_quad(lexical);
        let mut writer = JsonLdWriter::new(Vec::new(), options(256));
        assert!(
            matches!(
                writer.write_quad(&invalid).await,
                Err(EncodeError::InvalidJsonLiteral(_))
            ),
            "{lexical:?}"
        );
        writer.write_quad(&json_quad("true")).await.unwrap();
        assert_eq!(
            writer.finish().await.unwrap(),
            br#"[{"@id":"urn:s","urn:p":[{"@type":"@json","@value":true}]}]"#
        );
    }
}

#[tokio::test]
async fn json_literal_is_bounded_by_the_staged_item_byte_limit() {
    let item = br#"{"@id":"urn:s","urn:p":[{"@type":"@json","@value":{"key":[1,2,3]}}]}"#;
    let quad = json_quad(r#"{"key":[1,2,3]}"#);
    let mut exact = JsonLdWriter::new(Vec::new(), options(item.len()));
    exact.write_quad(&quad).await.unwrap();
    assert_eq!(&exact.finish().await.unwrap()[1..=item.len()], item);
    let mut short = JsonLdWriter::new(Vec::new(), options(item.len() - 1));
    assert!(matches!(
        short.write_quad(&quad).await,
        Err(EncodeError::ItemLimit { limit }) if limit == item.len() - 1
    ));
    assert_eq!(short.finish().await.unwrap(), b"[]");
}
