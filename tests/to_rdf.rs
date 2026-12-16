//! Offline ToRDF qualification through the public pull reader.

use std::fmt::Write;
use std::path::{Component, Path};

use iri_rfc3987::Iri;
use oxrdf::{BlankNode, Dataset, GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term};
use rdf_jsonld_codec::{DecodeError, InputForm, JsonLdReader, ProcessingMode, ReadOptions};
use rdf_structural_model as model;
use serde_json::Value;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/w3c");
const LIMIT: usize = 8 * 1024 * 1024;

#[tokio::test]
async fn qualifies_the_pinned_to_rdf_batch() {
    let manifest: Value = serde_json::from_str(include_str!("w3c/toRdf-manifest.jsonld")).unwrap();
    let entries = manifest["sequence"].as_array().unwrap();
    assert_eq!(entries.len(), 468);
    let manifest_base = string(&manifest, "baseIri");
    let mut report = String::new();
    let mut ids = std::collections::HashSet::new();

    for entry in entries {
        let id = string(entry, "@id");
        assert!(ids.insert(id), "duplicate case {id}");
        let outcome = qualify(entry, manifest_base).await;
        writeln!(report, "{id}\t{outcome}").unwrap();
    }

    let baseline = std::fs::read_to_string(Path::new(FIXTURES).join("to-rdf.tsv")).unwrap();
    if report != baseline {
        println!("BEGIN ToRDF\n{report}END ToRDF");
    }
    assert!(report == baseline, "ToRDF qualification changed");
}

async fn qualify(entry: &Value, manifest_base: &str) -> String {
    let input = string(entry, "input");
    let document = fixture(input);
    let mut reasons = Vec::new();
    let mut processing_mode = ProcessingMode::JsonLd1_1;
    let mut base = format!("{manifest_base}{input}");
    if let Some(options) = entry.get("option") {
        for (name, value) in options.as_object().unwrap() {
            match name.as_str() {
                "base" => base = value.as_str().unwrap().to_owned(),
                "processingMode" => {
                    processing_mode = match value.as_str().unwrap() {
                        "json-ld-1.0" => ProcessingMode::JsonLd1_0,
                        "json-ld-1.1" => ProcessingMode::JsonLd1_1,
                        mode => panic!("unrecognized processing mode {mode}"),
                    };
                }
                "specVersion" => assert!(matches!(
                    value.as_str(),
                    Some("json-ld-1.0" | "json-ld-1.1")
                )),
                "normative" => assert!(value.is_boolean()),
                "produceGeneralizedRdf" | "useJCS" => {
                    if value.as_bool().unwrap() {
                        reasons.push(name.as_str());
                    }
                }
                "rdfDirection" | "expandContext" => reasons.push(name.as_str()),
                _ => panic!("unclassified manifest option {name}"),
            }
        }
    }
    let types = entry["@type"].as_array().unwrap();
    assert!(types.iter().any(|kind| kind == "jld:ToRDFTest"));
    let case_type = types
        .iter()
        .filter_map(Value::as_str)
        .find(|kind| *kind != "jld:ToRDFTest")
        .unwrap();
    if !reasons.is_empty() {
        if case_type == "jld:PositiveEvaluationTest" {
            fixture(string(entry, "expect"));
        }
        return format!("unsupported-option:{}", reasons.join(","));
    }
    let expected = match case_type {
        "jld:PositiveEvaluationTest" => {
            let bytes = fixture(string(entry, "expect"));
            Some(
                oxttl::NQuadsParser::new()
                    .for_slice(&bytes)
                    .collect::<Result<Dataset, _>>()
                    .unwrap(),
            )
        }
        "jld:NegativeEvaluationTest" => {
            string(entry, "expectErrorCode");
            None
        }
        "jld:PositiveSyntaxTest" => None,
        _ => panic!("unclassified manifest case type {case_type}"),
    };
    let result = decode(&document, base, processing_mode).await;
    match (result, expected) {
        (Err(DecodeError::RemoteContext(_)), _) => "unsupported-remote-context".into(),
        (Err(DecodeError::UnsupportedTerm), _) => "unsupported-rdf-term".into(),
        (Err(DecodeError::Syntax(error)), None) if case_type == "jld:NegativeEvaluationTest" => {
            let received = error
                .code()
                .map_or_else(|| "no-code".into(), |code| code.to_string());
            if received == string(entry, "expectErrorCode") {
                "pass".into()
            } else {
                format!("wrong-error:{received}")
            }
        }
        (Err(DecodeError::Syntax(error)), _) => {
            format!(
                "unexpected-syntax:{}",
                error
                    .code()
                    .map_or_else(|| "no-code".into(), |code| code.to_string())
            )
        }
        (Err(DecodeError::Model), _) => "model-failure".into(),
        (Err(error), _) => panic!(
            "infrastructure or resource failure at {}: {error}",
            string(entry, "@id")
        ),
        (Ok(_), None) if case_type == "jld:NegativeEvaluationTest" => "unexpected-accept".into(),
        (Ok(_), None) => "pass".into(),
        (Ok(mut actual), Some(mut expected)) => {
            let algorithm = oxrdf::dataset::CanonicalizationAlgorithm::Unstable;
            actual.canonicalize(algorithm);
            expected.canonicalize(algorithm);
            if actual == expected {
                "pass".into()
            } else {
                "dataset-mismatch".into()
            }
        }
    }
}

