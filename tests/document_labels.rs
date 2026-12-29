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
            .all(|(label, issued, _)| label.is_none() && issued != "g0")
    );
    let labelled = occurrences
        .iter()
        .filter(|(label, issued, _)| label.as_deref() == Some("g0") && issued == "g0");
    assert_eq!(labelled.count() + generated.len(), occurrences.len());
}

/// What the reader calls the document's node `_:x`.
#[tokio::test]
async fn a_label_changes_only_if_turtle_cannot_write_it_or_it_looks_made() {
    for (label, issued) in [
        ("x", "x"),
        ("b0", "b0"),
        ("g0", "g0"),
        ("a-b_c", "a-b_c"),
        ("a.b", "a.b"),
        ("é", "é"),
        ("0", "0"),
        ("_-", "_-d_-"),
        ("_-7", "_-d_-7"),
        ("_-x61", "_-d_-x61"),
        ("a b", "_-x612062"),
        ("a:b", "_-x613a62"),
        ("a.", "_-x612e"),
        ("-a", "_-x2d61"),
        ("", "_-x"),
    ] {
        let text = format!(r#"{{"@id":"_:{label}","urn:p":1}}"#);
        let expected = (
            Some(label.to_owned()),
            issued.to_owned(),
            BlankNodeOrigin::Labelled,
        );
        assert_eq!(read(&text).await, [expected]);
    }
    let made = (None, "_-0".to_owned(), BlankNodeOrigin::Anonymous);
    assert_eq!(read(r#"{"urn:p":1}"#).await, [made]);
}
