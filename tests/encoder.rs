//! The encoder without I/O: the text of the writer, and documents in pieces.

use rdf_jsonld_codec::{
    EncodeError, InputForm, JsonLdEncoder, JsonLdReader, JsonLdWriter, ReadOptions,
};
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};

mod common;

use common::writing::{iri, json_quad, options};

const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const LIMIT: usize = 4096;

fn quad(subject: &str, predicate: &str, object: Term, graph: Option<&str>) -> Quad {
    Quad::new(
        Triple::new(Subject::Iri(iri(subject)), iri(predicate), object),
        graph.map_or(GraphName::Default, |graph| GraphName::Iri(iri(graph))),
    )
}

fn node(name: &str) -> Term {
    Term::Iri(iri(name))
}

fn text(value: &str) -> Term {
    Term::Literal(Literal::string(value))
}

fn blank(label: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:private:scope"), label.to_owned()).unwrap()
}

/// Statements that start, continue and end node objects in every way.
fn quads() -> Vec<Quad> {
    vec![
        quad("urn:a", RDF_TYPE, node("urn:A"), None),
        quad("urn:a", RDF_TYPE, node("urn:B"), None),
        quad("urn:a", "urn:p", text("a \"quoted\" \\ \u{1} text"), None),
        quad("urn:a", "urn:p", node("urn:b"), None),
        quad("urn:a", "urn:q", Term::BlankNode(blank("x")), None),
        quad("urn:a", "urn:p", text("the first property again"), None),
        quad("urn:a", "urn:p", node("urn:b"), Some("urn:g")),
        quad("urn:b", "urn:p", node("urn:a"), Some("urn:g")),
        Quad::new(
            Triple::new(Subject::BlankNode(blank("x")), iri("urn:p"), node("urn:a")),
            GraphName::Default,
        ),
        json_quad(r#"{"a":[1,2]}"#),
    ]
}

fn encoder() -> JsonLdEncoder {
    JsonLdEncoder::new(options(LIMIT)).grouping_subjects()
}

/// The document of these pieces, as the documentation puts it together.
fn document(pieces: &[Vec<u8>]) -> Vec<u8> {
    let pieces: Vec<&[u8]> = pieces
        .iter()
        .map(Vec::as_slice)
        .filter(|piece| !piece.is_empty())
        .collect();
    [
        JsonLdEncoder::OPENING.as_bytes(),
        &pieces.join(JsonLdEncoder::SEPARATOR.as_bytes()),
        JsonLdEncoder::CLOSING.as_bytes(),
    ]
    .concat()
}

async fn read(document: &[u8]) -> Vec<Quad> {
    let mut options = ReadOptions::new(iri("urn:read"));
    options.form = InputForm::Streaming;
    let mut reader = JsonLdReader::new(document, options).unwrap();
    let mut quads = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        quads.push(quad);
    }
    quads
}

fn sorted(quads: &[Quad]) -> Vec<String> {
    let mut quads: Vec<_> = quads.iter().map(|quad| format!("{quad:?}")).collect();
    quads.sort();
    quads
}

#[tokio::test]
async fn the_text_is_that_of_the_writer() {
    for (mut encoder, mut writer) in [
        (
            JsonLdEncoder::new(options(LIMIT)),
            JsonLdWriter::new(Vec::new(), options(LIMIT)),
        ),
        (
            encoder(),
            JsonLdWriter::new(Vec::new(), options(LIMIT)).grouping_subjects(),
        ),
        (
            encoder().preserving_blank_node_labels(),
            JsonLdWriter::new(Vec::new(), options(LIMIT))
                .grouping_subjects()
                .preserving_blank_node_labels(),
        ),
        // Small enough to end node objects early.
        (
            JsonLdEncoder::new(options(90)).grouping_subjects(),
            JsonLdWriter::new(Vec::new(), options(90)).grouping_subjects(),
        ),
    ] {
        let mut items: Vec<DatasetItem> = quads().into_iter().map(DatasetItem::Quad).collect();
        items.insert(3, DatasetItem::Graph(GraphName::Iri(iri("urn:empty"))));
        items.insert(5, DatasetItem::Graph(GraphName::Default));
        let mut piece = Vec::new();
        for item in &items {
            encoder.encode_dataset_item(item, &mut piece).unwrap();
            writer.write_dataset_item(item).await.unwrap();
        }
        encoder.finish(&mut piece);
        assert_eq!(
            String::from_utf8(document(&[piece])).unwrap(),
            String::from_utf8(writer.finish().await.unwrap()).unwrap()
        );
    }
}