fn fixture(name: &str) -> Vec<u8> {
    let path = Path::new(name);
    assert!(
        path.components()
            .all(|part| matches!(part, Component::Normal(_)))
    );
    std::fs::read(Path::new(FIXTURES).join(path)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key]
        .as_str()
        .unwrap_or_else(|| panic!("missing or nonstring manifest member {key}"))
}

async fn decode(
    bytes: &[u8],
    base: String,
    processing_mode: ProcessingMode,
) -> Result<Dataset, DecodeError> {
    let options = ReadOptions {
        form: InputForm::General,
        processing_mode,
        scope: Iri::parse_owned("urn:w3c:tordf".into()).unwrap(),
        base: Some(Iri::parse_owned(base).unwrap()),
        max_bytes: LIMIT,
        max_quads: LIMIT,
    };
    let mut reader = JsonLdReader::new(bytes, options)?;
    let mut dataset = Dataset::new();
    while let Some(quad) = reader.next_quad().await? {
        dataset.insert(&as_oxrdf(&quad));
    }
    Ok(dataset)
}

fn as_oxrdf(quad: &model::Quad) -> Quad {
    let triple = quad.triple();
    let name = |iri: &Iri<String>| NamedNode::new(iri.as_str()).unwrap();
    let blank = |node: &model::BlankNodeId| {
        assert_eq!(node.scope().as_str(), "urn:w3c:tordf");
        BlankNode::new(node.label()).unwrap()
    };
    let subject = match triple.subject() {
        model::Subject::Iri(iri) => NamedOrBlankNode::NamedNode(name(iri)),
        model::Subject::BlankNode(node) => NamedOrBlankNode::BlankNode(blank(node)),
        model::Subject::Extension(never) => match *never {},
    };
    let object = match triple.object() {
        model::Term::Iri(iri) => Term::NamedNode(name(iri)),
        model::Term::BlankNode(node) => Term::BlankNode(blank(node)),
        model::Term::Literal(literal) => Term::Literal(match literal.metadata().facets() {
            model::LiteralFacets::None => {
                Literal::new_typed_literal(literal.lexical(), name(literal.metadata().datatype()))
            }
            model::LiteralFacets::Language(language) => {
                Literal::new_language_tagged_literal(literal.lexical(), language.as_str()).unwrap()
            }
            model::LiteralFacets::Directional { .. } => {
                panic!("reader returned an RDF 1.2 literal")
            }
        }),
        model::Term::Triple(_) => panic!("reader returned an RDF 1.2 triple term"),
        model::Term::Extension(never) => match *never {},
    };
    let graph_name = match quad.graph() {
        model::GraphName::Default => GraphName::DefaultGraph,
        model::GraphName::Iri(iri) => GraphName::NamedNode(name(iri)),
        model::GraphName::BlankNode(node) => GraphName::BlankNode(blank(node)),
        model::GraphName::Extension(never) => match *never {},
    };
    Quad::new(subject, name(triple.predicate()), object, graph_name)
}

#[tokio::test]
async fn explicitly_selecting_jsonld_1_0_still_exposes_invalid_vocab_acceptance() {
    let manifest: Value = serde_json::from_str(include_str!("w3c/toRdf-manifest.jsonld")).unwrap();
    let base = string(&manifest, "baseIri");
    for id in ["#te115", "#te116"] {
        let mut entry = manifest["sequence"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| string(entry, "@id") == id)
            .unwrap()
            .clone();
        entry["option"]["processingMode"] = Value::String("json-ld-1.0".into());
        assert_eq!(qualify(&entry, base).await, "unexpected-accept", "{id}");
    }
}

