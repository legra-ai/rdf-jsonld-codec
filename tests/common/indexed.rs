//! An in-memory indexed dataset and projections for the indexed writer tests.

use std::convert::Infallible;
use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{IndexedCursor, IndexedDataset, IndexedWriteOptions, Scan, WriteOptions};
use rdf_structural_model::{BlankNodeId, DatasetItem};
use serde_json::Value;

pub fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

pub fn blank(text: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:fixture:scope"), text.to_owned()).unwrap()
}

pub struct Dataset(pub Vec<DatasetItem>);

impl Dataset {
    pub fn parse(bytes: &[u8]) -> Self {
        let mut result = Vec::new();
        for quad in super::nquads(bytes, "urn:fixture:scope") {
            let item = DatasetItem::Quad(quad);
            if !result.contains(&item) {
                result.push(item);
            }
        }
        Self(result)
    }
}

pub struct Cursor<'a> {
    pub items: std::slice::Iter<'a, DatasetItem>,
    pub scan: Scan,
}

impl IndexedCursor for Cursor<'_> {
    type Error = Infallible;

    async fn next(&mut self) -> Result<Option<DatasetItem>, Self::Error> {
        Ok(self.items.find(|item| self.scan.matches(item)).cloned())
    }
}

impl IndexedDataset for Dataset {
    type Error = Infallible;
    type Cursor<'a> = Cursor<'a>;

    async fn scan(&self, scan: Scan) -> Result<Self::Cursor<'_>, Self::Error> {
        Ok(Cursor {
            items: self.0.iter(),
            scan,
        })
    }
}

pub fn options() -> WriteOptions {
    WriteOptions {
        scope: iri("urn:fixture:scope"),
        max_item_bytes: 1024,
        use_native_types: false,
        use_rdf_type: false,
        rdf_direction: None,
    }
}

pub fn budget(limit: usize) -> IndexedWriteOptions {
    IndexedWriteOptions::new(NonZeroUsize::new(limit).unwrap())
}

pub fn list_projection(document: &Value) -> Vec<(Option<String>, String, String, Value)> {
    let mut lists = Vec::new();
    for root in document.as_array().unwrap() {
        let nodes = root
            .get("@graph")
            .map_or(std::slice::from_ref(root), |graph| {
                graph.as_array().unwrap().as_slice()
            });
        let graph = root
            .get("@graph")
            .map(|_| root["@id"].as_str().unwrap().to_owned());
        for node in nodes {
            let subject = node["@id"].as_str().unwrap().to_owned();
            assert!(!subject.starts_with("_:"), "list cells must be suppressed");
            for (property, values) in node.as_object().unwrap() {
                for value in values.as_array().into_iter().flatten() {
                    if let Some(list) = value.get("@list") {
                        lists.push((
                            graph.clone(),
                            subject.clone(),
                            property.clone(),
                            list.clone(),
                        ));
                    }
                }
            }
        }
    }
    lists.sort_by(|left, right| left.2.cmp(&right.2));
    lists
}

pub async fn assert_dataset_equivalent(nquads: &[u8], jsonld: &[u8]) {
    let expected = super::Dataset::parse_nquads(nquads);
    let actual = super::jsonld_dataset(jsonld).await;
    assert!(actual.isomorphic(&expected), "{actual:?} != {expected:?}");
}
