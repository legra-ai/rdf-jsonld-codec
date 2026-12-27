//! Offline ToRDF qualification through the public pull reader.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::num::NonZeroUsize;
use std::path::{Component, Path};
use std::sync::{Arc, Mutex};

use common::Dataset;
use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    ContextCacheLimits, ContextLimits, ContextResolver, DataLoss, DecodeError, DocumentLoader,
    DocumentRequest, ExpandContext, InputForm, IntegerForm, JsonLdReader, JsonLiteralForm,
    LoadRefusal, ProcessingMode, RdfDirection, ReadLimits, ReadOptions, RemoteDocument,
    RequestProfile,
};
use serde_json::Value;

mod common;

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
        .collect();
    assert_eq!(*requests.lock().unwrap(), expected_requests);
}

/// Per-case reader configuration taken from the manifest options.
struct CaseOptions {
    base: String,
    processing_mode: Option<ProcessingMode>,
    spec_version: Option<ProcessingMode>,
    json_literals: JsonLiteralForm,
    rdf_direction: Option<RdfDirection>,
    expand_context: Option<ExpandContext>,
    generalized: bool,
}

impl CaseOptions {
    fn new(entry: &Value, manifest_base: &str) -> Self {
        let mode = |value: &Value| match value.as_str().unwrap() {
            "json-ld-1.0" => ProcessingMode::JsonLd1_0,
            "json-ld-1.1" => ProcessingMode::JsonLd1_1,
            mode => panic!("unrecognized processing mode {mode}"),
        };
        let mut options = Self {
            base: format!("{manifest_base}{}", string(entry, "input")),
            processing_mode: None,
            spec_version: None,
            json_literals: JsonLiteralForm::Engine,
            rdf_direction: None,
            expand_context: None,
            generalized: false,
        };
        let Some(entries) = entry.get("option") else {
            return options;
        };
        for (name, value) in entries.as_object().unwrap() {
            match name.as_str() {
                "base" => options.base = value.as_str().unwrap().to_owned(),
                "processingMode" => options.processing_mode = Some(mode(value)),
                "specVersion" => options.spec_version = Some(mode(value)),
                "normative" => assert!(value.is_boolean()),
                "useJCS" => {
                    if value.as_bool().unwrap() {
                        options.json_literals = JsonLiteralForm::Jcs;
                    }
                }
                "produceGeneralizedRdf" => options.generalized = value.as_bool().unwrap(),
                "rdfDirection" => {
                    options.rdf_direction = Some(match value.as_str().unwrap() {
                        "i18n-datatype" => RdfDirection::I18nDatatype,
                        "compound-literal" => RdfDirection::CompoundLiteral,
                        other => panic!("unrecognized rdfDirection {other}"),
                    });
                }
                "expandContext" => {
                    let iri = format!("{manifest_base}{}", value.as_str().unwrap());
                    options.expand_context =
                        Some(ExpandContext::Iri(Iri::parse_owned(iri).unwrap()));
                }
                _ => panic!("unclassified manifest option {name}"),
            }
        }
        options
    }

    /// The suite's default mode is JSON-LD 1.1. A case written for the
    /// JSON-LD 1.0 specification applies to a processor in 1.0 mode.
    fn mode(&self) -> ProcessingMode {
        self.processing_mode
            .or(self.spec_version)
            .unwrap_or(ProcessingMode::JsonLd1_1)
    }
}

async fn qualify(
    entry: &Value,
    manifest_base: &str,
    resolver: &ContextResolver<FixtureLoader>,
) -> String {
    let document = fixture(string(entry, "input"));
    let options = CaseOptions::new(entry, manifest_base);
    let types = entry["@type"].as_array().unwrap();
    assert!(types.iter().any(|kind| kind == "jld:ToRDFTest"));
    let case_type = types
        .iter()
        .filter_map(Value::as_str)
        .find(|kind| *kind != "jld:ToRDFTest")
        .unwrap();
    let expected = match case_type {
        "jld:PositiveEvaluationTest" => {
            Some(Dataset::parse_nquads(&fixture(string(entry, "expect"))))
        }
        "jld:NegativeEvaluationTest" => {
            string(entry, "expectErrorCode");
            None
        }
        "jld:PositiveSyntaxTest" => None,
        _ => panic!("unclassified manifest case type {case_type}"),
    };
    let result = decode(&document, &options, resolver).await;
    match (result, expected) {
        (Err(DecodeError::ContextLoad { .. } | DecodeError::RemoteContext(_)), None)
            if string(entry, "expectErrorCode") == "loading remote context failed" =>
        {
            "pass".into()
        }
        (Err(DecodeError::Syntax(error)), None) if case_type == "jld:NegativeEvaluationTest" => {
            let received = error.code().as_str();
            if received == string(entry, "expectErrorCode") {
                "pass".into()
            } else {
                format!("wrong-error:{received}")
            }
        }
        (Err(DecodeError::Syntax(error)), _) => format!("unexpected-error:{}", error.code()),
        (Err(error), _) => format!("failure:{error}"),
        (Ok(_), None) if case_type == "jld:NegativeEvaluationTest" => "unexpected-accept".into(),
        (Ok(_), None) => "pass".into(),
        (Ok(actual), Some(expected)) => {
            if actual.isomorphic(&expected) {
                "pass".into()
            } else {
                if std::env::var("TORDF_TRACE").as_deref() == Ok(string(entry, "@id")) {
                    for extra in actual.0.difference(&expected.0) {
                        println!("+ {extra:?}");
                    }
                    for missing in expected.0.difference(&actual.0) {
                        println!("- {missing:?}");
                    }
                }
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
    case: &CaseOptions,
    resolver: &ContextResolver<FixtureLoader>,
) -> Result<Dataset, DecodeError> {
    let options = ReadOptions {
        form: InputForm::General,
        processing_mode: case.mode(),
        scope: Iri::parse_owned("urn:w3c:tordf".into()).unwrap(),
        base: Some(Iri::parse_owned(case.base.clone()).unwrap()),
        max_bytes: LIMIT,
        max_quads: LIMIT,
        json_literals: case.json_literals,
        integers: IntegerForm::Double,
        rdf_direction: case.rdf_direction,
        expand_context: case.expand_context.clone(),
        produce_generalized_rdf: case.generalized,
        triple_terms: false,
        expanded_term_prefixes: false,
        rdflib_scoped_contexts: false,
        ignore_null_datatypes: false,
        data_loss: DataLoss::Allow,
        ignored_indexes: false,
        ignore_invalid_terms: false,
        limits: ReadLimits::default(),
    };
    let mut reader = JsonLdReader::with_resolver(bytes, options, resolver.clone())?;
    let mut dataset = Dataset::default();
    while let Some(quad) = reader.next_generalized_quad().await? {
        dataset.insert_generalized(&quad);
    }
    Ok(dataset)
}

/// Context fixtures the pinned remote-context cases request, byte for byte.
const REMOTE_DOCUMENTS: &[&str] = &[
    "toRdf/c031-context.jsonld",
    "toRdf/c031/c031-context.jsonld",
    "toRdf/c034-context.jsonld",
    "toRdf/e077-context.jsonld",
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