const REMOTE_CONTROLS: &[&str] = &[
    "#tc031", "#tc034", "#te126", "#te127", "#te128", "#ter02", "#ter03", "#ter04", "#ter05",
    "#tso03", "#tso05", "#tso06", "#tso07", "#tso08", "#tso09", "#tso10", "#tso11", "#tso12",
    "#tso13",
];

const REMOTE_DOCUMENTS: &[&str] = &[
    "toRdf/c031-context.jsonld",
    "toRdf/c031/c031-context.jsonld",
    "toRdf/c034-context.jsonld",
    "toRdf/e126-context.jsonld",
    "toRdf/e127-context-1.jsonld",
    "toRdf/e127-context-2.jsonld",
    "toRdf/e128-context-1.jsonld",
    "toRdf/e128-context-2.jsonld",
    "toRdf/e128-context-3.jsonld",
    "toRdf/er02-in.jsonld",
    "toRdf/er03-in.jsonld",
    "toRdf/er05-in.jsonld",
    "toRdf/so03-in.jsonld",
    "toRdf/so05-context.jsonld",
    "toRdf/so06-context.jsonld",
    "toRdf/so07-context.jsonld",
    "toRdf/so08-context.jsonld",
    "toRdf/so09-context.jsonld",
    "toRdf/so10-context.jsonld",
    "toRdf/so12-in.jsonld",
    "toRdf/so13-context.jsonld",
];

fn blocking_remote_control(
    bytes: &[u8],
    base: String,
    mode: oxjsonld::JsonLdProcessingMode,
    documents: std::sync::Arc<std::collections::BTreeMap<String, Vec<u8>>>,
) -> (
    Result<Dataset, oxjsonld::JsonLdParseError>,
    std::collections::BTreeSet<String>,
) {
    use oxjsonld::{JsonLdParser, JsonLdRemoteDocument};
    use std::{
        collections::BTreeSet,
        io,
        sync::{Arc, Mutex},
    };

    let requests = Arc::new(Mutex::new(BTreeSet::new()));
    let seen = Arc::clone(&requests);
    // Diagnostic control only: the public Tokio reader has no loader.
    let result = JsonLdParser::new()
        .with_base_iri(base)
        .unwrap()
        .with_processing_mode(mode)
        .for_reader(bytes)
        .with_load_document_callback(move |url, _| {
            seen.lock().unwrap().insert(url.to_owned());
            documents
                .get(url)
                .cloned()
                .map(|document| JsonLdRemoteDocument {
                    document,
                    document_url: url.to_owned(),
                })
                .ok_or_else(|| io::Error::other("offline fixture loader refused URL").into())
        })
        .collect::<Result<Dataset, _>>();
    let seen = Arc::try_unwrap(requests).unwrap().into_inner().unwrap();
    (result, seen)
}

