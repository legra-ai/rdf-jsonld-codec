//! Pinned W3C coverage for the streaming writer's bounded node and graph projections.

use std::{collections::BTreeSet, path::Path};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{EncodeError, JsonLdWriter, RdfDirection, WriteOptions};
use rdf_structural_model::{GraphName, LanguageTag, Literal, Quad, Subject, Term, Triple};
use serde_json::Value;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/w3c");
const SELECTED: &[&str] = &[
    "#t0001", "#t0002", "#t0007", "#t0018", "#t0019", "#t0023", "#t0024", "#t0025", "#t0026",
    "#t0027", "#t0028", "#tdi01", "#tdi02", "#tdi05", "#tdi06", "#tjs01", "#tjs02", "#tjs03",
    "#tjs04", "#tjs05", "#tjs06", "#tjs07", "#tjs08", "#tjs09", "#tjs10", "#tjs11",
];

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    let file = name.strip_prefix("fromRdf/").unwrap();
    assert!(
        !file.is_empty()
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-.".contains(&b))
    );
    std::fs::read(Path::new(FIXTURES).join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn configuration(entry: &Value) -> WriteOptions {
    let mut options = WriteOptions {
        scope: iri("urn:w3c:fromrdf"),
        max_item_bytes: 4096,
        use_rdf_type: false,
        use_native_types: false,
        rdf_direction: None,
    };
    if let Some(option) = entry.get("option") {
        for (name, value) in option.as_object().unwrap() {
            match name.as_str() {
                "useNativeTypes" => options.use_native_types = value.as_bool().unwrap(),
                "useRdfType" => options.use_rdf_type = value.as_bool().unwrap(),
                "rdfDirection" => {
                    assert_eq!(value, "i18n-datatype");
                    options.rdf_direction = Some(RdfDirection::I18nDatatype);
                }
                "specVersion" => assert_eq!(value, "json-ld-1.1"),
                "normative" => assert!(value.is_boolean()),
                _ => panic!("unexpected option {name}"),
            }
        }
    }
    options
}

async fn write_projection(entry: &Value) -> Result<Value, EncodeError> {
    let input = fixture(entry["input"].as_str().unwrap());
    let mut writer = JsonLdWriter::new(Vec::new(), configuration(entry));
    for quad in oxttl::NQuadsParser::new().for_slice(&input) {
        let quad = quad.unwrap();
        let oxrdf::NamedOrBlankNode::NamedNode(subject) = quad.subject else {
            panic!("projection fixture must have an IRI subject");
        };
        let graph = match quad.graph_name {
            oxrdf::GraphName::DefaultGraph => GraphName::Default,
            oxrdf::GraphName::NamedNode(graph) => GraphName::Iri(iri(graph.as_str())),
            _ => panic!("projection fixture graph must be the default graph or have an IRI"),
        };
        let object = match quad.object {
            oxrdf::Term::NamedNode(node) => Term::Iri(iri(node.as_str())),
            oxrdf::Term::Literal(value) => {
                assert!(value.direction().is_none());
                let value = if let Some(tag) = value.language() {
                    Literal::language_tagged(
                        value.value(),
                        LanguageTag::try_new(tag.to_owned()).unwrap(),
                    )
                } else {
                    Literal::typed(value.value(), iri(value.datatype().as_str())).unwrap()
                };
                Term::Literal(value)
            }
            _ => panic!("projection fixture object must be an IRI or a literal"),
        };
        writer
            .write_quad(&Quad::new(
                Triple::new(
                    Subject::Iri(iri(subject.as_str())),
                    iri(quad.predicate.as_str()),
                    object,
                ),
                graph,
            ))
            .await?;
    }
    Ok(serde_json::from_slice(&writer.finish().await?).unwrap())
}

type Projection = (Option<String>, String, String, String);

fn projection(document: &Value) -> Vec<Projection> {
    let mut records = Vec::new();
    project_nodes(document, None, &mut records);
    records.sort_unstable();
    records
}

fn project_nodes(nodes: &Value, graph: Option<&str>, records: &mut Vec<Projection>) {
    for node in nodes.as_array().unwrap() {
        let id = node["@id"].as_str().unwrap();
        assert!(node.as_object().unwrap().len() > 1);
        for (predicate, values) in node.as_object().unwrap() {
            match predicate.as_str() {
                "@id" => continue,
                "@graph" => {
                    assert!(graph.is_none());
                    assert!(!values.as_array().unwrap().is_empty());
                    project_nodes(values, Some(id), records);
                    continue;
                }
                "@type" => {}
                predicate => assert!(!predicate.starts_with('@')),
            }
            for value in values.as_array().unwrap() {
                if predicate == "@type" {
                    assert!(value.is_string());
                } else if let Some(list) = value.get("@list") {
                    assert!(list.as_array().unwrap().is_empty());
                } else {
                    assert!(value.get("@value").is_some() || value["@id"].is_string());
                }
                records.push((
                    graph.map(str::to_owned),
                    id.to_owned(),
                    predicate.to_owned(),
                    value.to_string(),
                ));
            }
        }
    }
}

#[tokio::test]
async fn qualifies_pinned_bounded_projections() {
    let manifest: Value =
        serde_json::from_str(include_str!("w3c/fromRdf-manifest.jsonld")).unwrap();
    let entries = manifest["sequence"].as_array().unwrap();
    assert_eq!(entries.len(), 54);
    let ids = SELECTED.iter().copied().collect::<BTreeSet<_>>();
    let mut checked = BTreeSet::new();
    let mut differences = Vec::new();
    for entry in entries {
        let id = entry["@id"].as_str().unwrap();
        if !ids.contains(id) {
            continue;
        }
        assert!(checked.insert(id));
        assert!(
            entry["@type"]
                .as_array()
                .unwrap()
                .iter()
                .any(|kind| kind == "jld:FromRDFTest")
        );
        let written = write_projection(entry).await;
        if let Some(code) = entry.get("expectErrorCode") {
            assert_eq!(code, "invalid JSON literal", "{id}");
            assert!(
                matches!(written, Err(EncodeError::InvalidJsonLiteral(_))),
                "{id}"
            );
            continue;
        }
        let expected: Value =
            serde_json::from_slice(&fixture(entry["expect"].as_str().unwrap())).unwrap();
        let expected = projection(&expected);
        let actual = projection(&written.unwrap());
        assert_eq!(actual.len(), expected.len(), "{id}");
        if actual != expected {
            let missing: Vec<_> = expected
                .iter()
                .filter(|value| !actual.contains(value))
                .cloned()
                .collect();
            let extra: Vec<_> = actual
                .iter()
                .filter(|value| !expected.contains(value))
                .cloned()
                .collect();
            differences.push((id, missing, extra));
        }
    }
    assert_eq!(checked, ids);
    // The fixture maps the lexical forms "0" and "1" to native booleans.
    // JSON-LD 1.1 API §8.5.2.2.4.2 explicitly keeps those forms typed.
    let boolean_number = |json: Value| {
        (
            None,
            "http://example.com/boolean-number".to_owned(),
            "http://example.com/example".to_owned(),
            json.to_string(),
        )
    };
    let typed_boolean = |value| {
        boolean_number(serde_json::json!({
            "@type":"http://www.w3.org/2001/XMLSchema#boolean",
            "@value": value
        }))
    };
    assert_eq!(
        differences,
        vec![(
            "#t0027",
            vec![
                boolean_number(serde_json::json!({"@value": false})),
                boolean_number(serde_json::json!({"@value": true})),
            ],
            vec![typed_boolean("0"), typed_boolean("1")],
        )],
    );
}
