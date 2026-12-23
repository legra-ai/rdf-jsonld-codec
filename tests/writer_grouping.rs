//! Grouping consecutive statements about one subject into one node object.

use rdf_jsonld_codec::{EncodeError, InputForm, JsonLdReader, JsonLdWriter, ReadOptions};
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};

mod common;

use common::writing::{iri, options};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";

fn quad(subject: &str, predicate: &str, object: &str, graph: Option<&str>) -> Quad {
    Quad::new(
        Triple::new(
            Subject::Iri(iri(subject)),
            iri(predicate),
            Term::Iri(iri(object)),
        ),
        graph.map_or(GraphName::Default, |graph| GraphName::Iri(iri(graph))),
    )
}

async fn written(quads: &[Quad], max: usize) -> String {
    let mut writer = JsonLdWriter::new(Vec::new(), options(max)).grouping_subjects();
    for quad in quads {
        writer.write_quad(quad).await.unwrap();
    }
    String::from_utf8(writer.finish().await.unwrap()).unwrap()
}

/// The statements of a set, in one fixed order: a node object has none.
fn sorted(quads: &[Quad]) -> Vec<String> {
    let mut quads: Vec<_> = quads.iter().map(|quad| format!("{quad:?}")).collect();
    quads.sort();
    quads
}

async fn read(text: &str) -> Vec<String> {
    let mut options = ReadOptions::new(iri("urn:read"));
    options.form = InputForm::Streaming;
    let mut reader = JsonLdReader::new(text.as_bytes(), options).unwrap();
    let mut quads = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        quads.push(quad);
    }
    sorted(&quads)
}

#[tokio::test]
async fn one_subject_becomes_one_node_object() {
    let quads = [
        quad("urn:s", RDF_TYPE, "urn:A", None),
        quad("urn:s", RDF_TYPE, "urn:B", None),
        quad("urn:s", "urn:p", "urn:1", None),
        quad("urn:s", "urn:p", "urn:2", None),
        quad("urn:s", "urn:q", "urn:3", None),
        quad("urn:t", RDF_TYPE, "urn:A", None),
        quad("urn:t", "urn:p", "urn:1", Some("urn:g")),
        quad("urn:t", "urn:q", "urn:1", Some("urn:g")),
    ];
    let text = written(&quads, 1024).await;
    assert_eq!(
        text,
        concat!(
            r#"[{"@type":["urn:A","urn:B"],"@id":"urn:s","urn:p":[{"@id":"urn:1"},{"@id":"urn:2"}],"#,
            r#""urn:q":[{"@id":"urn:3"}]},"#,
            r#"{"@type":["urn:A"],"@id":"urn:t"},"#,
            r#"{"@id":"urn:g","@graph":[{"@id":"urn:t","urn:p":[{"@id":"urn:1"}],"#,
            r#""urn:q":[{"@id":"urn:1"}]}]}]"#,
        )
    );
    assert_eq!(read(&text).await, sorted(&quads));
}

#[tokio::test]
async fn a_key_is_never_repeated_and_a_type_always_precedes_the_identifier() {
    let quads = [
        quad("urn:s", "urn:p", "urn:1", None),
        quad("urn:s", "urn:q", "urn:2", None),
        quad("urn:s", "urn:p", "urn:3", None),
        quad("urn:s", RDF_TYPE, "urn:A", None),
        quad("urn:s", "urn:p", "urn:4", None),
    ];
    let text = written(&quads, 1024).await;
    assert_eq!(
        text,
        concat!(
            r#"[{"@id":"urn:s","urn:p":[{"@id":"urn:1"}],"urn:q":[{"@id":"urn:2"}]},"#,
            r#"{"@id":"urn:s","urn:p":[{"@id":"urn:3"}]},"#,
            r#"{"@type":["urn:A"],"@id":"urn:s","urn:p":[{"@id":"urn:4"}]}]"#,
        )
    );
    assert_eq!(read(&text).await, sorted(&quads));
}

#[tokio::test]
async fn a_node_object_stays_within_the_item_limit() {
    let quads: Vec<_> = (0..50)
        .map(|n| quad("urn:s", "urn:p", &format!("urn:{n}"), Some("urn:g")))
        .collect();
    let text = written(&quads, 128).await;
    let items: Vec<serde_json::Value> = serde_json::from_str(&text).unwrap();
    assert!(items.len() > 1 && items.len() < quads.len());
    assert!(items.iter().all(|item| item.to_string().len() <= 128));
    assert_eq!(read(&text).await, sorted(&quads));
}

#[tokio::test]
async fn a_refused_statement_leaves_the_open_node_intact() {
    let mut writer = JsonLdWriter::new(Vec::new(), options(64)).grouping_subjects();
    let first = quad("urn:s", "urn:p", "urn:1", None);
    writer.write_quad(&first).await.unwrap();
    let refused = |object| {
        Quad::new(
            Triple::new(Subject::Iri(iri("urn:s")), iri("urn:p"), object),
            GraphName::Default,
        )
    };
    let foreign = BlankNodeId::try_new(iri("urn:foreign"), "id".to_owned()).unwrap();
    assert!(matches!(
        writer.write_quad(&refused(Term::BlankNode(foreign))).await,
        Err(EncodeError::ForeignBlankScope)
    ));
    let long = Term::Literal(Literal::string("q".repeat(200)));
    assert!(matches!(
        writer.write_quad(&refused(long)).await,
        Err(EncodeError::ItemLimit { limit: 64 })
    ));
    let second = quad("urn:s", "urn:p", "urn:2", None);
    writer.write_quad(&second).await.unwrap();
    let text = String::from_utf8(writer.finish().await.unwrap()).unwrap();
    assert_eq!(read(&text).await, sorted(&[first, second]));
    assert!(text.starts_with(r#"[{"@id":"urn:s","urn:p":[{"@id":"urn:1"},"#));
}

#[tokio::test]
async fn a_graph_declaration_ends_the_open_node() {
    let mut writer = JsonLdWriter::new(Vec::new(), options(256)).grouping_subjects();
    let first = quad("urn:s", "urn:p", "urn:1", None);
    writer.write_quad(&first).await.unwrap();
    writer
        .write_dataset_item(&DatasetItem::Graph(GraphName::Iri(iri("urn:g"))))
        .await
        .unwrap();
    writer.write_quad(&first).await.unwrap();
    assert_eq!(
        writer.finish().await.unwrap(),
        concat!(
            r#"[{"@id":"urn:s","urn:p":[{"@id":"urn:1"}]},"#,
            r#"{"@id":"urn:g","@graph":[]},"#,
            r#"{"@id":"urn:s","urn:p":[{"@id":"urn:1"}]}]"#,
        )
        .as_bytes()
    );
}