#[test]
fn qualifies_remote_context_fixtures_with_the_blocking_backend_loader() {
    use oxjsonld::{JsonLdParseError, JsonLdProcessingMode};
    use std::{
        collections::{BTreeMap, BTreeSet},
        sync::Arc,
    };

    let manifest: Value = serde_json::from_str(include_str!("w3c/toRdf-manifest.jsonld")).unwrap();
    let base = string(&manifest, "baseIri");
    let documents = Arc::new(
        REMOTE_DOCUMENTS
            .iter()
            .map(|path| (format!("{base}{path}"), fixture(path)))
            .collect::<BTreeMap<_, _>>(),
    );
    let mut report = BTreeMap::new();
    let mut observed_requests = BTreeSet::new();
    for entry in manifest["sequence"].as_array().unwrap() {
        let id = string(entry, "@id");
        if !REMOTE_CONTROLS.contains(&id) {
            continue;
        }
        let input = string(entry, "input");
        let bytes = fixture(input);
        assert!(entry["option"].get("processingMode").is_none());
        let (actual, requests) = blocking_remote_control(
            &bytes,
            format!("{base}{input}"),
            JsonLdProcessingMode::JsonLd1_1,
            Arc::clone(&documents),
        );
        observed_requests.extend(requests);
        let outcome = if let Some(expected) = entry.get("expectErrorCode") {
            match actual {
                Err(JsonLdParseError::Syntax(error)) => {
                    let code = error.code().unwrap().to_string();
                    if code == expected.as_str().unwrap() {
                        "pass".to_owned()
                    } else {
                        format!("wrong-error:{code}")
                    }
                }
                Err(error) => panic!("test-only loader infrastructure error {id}: {error}"),
                Ok(_) => "unexpected-accept".to_owned(),
            }
        } else {
            let expected = fixture(string(entry, "expect"));
            let mut expected = oxttl::NQuadsParser::new()
                .for_slice(&expected)
                .collect::<Result<Dataset, _>>()
                .unwrap();
            match actual {
                Ok(mut actual) => {
                    let method = oxrdf::dataset::CanonicalizationAlgorithm::Unstable;
                    actual.canonicalize(method);
                    expected.canonicalize(method);
                    if actual == expected {
                        "pass".to_owned()
                    } else {
                        "dataset-mismatch".to_owned()
                    }
                }
                Err(error) => format!("unexpected-error:{error}"),
            }
        };
        assert!(report.insert(id, outcome).is_none());
    }
    assert_eq!(report.len(), REMOTE_CONTROLS.len());
    let residual: BTreeMap<_, _> = report
        .into_iter()
        .filter(|(_, outcome)| outcome != "pass")
        .collect();
    let expected_requests: BTreeSet<_> = documents
        .keys()
        .cloned()
        .chain(["tag:non-dereferencable-iri".to_owned()])
        .collect();
    assert_eq!(observed_requests, expected_requests);
    assert_eq!(
        residual,
        BTreeMap::from([
            ("#ter02", "wrong-error:context overflow".to_owned()),
            ("#ter03", "wrong-error:context overflow".to_owned()),
        ]),
    );

    for case in ["er02", "er03"] {
        let file = format!("toRdf/{case}-in.jsonld");
        let (legacy, _) = blocking_remote_control(
            &fixture(&file),
            format!("{base}{file}"),
            JsonLdProcessingMode::JsonLd1_0,
            Arc::clone(&documents),
        );
        let Err(JsonLdParseError::Syntax(error)) = legacy else {
            panic!("expected a JSON-LD 1.0 syntax error for {case}");
        };
        assert!(matches!(
            error.code(),
            Some(oxjsonld::JsonLdErrorCode::ContextOverflow)
        ));
    }
}

#[test]
fn the_blocking_backend_resolves_context_links_against_the_final_document_url() {
    use oxjsonld::{JsonLdParser, JsonLdProfile, JsonLdRemoteDocument};

    let input = br#"{"@context":"https://request.example/context","@id":"urn:s","label":"name"}"#;
    let quads = JsonLdParser::new()
        .for_reader(input.as_slice())
        .with_load_document_callback(|url, options| {
            assert!(options.request_profile.contains(JsonLdProfile::Context));
            let (resolved, document) = match url {
                "https://request.example/context" => (
                    "https://final.example/directory/context.jsonld",
                    br#"{"@context":"terms.jsonld"}"#.as_slice(),
                ),
                "https://final.example/directory/terms.jsonld" => (
                    url,
                    br#"{"@context":{"label":"urn:vocabulary:label"}}"#.as_slice(),
                ),
                _ => panic!("unexpected offline loader request {url}"),
            };
            Ok(JsonLdRemoteDocument {
                document: document.to_vec(),
                document_url: resolved.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(quads.len(), 1);
    assert_eq!(quads[0].predicate.as_str(), "urn:vocabulary:label");
}

#[test]
fn sequential_contexts_in_the_blocking_backend_survive_the_active_recursion_limit() {
    use oxjsonld::{JsonLdParser, JsonLdRemoteDocument};
    use std::sync::{Arc, Mutex};

    let nodes: Vec<_> = (0..32)
        .chain([0])
        .enumerate()
        .map(|(node, context)| {
            serde_json::json!({
                "@context": format!("https://context.example/{context}"),
                "@id": format!("urn:subject:{node}"),
                "label": "name",
            })
        })
        .collect();
    let input = serde_json::to_vec(&nodes).unwrap();
    let loads = Arc::new(Mutex::new(Vec::new()));
    let observed = Arc::clone(&loads);
    let quads = JsonLdParser::new()
        .for_reader(input.as_slice())
        .with_load_document_callback(move |url, _| {
            observed.lock().unwrap().push(url.to_owned());
            Ok(JsonLdRemoteDocument {
                document: br#"{"@context":{"label":"urn:vocabulary:label"}}"#.to_vec(),
                document_url: url.to_owned(),
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(quads.len(), 33);
    assert_eq!(
        *loads.lock().unwrap(),
        (0..32)
            .map(|index| format!("https://context.example/{index}"))
            .collect::<Vec<_>>(),
    );
}
