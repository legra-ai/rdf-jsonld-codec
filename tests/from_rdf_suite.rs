//! The full pinned W3C FromRDF suite, qualified as RDF dataset equivalence.
//!
//! Each case writes its N-Quads input through the public Tokio writer, reads
//! the output back through the public reader, and compares that dataset with
//! the dataset of the expected JSON-LD document, up to blank-node renaming.
//! Negative cases must fail with the expected error.

use std::path::Path;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    EncodeError, IndexedWriteError, JsonLdReader, JsonLdWriter, RdfDirection, ReadOptions,
    WriteOptions,
};
use rdf_structural_model::DatasetItem;
use serde_json::Value;

mod common;

use common::{Dataset, indexed::budget};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/w3c");
const SCOPE: &str = "urn:w3c:fromrdf";

/// The writer under qualification.
#[derive(Debug, Clone, Copy)]
enum Mode {
    /// `JsonLdWriter::write_quad`, one quad at a time.
    Streaming,
    /// `JsonLdWriter::write_indexed_dataset` over an exact index, folding
    /// `rdf:type rdf:List` statements on list cells.
    IndexedFold,
}

/// Cases whose expected document reads back as a different dataset from the
/// streaming writer's output, with the reason. See `tests/w3c/SOURCE.md`.
const STREAMING_EXCEPTIONS: &[(&str, &str)] = &[(
    "#t0016",
    "list folding drops rdf:type rdf:List; the streaming writer cannot \
         prove a cell folds before later quads arrive, so it keeps the cell \
         and its type statement (tests/w3c/SOURCE.md)",
)];

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(FIXTURES).join(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// The options of one manifest entry.
struct Case {
    native_types: bool,
    rdf_type: bool,
    direction: Option<RdfDirection>,
}

impl Case {
    fn new(entry: &Value) -> Self {
        let mut case = Self {
            native_types: false,
            rdf_type: false,
            direction: None,
        };
        let Some(option) = entry.get("option") else {
            return case;
        };
        for (name, value) in option.as_object().unwrap() {
            match name.as_str() {
                "useNativeTypes" => case.native_types = value.as_bool().unwrap(),
                "useRdfType" => case.rdf_type = value.as_bool().unwrap(),
                "rdfDirection" => {
                    case.direction = Some(match value.as_str().unwrap() {
                        "i18n-datatype" => RdfDirection::I18nDatatype,
                        "compound-literal" => RdfDirection::CompoundLiteral,
                        other => panic!("unexpected rdfDirection {other}"),
                    });
                }
                "specVersion" | "normative" => {}
                _ => panic!("unexpected option {name}"),
            }
        }
        case
    }

    fn write_options(&self) -> WriteOptions {
        WriteOptions {
            scope: iri(SCOPE),
            max_item_bytes: 1 << 20,
            use_rdf_type: self.rdf_type,
            use_native_types: self.native_types,
            rdf_direction: self.direction,
        }
    }

    async fn write(&self, input: &[u8], mode: Mode) -> Result<Vec<u8>, EncodeError> {
        let mut writer = JsonLdWriter::new(Vec::new(), self.write_options());
        let quads = common::nquads(input, SCOPE);
        match mode {
            Mode::Streaming => {
                for quad in quads {
                    writer.write_quad(&quad).await?;
                }
                writer.finish().await
            }
            Mode::IndexedFold => {
                let mut items = Vec::new();
                for quad in quads {
                    let item = DatasetItem::Quad(quad);
                    if !items.contains(&item) {
                        items.push(item);
                    }
                }
                let dataset = common::indexed::Dataset(items);
                match writer
                    .write_indexed_dataset(&dataset, budget(1 << 20).fold_list_cell_types())
                    .await
                {
                    Ok(bytes) => Ok(bytes),
                    Err(IndexedWriteError::Output(error)) => Err(error),
                    Err(error) => panic!("indexed write failed: {error}"),
                }
            }
        }
    }

    async fn read(&self, document: &[u8]) -> Dataset {
        let mut options = ReadOptions::new(iri("urn:w3c:fromrdf:read"));
        options.rdf_direction = self.direction;
        let mut reader = JsonLdReader::new(document, options).unwrap();
        let mut dataset = Dataset::default();
        while let Some(quad) = reader.next_quad().await.unwrap() {
            dataset.insert_quad(&quad);
        }
        dataset
    }
}

/// The failing case ids of one qualification run over all 54 cases.
async fn failures(mode: Mode) -> Vec<String> {
    let manifest: Value =
        serde_json::from_str(include_str!("w3c/fromRdf-manifest.jsonld")).unwrap();
    let entries = manifest["sequence"].as_array().unwrap();
    assert_eq!(entries.len(), 54);
    let mut failures = Vec::new();
    for entry in entries {
        let id = entry["@id"].as_str().unwrap();
        let case = Case::new(entry);
        let written = case
            .write(&fixture(entry["input"].as_str().unwrap()), mode)
            .await;
        if let Some(code) = entry.get("expectErrorCode") {
            assert_eq!(code, "invalid JSON literal", "{id}");
            if !matches!(written, Err(EncodeError::InvalidJsonLiteral(_))) {
                failures.push(id.to_owned());
            }
            continue;
        }
        let written = written.unwrap_or_else(|error| panic!("{id}: {error}"));
        let actual = case.read(&written).await;
        let expected = case.read(&fixture(entry["expect"].as_str().unwrap())).await;
        if !actual.isomorphic(&expected) {
            if std::env::var_os("FROMRDF_TRACE").is_some() {
                eprintln!(
                    "{id} ({mode:?})\n--- written\n{}\n--- actual\n{actual:#?}\n--- expected\n{expected:#?}",
                    String::from_utf8_lossy(&written)
                );
            }
            failures.push(id.to_owned());
        }
    }
    failures
}

#[tokio::test]
async fn qualifies_every_pinned_case_as_dataset_equivalence() {
    let exceptions: Vec<String> = STREAMING_EXCEPTIONS
        .iter()
        .map(|(id, _)| (*id).to_owned())
        .collect();
    assert_eq!(failures(Mode::Streaming).await, exceptions);
}

#[tokio::test]
async fn indexed_list_type_folding_qualifies_every_pinned_case() {
    assert_eq!(failures(Mode::IndexedFold).await, Vec::<String>::new());
}
