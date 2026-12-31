//! References in lists: which statements they give, and in which order.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{JsonLdReader, NodeOrdinal, ReadOptions};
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
