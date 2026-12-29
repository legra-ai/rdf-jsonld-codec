//! What was read can be written with its labels.

use std::collections::{BTreeSet, HashMap};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{JsonLdReader, JsonLdWriter, ReadOptions, WriteOptions};
use rdf_structural_model::{BlankNodeId, GraphName, Quad, Subject, Term};

mod common;

use common::writing::options;

/// Nodes without `@id` as subject, object, graph and list cells, and `x`, `0`
/// and `a b`, which are used twice under their label.
const NODES: &str = r#"{"urn:p":{"urn:q":1}},
{"@id":"_:x","urn:list":{"@list":[{"urn:q":2},{"@id":"_:0"},{"@id":"_:a b"}]}},
{"urn:p":3,"@graph":[{"@id":"_:0","urn:p":{"@id":"_:x"}},{"@id":"_:a b","urn:p":{}}]}"#;

fn scope() -> Iri<String> {
    options(0).scope
}

/// [`NODES`], and after them a node for each of `labels`.
fn followed_by(labels: &BTreeSet<String>) -> String {
    let nodes: String = labels
        .iter()
        .map(|label| format!(",\n{{\"@id\":\"_:{label}\",\"urn:p\":4}}"))
        .collect();
    format!("[{NODES}{nodes}]")
}

async fn read(text: &str) -> Vec<Quad> {
    let mut reader = JsonLdReader::new(text.as_bytes(), ReadOptions::new(scope())).unwrap();
    let mut quads = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        quads.push(quad);
    }
    quads
}

async fn write(quads: &[Quad]) -> String {
    let options: WriteOptions = options(1 << 16);
    let mut writer = JsonLdWriter::new(Vec::new(), options).preserving_blank_node_labels();
    for quad in quads {
        writer.write_quad(quad).await.unwrap();
    }
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

fn nodes(quad: &Quad) -> Vec<&BlankNodeId> {
    let mut nodes = Vec::new();
    if let Subject::BlankNode(node) = quad.triple().subject() {
        nodes.push(node);
    }
    if let Term::BlankNode(node) = quad.triple().object() {
        nodes.push(node);
    }
    if let GraphName::BlankNode(node) = quad.graph() {
        nodes.push(node);
    }
    nodes
}

fn labels(quads: &[Quad]) -> BTreeSet<String> {
    let nodes = quads.iter().flat_map(nodes);
    nodes.map(|node| node.label().to_owned()).collect()
}

/// The nodes of each statement, numbered in order of appearance.
fn numbered(quads: &[Quad]) -> Vec<Vec<usize>> {
    let mut numbers = HashMap::new();
    let mut number = |node: &BlankNodeId| {
        let next = numbers.len();
        *numbers.entry(node.label().to_owned()).or_insert(next)
    };
    let mut quads_of = |quad| nodes(quad).into_iter().map(&mut number).collect();
    quads.iter().map(&mut quads_of).collect()
}

#[tokio::test]
async fn a_document_can_be_written_with_the_labels_that_were_read() {
    let first = read(&followed_by(&BTreeSet::new())).await;
    let again = read(&write(&first).await).await;
    assert_eq!(numbered(&again), numbered(&first));
}

#[tokio::test]
async fn a_later_id_like_a_made_label_is_another_node() {
    let plain = labels(&read(&followed_by(&BTreeSet::new())).await);
    let made = |labels: &BTreeSet<String>| -> BTreeSet<String> {
        let made = labels.iter().filter(|label| label.starts_with("_-"));
        made.cloned().collect()
    };
    let mut own = made(&plain);
    assert!(own.len() > 5, "{own:?}");
    for _ in 0..3 {
        let first = read(&followed_by(&own)).await;
        let found = labels(&first);
        assert_eq!(found.len(), own.len() + plain.len(), "{found:?}");
        assert!(found.is_superset(&plain));
        let again = read(&write(&first).await).await;
        assert_eq!(numbered(&again), numbered(&first));
        own.extend(made(&found));
    }
}

#[tokio::test]
async fn every_read_gives_the_same_labels() {
    let text = followed_by(&BTreeSet::from(["_-1".to_owned()]));
    assert_eq!(read(&text).await, read(&text).await);
}
