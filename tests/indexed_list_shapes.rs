//! Indexed writer: shared cells, nested lists, cycles and typed cells.

use rdf_jsonld_codec::{
    IndexedWriteError, InputForm, JsonLdReader, JsonLdWriter, JsonLiteralForm, ProcessingMode,
    ReadOptions,
};
use serde_json::Value;

mod common;

use common::indexed::{Dataset, assert_dataset_equivalent, budget, iri, list_projection, options};

fn projected_shared_cells(document: &Value) -> Vec<(String, String, Value)> {
    const FIRST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
    const REST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest";
    let mut cells = Vec::new();
    for graph in document.as_array().unwrap() {
        for node in graph["@graph"].as_array().unwrap() {
            if let Some(first) = node.get(FIRST) {
                cells.push((
                    graph["@id"].as_str().unwrap().to_owned(),
                    node["@id"].as_str().unwrap().to_owned(),
                    first[0]["@value"].clone(),
                ));
            }
        }
    }
    let mut projected = Vec::new();
    for graph in document.as_array().unwrap() {
        let name = graph["@id"].as_str().unwrap();
        for node in graph["@graph"].as_array().unwrap() {
            if let Some(rest) = node.get(REST) {
                let (_, _, first) = cells
                    .iter()
                    .find(|(g, id, _)| g == name && node["@id"] == *id)
                    .unwrap();
                let value = if let Some(reference) = rest[0]["@id"].as_str()
                    && reference.starts_with("_:")
                {
                    let (_, _, next) = cells
                        .iter()
                        .find(|(g, id, _)| g == name && reference == id)
                        .unwrap();
                    serde_json::json!({"referenceToCellWithFirst": next})
                } else {
                    rest[0].clone()
                };
                projected.push((name.to_owned(), first.as_str().unwrap().to_owned(), value));
            }
        }
    }
    projected.sort_by(|left, right| (&left.0, &left.1).cmp(&(&right.0, &right.1)));
    projected
}

async fn assert_pinned_shared_cell_projection(input: &[u8], expected: &[u8]) {
    let mut dataset = Dataset::parse(input);
    let expected: Value = serde_json::from_slice(expected).unwrap();
    for _ in 0..2 {
        let bytes = JsonLdWriter::new(Vec::new(), options())
            .write_indexed_dataset(&dataset, budget(1000))
            .await
            .unwrap();
        let actual: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            projected_shared_cells(&actual),
            projected_shared_cells(&expected)
        );
        assert_dataset_equivalent(input, &bytes).await;
        dataset.0.reverse();
    }
}

#[tokio::test]
async fn pinned_shared_tail_returns_an_empty_list_without_eliminating_the_cell() {
    assert_pinned_shared_cell_projection(
        include_bytes!("w3c/fromRdf/0020-in.nq"),
        include_bytes!("w3c/fromRdf/0020-out.jsonld"),
    )
    .await;
}

#[tokio::test]
async fn pinned_shared_head_keeps_its_identity_and_folds_the_private_tail() {
    assert_pinned_shared_cell_projection(
        include_bytes!("w3c/fromRdf/0021-in.nq"),
        include_bytes!("w3c/fromRdf/0021-out.jsonld"),
    )
    .await;
}

#[tokio::test]
async fn pinned_nested_lists_project_members_in_order() {
    for (input, expected) in [
        (
            include_bytes!("w3c/fromRdf/li01-in.nq").as_slice(),
            include_bytes!("w3c/fromRdf/li01-out.jsonld").as_slice(),
        ),
        (
            include_bytes!("w3c/fromRdf/li02-in.nq").as_slice(),
            include_bytes!("w3c/fromRdf/li02-out.jsonld").as_slice(),
        ),
        (
            include_bytes!("w3c/fromRdf/li03-in.nq").as_slice(),
            include_bytes!("w3c/fromRdf/li03-out.jsonld").as_slice(),
        ),
    ] {
        let mut dataset = Dataset::parse(input);
        let expected: Value = serde_json::from_slice(expected).unwrap();
        for _ in 0..2 {
            let bytes = JsonLdWriter::new(Vec::new(), options())
                .write_indexed_dataset(&dataset, budget(10_000))
                .await
                .unwrap();
            let actual: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(list_projection(&actual), list_projection(&expected));
            assert_dataset_equivalent(input, &bytes).await;
            dataset.0.reverse();
        }
    }
}

#[tokio::test]
async fn nested_folding_retains_a_member_with_another_use_in_a_different_graph() {
    let input = [
        include_bytes!("w3c/fromRdf/li02-in.nq").as_slice(),
        b"<urn:other> <urn:p> _:a <urn:graph> .\n",
    ]
    .concat();
    let dataset = Dataset::parse(&input);
    let bytes = JsonLdWriter::new(Vec::new(), options())
        .write_indexed_dataset(&dataset, budget(10_000))
        .await
        .unwrap();
    let output: Value = serde_json::from_slice(&bytes).unwrap();
    let members = output
        .as_array()
        .unwrap()
        .iter()
        .find_map(|item| item.get("http://example.com/property"))
        .unwrap()[0]["@list"]
        .as_array()
        .unwrap();
    assert!(members[0]["@id"].as_str().unwrap().starts_with("_:"));
    assert_eq!(members[1]["@list"], serde_json::json!([{"@value":"b"}]));
    assert_dataset_equivalent(&input, &bytes).await;
}

