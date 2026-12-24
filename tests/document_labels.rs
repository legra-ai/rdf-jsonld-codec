//! The labels that a document gave its blank nodes.

use std::borrow::Cow;

use rdf_jsonld_codec::{BlankNodeOrigin, JsonLdReader, ReadOptions};
use rdf_structural_model::{BlankNodeId, GraphName, Quad, Subject, Term, Triple};

mod common;

use common::writing::iri;

fn blanks_of(triple: &Triple, found: &mut Vec<BlankNodeId>) {
    if let Subject::BlankNode(id) = triple.subject() {
        found.push(id.clone());
    }
    match triple.object() {
        Term::BlankNode(id) => found.push(id.clone()),
        Term::Triple(triple) => blanks_of(triple, found),
        _ => {}
    }
}

/// Every occurrence of a blank node, in statement order.
fn blanks(quad: &Quad) -> Vec<BlankNodeId> {
    let mut found = Vec::new();
    blanks_of(quad.triple(), &mut found);
    if let GraphName::BlankNode(id) = quad.graph() {
        found.push(id.clone());
    }
    found
}

/// The document's label, the reader's label and the origin per occurrence.
async fn read(text: &str) -> Vec<(Option<String>, String, BlankNodeOrigin)> {
    let mut options = ReadOptions::new(iri("urn:read"));
    options.triple_terms = true;
    let mut reader = JsonLdReader::new(text.as_bytes(), options).unwrap();
    let mut occurrences = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        for id in blanks(&quad) {
            let label = reader.document_label(&id).map(Cow::into_owned);
            let origin = reader.blank_node_origin(&id);
            occurrences.push((label, id.label().to_owned(), origin));
        }
    }
    occurrences
}

#[tokio::test]
async fn every_occurrence_of_a_labelled_node_has_the_label_of_the_document() {
    for label in [
        "x", "0", "a-b_c", "b0", "g0", "x61", "a.b", "é", "a b", "a:b", "",
    ] {
        let text = format!(
            r#"{{"@id":"_:{label}","@type":"_:{label}","@graph":[
                {{"@id":"_:{label}","urn:p":{{"@id":"_:{label}"}}}},
                {{"@id":"urn:s","urn:p":{{"@triple":
                    {{"@id":"_:{label}","urn:p":{{"@id":"_:{label}"}}}}}}}}
            ]}}"#
        );
        let occurrences = read(&text).await;
        assert_eq!(occurrences.len(), 8, "{label}: {occurrences:?}");
        for (found, issued, origin) in occurrences {
            assert_eq!(found.as_deref(), Some(label), "{issued}");
            assert_eq!(origin, BlankNodeOrigin::Labelled);
        }
    }
}

#[tokio::test]
async fn a_generated_node_has_no_label_even_if_the_document_uses_its_text() {
    let text = r#"{"@id":"_:g0","urn:p":[{"urn:q":1},{"@list":[1]}]}"#;
    let occurrences = read(text).await;
    let generated: Vec<_> = occurrences
        .iter()
        .filter(|(_, _, origin)| *origin == BlankNodeOrigin::Anonymous)
        .collect();
    assert!(generated.len() >= 5, "{occurrences:?}");
    assert!(
        generated
            .iter()
            .all(|(label, issued, _)| label.is_none() && issued != "bg0")
    );
    let labelled = occurrences
        .iter()
        .filter(|(label, issued, _)| label.as_deref() == Some("g0") && issued == "bg0");
    assert_eq!(labelled.count() + generated.len(), occurrences.len());
}

#[tokio::test]
async fn a_label_of_another_origin_is_refused() {
    let options = ReadOptions::new(iri("urn:read"));
    let reader = JsonLdReader::new(b"{}".as_slice(), options).unwrap();
    for label in ["", "g1", "x6", "xzz", "xff", "other"] {
        let Ok(id) = BlankNodeId::try_new(iri("urn:read"), label.to_owned()) else {
            continue;
        };
        assert_eq!(reader.document_label(&id), None, "{label}");
    }
}
