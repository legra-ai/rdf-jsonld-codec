//! Streaming writer: native types, i18n directions, escaping and empty lists.

use rdf_jsonld_codec::{
    EncodeError, InputForm, JsonLdReader, JsonLdWriter, JsonLiteralForm, RdfDirection, ReadOptions,
};
use rdf_structural_model::{GraphName, Literal, Quad, Subject, Term, Triple};

mod common;

use common::writing::{iri, json_quad, options, triple};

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
        ("1", XSD_BOOLEAN),
        ("0", XSD_BOOLEAN),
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
        ("True", XSD_BOOLEAN),
        ("01", XSD_BOOLEAN),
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
        let quad = common::nquads(input, "urn:fixture:scope").remove(0);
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
            match quad.triple().object() {
                Term::Literal(literal) => literal.metadata().datatype().as_str(),
                _ => panic!("literal fixture object"),
            }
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
            ..ReadOptions::new(iri("urn:unused"))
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
            ..ReadOptions::new(iri("urn:unused"))
        },
    )
    .unwrap();
    for quad in quads {
        assert_eq!(reader.next_quad().await.unwrap(), Some(quad));
    }
    assert!(reader.next_quad().await.unwrap().is_none());
}
