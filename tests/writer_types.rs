//! Streaming writer: `@type` projection and named graph declarations.

use std::time::Duration;

use rdf_jsonld_codec::{
    EncodeError, InputForm, JsonLdReader, JsonLdWriter, JsonLiteralForm, ReadOptions,
};
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};
use tokio::io::duplex;

use tokio::time::timeout;

mod common;

use common::writing::{iri, options, triple};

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
            ..ReadOptions::new(iri("urn:unused"))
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
            .write_dataset_item(&DatasetItem::Graph(GraphName::<String>::Default))
            .await,
        Err(EncodeError::Interrupted)
    ));
    assert!(matches!(
        writer.finish().await,
        Err(EncodeError::Interrupted)
    ));
}
