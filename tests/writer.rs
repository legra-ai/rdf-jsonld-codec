use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    EncodeError, InputForm, JsonLdReader, JsonLdWriter, JsonLiteralForm, RdfDirection, ReadOptions,
    WriteOptions,
};
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};
use tokio::io::{AsyncWrite, duplex};
use tokio::time::timeout;

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn options(max_item_bytes: usize) -> WriteOptions {
    WriteOptions {
        scope: iri("urn:private:scope"),
        max_item_bytes,
        use_rdf_type: false,
        use_native_types: false,
        rdf_direction: None,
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
            json_literals: JsonLiteralForm::Engine,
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
        json_literals: JsonLiteralForm::Engine,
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
                json_literals: JsonLiteralForm::Engine,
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
    for lexical in ["bareword", "[{]", "null null", " \t\n"] {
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

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn type_quad(object: Term, graph: GraphName) -> Quad {
    Quad::new(
        Triple::new(Subject::Iri(iri("urn:s")), iri(RDF_TYPE), object),
        graph,
    )
}

#[tokio::test]
async fn defaults_to_keyword_type_for_resource_objects_only() {
    // JSON-LD 1.1 FromRDF §8.4.2 and the rdf:type projection of W3C t0001.
    let named = type_quad(Term::Iri(iri("urn:Class")), GraphName::Default);
    let literal = type_quad(
        Term::Literal(Literal::string("metadata")),
        GraphName::Default,
    );
    let mut writer = JsonLdWriter::new(Vec::new(), options(256));
    writer.write_quad(&named).await.unwrap();
    writer.write_quad(&literal).await.unwrap();
    let output = writer.finish().await.unwrap();
    let expanded: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        expanded,
        serde_json::json!([
            {"@id":"urn:s","@type":["urn:Class"]},
            {"@id":"urn:s",(RDF_TYPE):[{"@value":"metadata"}]}
        ])
    );
}

#[tokio::test]
async fn blank_type_uses_the_same_label_as_its_graph() {
    let blank = BlankNodeId::try_new(iri("urn:private:scope"), "type".to_owned()).unwrap();
    let quad = type_quad(Term::BlankNode(blank.clone()), GraphName::BlankNode(blank));
    let mut writer = JsonLdWriter::new(Vec::new(), options(256));
    writer.write_quad(&quad).await.unwrap();
    let output = writer.finish().await.unwrap();
    let expanded: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let graph = expanded[0]["@id"].as_str().unwrap();
    assert!(graph.starts_with("_:"));
    assert_eq!(
        expanded[0]["@graph"][0]["@type"],
        serde_json::json!([graph])
    );

    let mut reader = JsonLdReader::new(
        output.as_slice(),
        ReadOptions {
            form: InputForm::Streaming,
            processing_mode: rdf_jsonld_codec::ProcessingMode::JsonLd1_1,
            scope: iri("urn:read:scope"),
            base: None,
            max_bytes: 256,
            max_quads: 1,
            json_literals: JsonLiteralForm::Engine,
        },
    )
    .unwrap();
    let decoded = reader.next_quad().await.unwrap().unwrap();
    let GraphName::BlankNode(graph) = decoded.graph() else {
        panic!("expected a blank graph");
    };
    assert_eq!(decoded.triple().predicate().as_str(), RDF_TYPE);
    assert!(matches!(decoded.triple().object(), Term::BlankNode(node) if node == graph));
    assert!(reader.next_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn can_preserve_the_rdf_type_property_explicitly() {
    // rdf:type projection of W3C FromRDF t0019 with useRdfType enabled.
    let mut configuration = options(256);
    configuration.use_rdf_type = true;
    let mut writer = JsonLdWriter::new(Vec::new(), configuration);
    let quad = type_quad(Term::Iri(iri("urn:Class")), GraphName::Default);
    writer.write_quad(&quad).await.unwrap();
    let document: serde_json::Value =
        serde_json::from_slice(&writer.finish().await.unwrap()).unwrap();
    assert_eq!(
        document,
        serde_json::json!([{"@id":"urn:s",(RDF_TYPE):[{"@id":"urn:Class"}]}])
    );
}

#[tokio::test]
async fn writes_empty_named_graphs_and_reuses_the_blank_graph_identity() {
    let mut writer = JsonLdWriter::new(Vec::new(), options(256));
    let blank = GraphName::BlankNode(
        BlankNodeId::try_new(iri("urn:private:scope"), "empty".to_owned()).unwrap(),
    );
    let named = GraphName::Iri(iri("urn:empty"));
    for graph in [GraphName::Default, named, blank.clone()] {
        writer
            .write_dataset_item(&DatasetItem::Graph(graph))
            .await
            .unwrap();
    }
    let quad = Quad::new(triple(Term::Iri(iri("urn:o"))), blank);
    writer
        .write_dataset_item(&DatasetItem::Quad(quad))
        .await
        .unwrap();
    let bytes = writer.finish().await.unwrap();
    assert!(
        !std::str::from_utf8(&bytes)
            .unwrap()
            .contains("urn:private:scope")
    );
    let document: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(document.as_array().unwrap().len(), 3);
    assert_eq!(
        document[0],
        serde_json::json!({"@id":"urn:empty","@graph":[]})
    );
    let blank = document[1]["@id"].as_str().unwrap();
    assert!(blank.starts_with("_:"));
    assert_eq!(document[1]["@graph"], serde_json::json!([]));
    assert_eq!(document[2]["@id"], blank);
    assert_eq!(
        document[2]["@graph"][0]["urn:p"],
        serde_json::json!([{"@id":"urn:o"}])
    );
}

#[tokio::test]
async fn graph_declarations_obey_the_item_byte_cap_and_blank_scope() {
    let item = br#"{"@id":"urn:g","@graph":[]}"#;
    let graph = DatasetItem::Graph(GraphName::Iri(iri("urn:g")));
    let mut short = JsonLdWriter::new(Vec::new(), options(item.len() - 1));
    assert!(matches!(
        short.write_dataset_item(&graph).await,
        Err(EncodeError::ItemLimit { limit }) if limit == item.len() - 1
    ));
    assert_eq!(short.finish().await.unwrap(), b"[]");

    let mut exact = JsonLdWriter::new(Vec::new(), options(item.len()));
    let foreign = BlankNodeId::try_new(iri("urn:foreign"), "g".to_owned()).unwrap();
    assert!(matches!(
        exact
            .write_dataset_item(&DatasetItem::Graph(GraphName::BlankNode(foreign)))
            .await,
        Err(EncodeError::ForeignBlankScope)
    ));
    exact.write_dataset_item(&graph).await.unwrap();
    assert_eq!(&exact.finish().await.unwrap()[1..=item.len()], item);
}

#[tokio::test]
async fn a_blocked_graph_declaration_obeys_backpressure_and_cancellation() {
    let (output, _sink) = duplex(8);
    let mut writer = JsonLdWriter::new(output, options(256));
    let graph = DatasetItem::Graph(GraphName::Iri(iri("urn:g")));
    assert!(
        timeout(Duration::from_millis(10), writer.write_dataset_item(&graph))
            .await
            .is_err()
    );
    assert!(matches!(
        writer
            .write_dataset_item(&DatasetItem::Graph(GraphName::Default))
            .await,
        Err(EncodeError::Interrupted)
    ));
    assert!(matches!(
        writer.finish().await,
        Err(EncodeError::Interrupted)
    ));
}

const XSD_BOOLEAN: &str = "http://www.w3.org/2001/XMLSchema#boolean";
const XSD_INTEGER: &str = "http://www.w3.org/2001/XMLSchema#integer";
const XSD_DECIMAL: &str = "http://www.w3.org/2001/XMLSchema#decimal";
const XSD_DOUBLE: &str = "http://www.w3.org/2001/XMLSchema#double";

fn typed_quad(lexical: &str, datatype: &str) -> Quad {
    let literal = Literal::typed(lexical, iri(datatype)).unwrap();
    Quad::new(triple(Term::Literal(literal)), GraphName::Default)
}

#[tokio::test]
async fn native_type_mode_serializes_the_w3c_boolean_and_number_cases() {
    // W3C FromRDF t0018, json-ld-api fd4f7eb41f679fb73a54923143c473c3a1d06093.
    let mut configuration = options(256);
    configuration.use_native_types = true;
    let mut writer = JsonLdWriter::new(Vec::new(), configuration);
    for (lexical, datatype) in [
        ("true", XSD_BOOLEAN),
        ("false", XSD_BOOLEAN),
        ("1", XSD_INTEGER),
        ("1.1", XSD_DECIMAL),
        ("1.1E-1", XSD_DOUBLE),
        ("+00042", XSD_INTEGER),
        ("9007199254740993", XSD_INTEGER),
    ] {
        writer
            .write_quad(&typed_quad(lexical, datatype))
            .await
            .unwrap();
    }
    let expanded: serde_json::Value =
        serde_json::from_slice(&writer.finish().await.unwrap()).unwrap();
    let values: Vec<_> = expanded
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["urn:p"][0])
        .collect();
    assert_eq!(
        values,
        [
            &serde_json::json!({"@value":true}),
            &serde_json::json!({"@value":false}),
            &serde_json::json!({"@value":1}),
            &serde_json::json!({"@value":"1.1","@type":XSD_DECIMAL}),
            &serde_json::json!({"@value":0.11}),
            &serde_json::json!({"@value":42}),
            &serde_json::json!({"@value":9007199254740992_u64}),
        ]
    );
}

#[tokio::test]
async fn typed_output_preserves_non_native_and_invalid_lexical_forms() {
    let mut configuration = options(256);
    configuration.use_native_types = true;
    let mut writer = JsonLdWriter::new(Vec::new(), configuration);
    let inputs = [
        ("1", XSD_BOOLEAN),
        (" 1 ", XSD_INTEGER),
        ("1e2", XSD_INTEGER),
        ("NaN", XSD_DOUBLE),
        ("1e9999", XSD_DOUBLE),
        ("INF", XSD_DOUBLE),
    ];
    for (lexical, datatype) in inputs {
        writer
            .write_quad(&typed_quad(lexical, datatype))
            .await
            .unwrap();
    }
    let expanded: serde_json::Value =
        serde_json::from_slice(&writer.finish().await.unwrap()).unwrap();
    for (item, (lexical, datatype)) in expanded.as_array().unwrap().iter().zip(inputs) {
        assert_eq!(
            item["urn:p"][0],
            serde_json::json!({"@value":lexical,"@type":datatype})
        );
    }
    let mut default = JsonLdWriter::new(Vec::new(), options(256));
    default
        .write_quad(&typed_quad("true", XSD_BOOLEAN))
        .await
        .unwrap();
    let expanded: serde_json::Value =
        serde_json::from_slice(&default.finish().await.unwrap()).unwrap();
    assert_eq!(
        expanded[0]["urn:p"][0],
        serde_json::json!({"@value":"true","@type":XSD_BOOLEAN})
    );
}

#[tokio::test]
async fn native_lexical_interpretation_obeys_the_byte_budget() {
    let mut configuration = options(64);
    configuration.use_native_types = true;
    let mut writer = JsonLdWriter::new(Vec::new(), configuration);
    let oversized = typed_quad(&"0".repeat(1024), XSD_INTEGER);
    assert!(matches!(
        writer.write_quad(&oversized).await,
        Err(EncodeError::ItemLimit { limit: 64 })
    ));
    assert_eq!(writer.finish().await.unwrap(), b"[]");
}

#[tokio::test]
async fn projects_pinned_i18n_datatypes_without_global_graph_state() {
    let cases: [(&[u8], &[u8]); 2] = [
        (
            include_bytes!("w3c/fromRdf/di05-in.nq"),
            include_bytes!("w3c/fromRdf/di05-out.jsonld"),
        ),
        (
            include_bytes!("w3c/fromRdf/di06-in.nq"),
            include_bytes!("w3c/fromRdf/di06-out.jsonld"),
        ),
    ];
    for (input, expected) in cases {
        let quad = oxttl::NQuadsParser::new()
            .for_slice(input)
            .next()
            .unwrap()
            .unwrap();
        let oxrdf::NamedOrBlankNode::NamedNode(subject) = quad.subject else {
            panic!("named fixture subject")
        };
        let oxrdf::Term::Literal(object) = quad.object else {
            panic!("literal fixture object")
        };
        let quad = Quad::new(
            Triple::new(
                Subject::Iri(iri(subject.as_str())),
                iri(quad.predicate.as_str()),
                Term::Literal(
                    Literal::typed(object.value(), iri(object.datatype().as_str())).unwrap(),
                ),
            ),
            GraphName::Default,
        );
        let mut direction = options(256);
        direction.rdf_direction = Some(RdfDirection::I18nDatatype);
        let mut writer = JsonLdWriter::new(Vec::new(), direction);
        writer.write_quad(&quad).await.unwrap();
        let actual: serde_json::Value =
            serde_json::from_slice(&writer.finish().await.unwrap()).unwrap();
        assert_eq!(
            actual,
            serde_json::from_slice::<serde_json::Value>(expected).unwrap()
        );

        let mut writer = JsonLdWriter::new(Vec::new(), options(256));
        writer.write_quad(&quad).await.unwrap();
        let actual: serde_json::Value =
            serde_json::from_slice(&writer.finish().await.unwrap()).unwrap();
        assert_eq!(
            actual[0]["http://example.org/label"][0]["@type"],
            object.datatype().as_str()
        );
    }
}

#[tokio::test]
async fn a_malformed_i18n_datatype_never_reaches_the_sink() {
    let mut direction = options(256);
    direction.rdf_direction = Some(RdfDirection::I18nDatatype);
    let mut writer = JsonLdWriter::new(Vec::new(), direction);
    for datatype in ["unexpected", "en_up", "1_rtl"] {
        let literal = Literal::typed(
            "bad",
            iri(&format!("https://www.w3.org/ns/i18n#{datatype}")),
        )
        .unwrap();
        let quad = Quad::new(triple(Term::Literal(literal)), GraphName::Default);
        assert!(matches!(
            writer.write_quad(&quad).await,
            Err(EncodeError::InvalidI18nDatatype)
        ));
    }
    assert_eq!(writer.finish().await.unwrap(), b"[]");
}

#[tokio::test]
async fn rejects_unpaired_surrogates_in_json_values_and_object_keys_before_writing() {
    let mut writer = JsonLdWriter::new(Vec::new(), options(256));
    for invalid in [
        r#""\uD800""#,
        r#"{"nested":["\uDC00"]}"#,
        r#"{"\uDBFF":true}"#,
    ] {
        assert!(
            matches!(
                writer.write_quad(&json_quad(invalid)).await,
                Err(EncodeError::InvalidJsonLiteral(_))
            ),
            "{invalid}"
        );
    }
    let lexical = r#"{"\uD834\uDD1E":"\uD83D\uDE80"}"#;
    writer.write_quad(&json_quad(lexical)).await.unwrap();
    let bytes = writer.finish().await.unwrap();
    let output = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(
        output,
        format!(r#"[{{"@id":"urn:s","urn:p":[{{"@type":"@json","@value":{lexical}}}]}}]"#)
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
            json_literals: JsonLiteralForm::Engine,
        },
    )
    .unwrap();
    assert_eq!(
        reader.next_quad().await.unwrap(),
        Some(json_quad(r#"{"𝄞":"🚀"}"#)),
    );
    assert!(reader.next_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn projects_empty_list_objects_without_rewriting_rest_or_type_links() {
    use serde_json::json;

    let nil = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#nil");
    let first = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#first");
    let rest = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#rest");
    let rdf_type = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#type");
    let quads = [
        (iri("ex:s"), first.clone(), GraphName::Default),
        (iri("ex:s"), rest.clone(), GraphName::Default),
        (iri("ex:s"), rdf_type, GraphName::Default),
        (
            iri("ex:s"),
            iri("ex:ordinary"),
            GraphName::Iri(iri("ex:graph")),
        ),
    ]
    .map(|(subject, predicate, graph)| {
        Quad::new(
            Triple::new(Subject::Iri(subject), predicate, Term::Iri(nil.clone())),
            graph,
        )
    });
    let mut writer = JsonLdWriter::new(Vec::new(), options(256));
    for quad in &quads {
        writer.write_quad(quad).await.unwrap();
    }
    let bytes = writer.finish().await.unwrap();
    let output: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let expected: serde_json::Value =
        serde_json::from_slice(include_bytes!("w3c/fromRdf/0026-out.jsonld")).unwrap();
    assert_eq!(output[0], expected[0]);
    assert_eq!(output[1][rest.as_str()], json!([{"@id": nil.as_str()}]));
    assert_eq!(output[2]["@type"], json!([nil.as_str()]));
    assert_eq!(
        output[3],
        json!({"@id":"ex:graph","@graph":[{"@id":"ex:s","ex:ordinary":[{"@list":[]}]}]})
    );

    let mut reader = JsonLdReader::new(
        bytes.as_slice(),
        ReadOptions {
            form: InputForm::Streaming,
            processing_mode: rdf_jsonld_codec::ProcessingMode::JsonLd1_1,
            scope: iri("urn:read:scope"),
            base: None,
            max_bytes: 1024,
            max_quads: quads.len(),
            json_literals: JsonLiteralForm::Engine,
        },
    )
    .unwrap();
    for quad in quads {
        assert_eq!(reader.next_quad().await.unwrap(), Some(quad));
    }
    assert!(reader.next_quad().await.unwrap().is_none());
}