/// One piece for each part of the statements, in both orders, and an empty one
/// between, all by one encoder.
#[tokio::test]
async fn pieces_make_a_document_in_any_order() {
    let quads = quads();
    let whole = {
        let mut piece = Vec::new();
        let mut encoder = encoder();
        for quad in &quads {
            encoder.encode_quad(quad, &mut piece).unwrap();
        }
        encoder.finish(&mut piece);
        sorted(&read(&document(&[piece])).await)
    };
    assert_eq!(whole.len(), quads.len());
    for at in 0..=quads.len() {
        let (first, second) = quads.split_at(at);
        for parts in [[first, &[], second], [second, &[], first]] {
            let mut encoder = encoder();
            let pieces = parts.map(|part| {
                let mut piece = Vec::new();
                for quad in part {
                    encoder.encode_quad(quad, &mut piece).unwrap();
                }
                encoder.finish(&mut piece);
                assert_eq!(piece.is_empty(), part.is_empty());
                piece
            });
            assert_eq!(sorted(&read(&document(&pieces)).await), whole);
        }
    }
}

/// A blank node in the pieces of two encoders is one node, and another node of
/// the same scope is not.
#[tokio::test]
async fn encoders_share_the_blank_nodes_of_a_scope() {
    let new: [fn() -> JsonLdEncoder; 2] = [encoder, || encoder().preserving_blank_node_labels()];
    let about = |label: &str| {
        Quad::new(
            Triple::new(
                Subject::BlankNode(blank(label)),
                iri("urn:q"),
                node("urn:b"),
            ),
            GraphName::Default,
        )
    };
    for encoder in new {
        let pieces = [
            vec![quad("urn:a", "urn:p", Term::BlankNode(blank("x")), None)],
            vec![about("x"), about("y")],
        ]
        .map(|part| {
            let mut encoder = encoder();
            let mut piece = Vec::new();
            for quad in &part {
                encoder.encode_quad(quad, &mut piece).unwrap();
            }
            encoder.finish(&mut piece);
            piece
        });
        let read = read(&document(&pieces)).await;
        let [use_, same, other] = read.as_slice() else {
            panic!("{read:?}");
        };
        let Term::BlankNode(used) = use_.triple().object() else {
            panic!("{use_:?}");
        };
        assert_eq!(same.triple().subject(), &Subject::BlankNode(used.clone()));
        assert_ne!(other.triple().subject(), &Subject::BlankNode(used.clone()));
    }
}

#[test]
fn an_encoder_without_statements_writes_nothing() {
    let mut piece = Vec::new();
    encoder().finish(&mut piece);
    assert!(piece.is_empty());
    assert_eq!(document(&[piece]), b"[]");
}

#[test]
fn an_error_leaves_the_text_and_the_encoder_as_they_were() {
    let mut encoder = JsonLdEncoder::new(options(100)).grouping_subjects();
    let mut piece = b"before".to_vec();
    let good = quad("urn:a", "urn:p", node("urn:b"), None);
    encoder.encode_quad(&good, &mut piece).unwrap();
    let kept = piece.clone();

    let long = quad("urn:a", "urn:p", text(&"x".repeat(100)), None);
    assert!(matches!(
        encoder.encode_quad(&long, &mut piece),
        Err(EncodeError::ItemLimit { limit: 100 })
    ));
    assert_eq!(piece, kept);

    let foreign = BlankNodeId::try_new(iri("urn:other"), "x".to_owned()).unwrap();
    let foreign = quad("urn:a", "urn:p", Term::BlankNode(foreign), None);
    assert!(encoder.encode_quad(&foreign, &mut piece).is_err());
    assert_eq!(piece, kept);

    // The node object of the first statement is still open.
    encoder.encode_quad(&good, &mut piece).unwrap();
    encoder.finish(&mut piece);
    assert_eq!(
        String::from_utf8(piece).unwrap(),
        r#"before{"@id":"urn:a","urn:p":[{"@id":"urn:b"},{"@id":"urn:b"}]}"#
    );
}
