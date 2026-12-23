//! The ordinal tells when an implied blank node cannot come back.

use std::collections::{HashMap, HashSet};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{BlankNodeOrigin, InputForm, JsonLdReader, ReadOptions};
use rdf_structural_model::{BlankNodeId, GraphName, Quad, Subject, Term};

fn blanks(quad: &Quad) -> Vec<&BlankNodeId> {
    let subject = match quad.triple().subject() {
        Subject::BlankNode(id) => Some(id),
        _ => None,
    };
    let object = match quad.triple().object() {
        Term::BlankNode(id) => Some(id),
        _ => None,
    };
    let graph = match quad.graph() {
        GraphName::BlankNode(id) => Some(id),
        _ => None,
    };
    [subject, object, graph].into_iter().flatten().collect()
}

/// The number of distinct ordinals, after checking that they only go up and
/// that no implied node has two.
async fn ordinals(json: &str) -> usize {
    let options = ReadOptions {
        form: InputForm::General,
        ..ReadOptions::new(Iri::parse_owned("urn:test:document".to_owned()).unwrap())
    };
    let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
    let (mut seen, mut nodes) = (HashSet::new(), HashMap::new());
    let mut last = reader.node_ordinal();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        let ordinal = reader.node_ordinal();
        assert!(last <= ordinal, "{json}");
        last = ordinal;
        seen.insert(ordinal);
        for blank in blanks(&quad) {
            if reader.blank_node_origin(blank) == BlankNodeOrigin::Anonymous {
                let first = *nodes.entry(blank.label().to_owned()).or_insert(ordinal);
                assert_eq!(first, ordinal, "{json}: {}", blank.label());
            }
        }
    }
    seen.len()
}

#[tokio::test]
async fn nodes_have_ordinals_and_implied_nodes_have_one() {
    for (json, expected) in [
        (r#"{"ex:p":{"ex:q":["a",{"ex:r":"b"}]},"ex:z":"c"}"#, 1),
        (r#"[{"ex:p":"a"},{"ex:p":"a"},{"@id":"ex:s","ex:p":{}}]"#, 3),
        (r#"{"@graph":[{"ex:p":"a"},{"ex:p":"b"}]}"#, 2),
        (
            r#"{"@id":"ex:g","@type":"ex:G","@graph":[{"ex:p":"a"},{"ex:p":"b"}]}"#,
            2,
        ),
        // The outer node is mentioned again after its graph and its
        // included nodes.
        (
            r#"{"@type":"ex:G","ex:p":"x","@graph":[{"ex:p":"a"},{"ex:p":"b"}]}"#,
            1,
        ),
        (
            r#"{"@type":"ex:G","ex:p":"x","@included":[{"ex:p":"a"},{"ex:p":"b"}]}"#,
            1,
        ),
        // All cells of a list come before the graph of its first item.
        (
            r#"{"@id":"ex:s","ex:p":{"@list":[
                {"@id":"ex:g","@graph":[{"ex:p":"a"},{"ex:p":"b"}]},{"ex:p":"c"},"d"]}}"#,
            3,
        ),
        (
            r#"[{"@id":"ex:s","@reverse":{"ex:p":[{"ex:q":"a"},{"ex:q":"b"}]}},{"ex:p":"c"}]"#,
            2,
        ),
    ] {
        assert_eq!(ordinals(json).await, expected, "{json}");
    }
}
