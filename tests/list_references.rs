//! References in lists: which statements they give, and in which order.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DataLoss, DecodeError, JsonLdReader, NodeOrdinal, ReadOptions};
use rdf_structural_model::GeneralizedTerm;

/// The statements of `document`, each with the node it belongs to.
async fn statements(document: &str) -> Vec<(String, NodeOrdinal)> {
    let options = ReadOptions::new(Iri::parse("urn:scope").unwrap().into());
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut found = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        found.push((format!("{quad:?}"), reader.node_ordinal()));
    }
    found
}

/// Documents with `REF` where a reference to a node is.
const DOCUMENTS: &[(&str, usize)] = &[
    (r#"{"@id":"urn:s","urn:p":{"@list":[REF,REF,REF]}}"#, 7),
    (
        r#"{"@id":"urn:s","urn:p":{"@list":[REF]},"urn:q":[REF,{"@list":[REF,"x"]}]}"#,
        9,
    ),
    (
        r#"{"@id":"urn:s","urn:p":{"@list":[{"@list":[REF,REF]},REF,{"@list":[{"@list":[REF]},REF]},REF]}}"#,
        19,
    ),
    (
        r#"{"@id":"urn:s","urn:p":{"@list":[REF,{"@id":"urn:t","urn:q":{"@list":[REF,REF]}},REF,{"urn:r":REF}]}}"#,
        15,
    ),
    (
        r#"[{"@id":"urn:g","@graph":[{"@id":"urn:s","urn:p":{"@list":[REF,{"@list":[REF,REF]}]}},{"urn:q":REF}]},{"@id":"urn:u","urn:p":{"@list":[REF]}}]"#,
        13,
    ),
    (
        r#"{"@graph":[{"@id":"urn:s","urn:p":{"@list":[REF,{"@id":"urn:h","@graph":{"@id":"urn:t","urn:q":{"@list":[REF]}}},REF]}},{"@id":"urn:v","urn:p":REF}]}"#,
        11,
    ),
    (
        r#"{"@reverse":{"urn:p":REF},"@id":"urn:s","urn:q":{"@list":[REF]}}"#,
        4,
    ),
];

/// A reference gives the statements of a node without properties. One with an
/// index is walked as a node, and says the same.
#[tokio::test]
async fn references_give_the_statements_of_nodes_without_properties() {
    for reference in [r#"{"@id":"urn:o"}"#, r#"{"@id":"_:o"}"#] {
        for (document, count) in DOCUMENTS {
            let short = statements(&document.replace("REF", reference)).await;
            let node = reference.replace('}', r#","@index":"i"}"#);
            let walked = statements(&document.replace("REF", &node)).await;
            assert_eq!(short, walked, "{document}");
            assert_eq!(short.len(), *count, "{document}");
        }
    }
}

/// The last part of an IRI, or the label of a blank node.
fn short(term: &GeneralizedTerm) -> &str {
    match term {
        GeneralizedTerm::Iri(iri) => iri.as_str().rsplit([':', '#']).next().unwrap(),
        GeneralizedTerm::BlankNode(id) => id.label(),
        other => panic!("{other:?}"),
    }
}

/// The cells of a list come before what its items say. Of these the last item
/// comes first.
#[tokio::test]
async fn the_order_is_fixed() {
    let document = r#"{"@id":"urn:g","@graph":{"@id":"urn:s","urn:p":{"@list":[
        {"@id":"urn:a"},{"@list":[{"@id":"urn:b"}]},{"@id":"urn:c","urn:q":{"@id":"urn:d"}}]}}}"#;
    let options = ReadOptions::new(Iri::parse("urn:scope").unwrap().into());
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut found = Vec::new();
    while let Some(quad) = reader.next_generalized_quad().await.unwrap() {
        let triple = quad.triple();
        let [subject, predicate, object] =
            [triple.subject(), triple.predicate(), triple.object()].map(short);
        found.push(format!("{subject} {predicate} {object}"));
    }
    let expected = [
        "s p _-0",
        "_-0 first a",
        "_-0 rest _-1",
        "_-1 first _-2",
        "_-1 rest _-3",
        "_-3 first c",
        "_-3 rest nil",
        "c q d",
        "_-2 first b",
        "_-2 rest nil",
    ];
    assert_eq!(found, expected);
}

/// Statements, and how reading ended.
async fn end(document: &str, data_loss: DataLoss) -> (Vec<String>, Option<String>) {
    let mut options = ReadOptions::new(Iri::parse("urn:scope").unwrap().into());
    options.data_loss = data_loss;
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut found = Vec::new();
    loop {
        match reader.next_quad().await {
            Ok(Some(quad)) => found.push(format!("{quad:?}")),
            Ok(None) => return (found, None),
            // Without its place, which an index before it moves.
            Err(DecodeError::DataLoss(lost)) => {
                return (found, Some(format!("{:?} {}", lost.kind(), lost.text())));
            }
            Err(error) => return (found, Some(error.to_string())),
        }
    }
}

/// A reference without a usable identifier ends as a node without one does.
#[tokio::test]
async fn a_reference_without_a_usable_identifier_is_no_exception() {
    for (id, is_error, is_lost) in [
        ("null", true, true),
        (r#""@unknown""#, false, true),
        (r#""not an IRI""#, false, true),
        (r#""urn:a b""#, false, true),
        (r#""relative""#, false, true),
        (r#""urn:o""#, false, false),
    ] {
        for (data_loss, fails) in [(DataLoss::Allow, is_error), (DataLoss::Refuse, is_lost)] {
            for (document, _) in DOCUMENTS {
                let short = document.replace("REF", &format!(r#"{{"@id":{id}}}"#));
                let node = document.replace("REF", &format!(r#"{{"@id":{id},"@index":"i"}}"#));
                let short = end(&short, data_loss).await;
                assert_eq!(short, end(&node, data_loss).await, "{id} in {document}");
                assert_eq!(short.1.is_some(), fails, "{id} in {document}: {short:?}");
            }
        }
    }
}

/// Nodes and lists that are items wait for the cells of the list around them,
/// and then the last one comes first. All are a part of one node.
#[tokio::test]
async fn items_wait_for_the_cells_and_the_last_comes_first() {
    let document = r#"{"@id":"urn:s","urn:p":{"@list":[
        {"urn:q":1},{"@id":"urn:n","urn:q":2},{"@list":[{"urn:q":3},{"urn:q":4}]},{},
        {"@id":"relative","urn:q":5},{"@id":"urn:g","@graph":[{"urn:q":6},{"urn:q":7}]}]}}"#;
    let found = statements(document).await;
    let ordinals: Vec<_> = found.iter().map(|(_, ordinal)| *ordinal).collect();
    assert!(ordinals.iter().all(|ordinal| *ordinal == ordinals[0]));
    let numbers: Vec<_> = found
        .iter()
        .filter_map(|(quad, _)| quad.split_once("lexical: \"")?.1.chars().next())
        .collect();
    assert_eq!(numbers, ['6', '7', '4', '3', '2', '1']);
    // One to the list, two for each cell but that of the relative IRI, which has
    // no first, and those of the inner list.
    assert_eq!(found.len(), 1 + 11 + 4 + numbers.len());
}
