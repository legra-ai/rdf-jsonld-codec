//! Offline ToRDF qualification through the public pull reader.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::num::NonZeroUsize;
use std::path::{Component, Path};
use std::sync::{Arc, Mutex};

use iri_rfc3987::Iri;
use oxrdf::{BlankNode, Dataset, GraphName, Literal, NamedNode, NamedOrBlankNode, Quad, Term};
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DecodeError, DocumentLoader,
    DocumentRequest, InputForm, JsonLdReader, JsonLiteralForm, LoadRefusal, ProcessingMode,
    ReadOptions, RemoteDocument, RequestProfile,
};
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
    let requests = Arc::new(Mutex::new(BTreeSet::new()));
    let resolver = resolver(FixtureLoader::new(manifest_base, Arc::clone(&requests)));

    for entry in entries {
        let id = string(entry, "@id");
        assert!(ids.insert(id), "duplicate case {id}");
        let outcome = qualify(entry, manifest_base, &resolver).await;
        writeln!(report, "{id}\t{outcome}").unwrap();
    }

    let baseline = std::fs::read_to_string(Path::new(FIXTURES).join("to-rdf.tsv")).unwrap();
    if report != baseline {
        println!("BEGIN ToRDF\n{report}END ToRDF");
    }
    assert!(report == baseline, "ToRDF qualification changed");
    let expected_requests: BTreeSet<_> = REMOTE_DOCUMENTS
        .iter()
        .map(|path| format!("{manifest_base}{path}"))
        .chain(["tag:non-dereferencable-iri".to_owned()])
        // The engine requests the JSON-LD 1.0 `@import` of tso01 before
        // rejecting the entry; the loader refuses it and the case passes.
        .chain([format!("{manifest_base}toRdf/so01-in.jsonld")])
        .collect();
    assert_eq!(*requests.lock().unwrap(), expected_requests);
}

async fn qualify(
    entry: &Value,
    manifest_base: &str,
    resolver: &ContextResolver<FixtureLoader>,
) -> String {
    let input = string(entry, "input");
    let document = fixture(input);
    let mut reasons = Vec::new();
    let mut processing_mode = ProcessingMode::JsonLd1_1;
    let mut json_literals = JsonLiteralForm::Engine;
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
                "useJCS" => {
                    if value.as_bool().unwrap() {
                        json_literals = JsonLiteralForm::Jcs;
                    }
                }
                "produceGeneralizedRdf" => {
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
    let result = decode(&document, base, processing_mode, json_literals, resolver).await;
    match (result, expected) {
        (Err(DecodeError::RemoteContext(_)), _) => "unsupported-remote-context".into(),
        (Err(DecodeError::UnsupportedTerm), _) => "unsupported-rdf-term".into(),
        (Err(DecodeError::ContextLoad { .. }), None)
            if string(entry, "expectErrorCode") == "loading remote context failed" =>
        {
            "pass".into()
        }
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
    json_literals: JsonLiteralForm,
    resolver: &ContextResolver<FixtureLoader>,
) -> Result<Dataset, DecodeError> {
    let options = ReadOptions {
        form: InputForm::General,
        processing_mode,
        scope: Iri::parse_owned("urn:w3c:tordf".into()).unwrap(),
        base: Some(Iri::parse_owned(base).unwrap()),
        max_bytes: LIMIT,
        max_quads: LIMIT,
        json_literals,
    };
    let mut reader = JsonLdReader::with_resolver(bytes, options, resolver.clone())?;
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
async fn explicitly_selecting_jsonld_1_0_keeps_the_engine_outcomes() {
    let manifest: Value = serde_json::from_str(include_str!("w3c/toRdf-manifest.jsonld")).unwrap();
    let base = string(&manifest, "baseIri");
    let resolver = resolver(FixtureLoader::new(base, Arc::default()));
    for (id, outcome) in [
        ("#te115", "unexpected-accept"),
        ("#te116", "unexpected-accept"),
        ("#ter02", "wrong-error:context overflow"),
        ("#ter03", "wrong-error:context overflow"),
    ] {
        let mut entry = manifest["sequence"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| string(entry, "@id") == id)
            .unwrap()
            .clone();
        entry["option"]["processingMode"] = Value::String("json-ld-1.0".into());
        assert_eq!(qualify(&entry, base, &resolver).await, outcome, "{id}");
    }
}

/// Context fixtures the pinned remote-context cases request, byte for byte.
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

/// Offline loader: serves the pinned context fixtures under the manifest
/// base and refuses every other IRI. It records each request it receives.
struct FixtureLoader {
    documents: BTreeMap<String, Vec<u8>>,
    requests: Arc<Mutex<BTreeSet<String>>>,
}

impl FixtureLoader {
    fn new(manifest_base: &str, requests: Arc<Mutex<BTreeSet<String>>>) -> Self {
        let documents = REMOTE_DOCUMENTS
            .iter()
            .map(|path| (format!("{manifest_base}{path}"), fixture(path)))
            .collect();
        Self {
            documents,
            requests,
        }
    }
}

impl DocumentLoader for FixtureLoader {
    type Body = std::io::Cursor<Vec<u8>>;

    async fn load(
        &self,
        request: &DocumentRequest,
    ) -> Result<RemoteDocument<Self::Body>, LoadRefusal> {
        assert_eq!(request.profile(), RequestProfile::Context);
        let url = request.url().as_str();
        self.requests.lock().unwrap().insert(url.to_owned());
        let document = self
            .documents
            .get(url)
            .ok_or_else(|| LoadRefusal::new("offline fixture loader refused the IRI"))?;
        Ok(RemoteDocument::new(
            request.url().clone(),
            std::io::Cursor::new(document.clone()),
        ))
    }
}

fn resolver(loader: FixtureLoader) -> ContextResolver<FixtureLoader> {
    let size = |value| NonZeroUsize::new(value).unwrap();
    ContextResolver::new(
        loader,
        ContextLimits::new(size(64 * 1024), size(64)),
        ContextCacheLimits::new(size(32), size(1024 * 1024)),
    )
}
