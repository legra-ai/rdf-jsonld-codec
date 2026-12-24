//! Keeping the labels of blank nodes, as the other writers can.

use rdf_jsonld_codec::{EncodeError, JsonLdReader, JsonLdWriter, ReadOptions};
use rdf_structural_model::{BlankNodeId, GraphName, Quad, Subject, Term, Triple};

mod common;

use common::writing::{iri, options};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn node(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(options(0).scope, label.to_owned()).unwrap()
}

/// `label` as subject, object and graph name.
fn everywhere(predicate: &str, label: &str) -> Quad {
    let node = node(label);
    Quad::new(
        Triple::new(
            Subject::BlankNode(node.clone()),
            iri(predicate),
            Term::BlankNode(node.clone()),
        ),
        GraphName::BlankNode(node),
    )
}

fn writer() -> JsonLdWriter<Vec<u8>> {
    JsonLdWriter::new(Vec::new(), options(4096)).preserving_blank_node_labels()
}

#[tokio::test]
async fn valid_labels_are_written_unchanged_in_every_position() {
    for grouping in [false, true] {
        let mut writer = writer();
        if grouping {
            writer = writer.grouping_subjects();
        }
        for predicate in [RDF_TYPE, "urn:p", "urn:q"] {
            writer
                .write_quad(&everywhere(predicate, "0é.b-c"))
                .await
                .unwrap();
        }
        let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
        let labels = text.matches("_:").count();
        assert_eq!(labels, if grouping { 5 } else { 9 }, "{text}");
        assert_eq!(text.matches("\"_:0é.b-c\"").count(), labels, "{text}");
    }
}

#[tokio::test]
async fn a_refused_label_writes_nothing_and_does_not_stop_the_writer() {
    let mut writer = writer();
    for label in ["a b", "a.", "-a", "a\"", "a:b"] {
        let error = writer.write_quad(&everywhere("urn:p", label)).await;
        assert!(matches!(error, Err(EncodeError::BlankNodeLabel)), "{label}");
    }
    let foreign = BlankNodeId::try_new(iri("urn:other"), "a".to_owned()).unwrap();
    let foreign = Quad::new(
        Triple::new(
            Subject::BlankNode(foreign),
            iri("urn:p"),
            Term::Iri(iri("urn:o")),
        ),
        GraphName::Default,
    );
    let error = writer.write_quad(&foreign).await;
    assert!(matches!(error, Err(EncodeError::ForeignBlankScope)));
    writer.write_quad(&everywhere("urn:p", "a")).await.unwrap();
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(text.matches("_:a\"").count(), 3, "{text}");
}

#[tokio::test]
async fn a_read_document_keeps_its_node_identities() {
    let text = br#"[{"@id":"_:x","urn:p":[{"@id":"_:x"},{"urn:q":[{"@id":"_:y.z"}]}]}]"#;
    let mut read = ReadOptions::new(options(0).scope);
    read.base = None;
    let mut reader = JsonLdReader::new(text.as_slice(), read).unwrap();
    let mut writer = writer();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        writer.write_quad(&quad).await.unwrap();
    }
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(text.matches("\"_:bx\"").count(), 3, "{text}");
}