#[tokio::test]
async fn closed_cycles_through_first_and_rest_cannot_disappear() {
    for input in [
        br#"_:a <http://www.w3.org/1999/02/22-rdf-syntax-ns#first> _:b .
_:a <http://www.w3.org/1999/02/22-rdf-syntax-ns#rest> <http://www.w3.org/1999/02/22-rdf-syntax-ns#nil> .
_:b <http://www.w3.org/1999/02/22-rdf-syntax-ns#first> _:a .
_:b <http://www.w3.org/1999/02/22-rdf-syntax-ns#rest> <http://www.w3.org/1999/02/22-rdf-syntax-ns#nil> ."#.as_slice(),
        br#"_:a <http://www.w3.org/1999/02/22-rdf-syntax-ns#first> _:b .
_:a <http://www.w3.org/1999/02/22-rdf-syntax-ns#rest> <http://www.w3.org/1999/02/22-rdf-syntax-ns#nil> .
_:b <http://www.w3.org/1999/02/22-rdf-syntax-ns#first> "value" .
_:b <http://www.w3.org/1999/02/22-rdf-syntax-ns#rest> _:a ."#.as_slice(),
    ] {
        let dataset = Dataset::parse(input);
        let bytes = JsonLdWriter::new(Vec::new(), options())
            .write_indexed_dataset(&dataset, budget(1000))
            .await
            .unwrap();
        assert_dataset_equivalent(input, &bytes).await;
    }
}

#[tokio::test]
async fn an_explicit_rdf_list_type_remains_an_asserted_statement() {
    let input = include_bytes!("w3c/fromRdf/0016-in.nq");
    let dataset = Dataset::parse(input);
    let bytes = JsonLdWriter::new(Vec::new(), options())
        .write_indexed_dataset(&dataset, budget(10_000))
        .await
        .unwrap();
    assert_dataset_equivalent(input, &bytes).await;
}

#[tokio::test]
async fn folding_list_cell_types_matches_the_w3c_t0016_output() {
    let input = include_bytes!("w3c/fromRdf/0016-in.nq");
    let dataset = Dataset::parse(input);
    let bytes = JsonLdWriter::new(Vec::new(), options())
        .write_indexed_dataset(&dataset, budget(10_000).fold_list_cell_types())
        .await
        .unwrap();
    let written: Value = serde_json::from_slice(&bytes).unwrap();
    let expected: Value =
        serde_json::from_slice(include_bytes!("w3c/fromRdf/0016-out.jsonld")).unwrap();
    assert_eq!(written, expected);
}

#[tokio::test]
async fn folding_list_cell_types_keeps_a_cell_with_another_type() {
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let input = format!(
        "<urn:s> <urn:p> _:b0 .\n\
         _:b0 <{rdf}type> <{rdf}List> .\n\
         _:b0 <{rdf}type> <urn:Other> .\n\
         _:b0 <{rdf}first> \"A\" .\n\
         _:b0 <{rdf}rest> <{rdf}nil> .\n"
    );
    let dataset = Dataset::parse(input.as_bytes());
    let bytes = JsonLdWriter::new(Vec::new(), options())
        .write_indexed_dataset(&dataset, budget(10_000).fold_list_cell_types())
        .await
        .unwrap();
    assert_dataset_equivalent(input.as_bytes(), &bytes).await;
}

fn nesting_input(depth: usize) -> String {
    use std::fmt::Write as _;
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let mut input = String::from("<urn:anchor> <urn:list> _:b0 .\n");
    for level in 0..depth {
        let first = if level + 1 == depth {
            "\"leaf\"".to_owned()
        } else {
            format!("_:b{}", level + 1)
        };
        writeln!(input, "_:b{level} <{rdf}first> {first} .").unwrap();
        writeln!(input, "_:b{level} <{rdf}rest> <{rdf}nil> .").unwrap();
    }
    input
}

#[tokio::test]
async fn nested_list_depth_limit_fails_before_the_staged_item_reaches_the_sink() {
    let input = nesting_input(32);
    let dataset = Dataset::parse(input.as_bytes());
    let written = JsonLdWriter::new(Vec::new(), options())
        .write_indexed_dataset(&dataset, budget(100_000))
        .await
        .unwrap();
    let mut reader = JsonLdReader::new(
        written.as_slice(),
        ReadOptions {
            form: InputForm::Streaming,
            processing_mode: ProcessingMode::JsonLd1_1,
            scope: iri("urn:reader"),
            base: None,
            max_bytes: 8192,
            max_quads: 128,
            json_literals: JsonLiteralForm::Engine,
            ..ReadOptions::new(iri("urn:unused"))
        },
    )
    .unwrap();
    let mut count = 0;
    while reader.next_quad().await.unwrap().is_some() {
        count += 1;
    }
    assert_eq!(count, dataset.0.len());

    let input = nesting_input(33);
    let dataset = Dataset::parse(input.as_bytes());
    let mut sink = Vec::new();
    assert!(matches!(
        JsonLdWriter::new(&mut sink, options())
            .write_indexed_dataset(&dataset, budget(100_000))
            .await,
        Err(IndexedWriteError::ListDepthLimit { limit: 32 })
    ));
    assert!(sink.is_empty());
}
