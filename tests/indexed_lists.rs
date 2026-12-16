use std::{
    convert::Infallible,
    future::poll_fn,
    num::NonZeroUsize,
    sync::atomic::{AtomicUsize, Ordering},
    task::Poll,
};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    IndexedCursor, IndexedDataset, IndexedWriteError, InputForm, JsonLdReader, JsonLdWriter,
    JsonLiteralForm, ProcessingMode, ReadOptions, Scan, WriteOptions,
};
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, Literal, Quad, Subject, Term, Triple,
};
use serde_json::Value;

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn blank(text: &str) -> BlankNodeId {
    BlankNodeId::try_new(iri("urn:fixture:scope"), text.to_owned()).unwrap()
}

struct Dataset(Vec<DatasetItem>);

impl Dataset {
    fn parse(bytes: &[u8]) -> Self {
        let mut result = Vec::new();
        for quad in oxttl::NQuadsParser::new().for_slice(bytes) {
            let quad = quad.unwrap();
            let subject = match quad.subject {
                oxrdf::NamedOrBlankNode::NamedNode(node) => Subject::Iri(iri(node.as_str())),
                oxrdf::NamedOrBlankNode::BlankNode(node) => {
                    Subject::BlankNode(blank(node.as_str()))
                }
            };
            let object = match quad.object {
                oxrdf::Term::NamedNode(node) => Term::Iri(iri(node.as_str())),
                oxrdf::Term::BlankNode(node) => Term::BlankNode(blank(node.as_str())),
                oxrdf::Term::Literal(literal) => Term::Literal(
                    Literal::typed(literal.value(), iri(literal.datatype().as_str())).unwrap(),
                ),
                _ => panic!("fixture must use RDF 1.1 terms"),
            };
            let graph = match quad.graph_name {
                oxrdf::GraphName::DefaultGraph => GraphName::Default,
                oxrdf::GraphName::NamedNode(node) => GraphName::Iri(iri(node.as_str())),
                oxrdf::GraphName::BlankNode(node) => GraphName::BlankNode(blank(node.as_str())),
            };
            let item = DatasetItem::Quad(Quad::new(
                Triple::new(subject, iri(quad.predicate.as_str()), object),
                graph,
            ));
            if !result.contains(&item) {
                result.push(item);
            }
        }
        Self(result)
    }
}

struct Cursor<'a> {
    items: std::slice::Iter<'a, DatasetItem>,
    scan: Scan,
}

impl IndexedCursor for Cursor<'_> {
    type Error = Infallible;

    async fn next(&mut self) -> Result<Option<DatasetItem>, Self::Error> {
        Ok(self.items.find(|item| self.scan.matches(item)).cloned())
    }
}

impl IndexedDataset for Dataset {
    type Error = Infallible;
    type Cursor<'a> = Cursor<'a>;

    async fn scan(&self, scan: Scan) -> Result<Self::Cursor<'_>, Self::Error> {
        Ok(Cursor {
            items: self.0.iter(),
            scan,
        })
    }
}

fn options() -> WriteOptions {
    WriteOptions {
        scope: iri("urn:fixture:scope"),
        max_item_bytes: 1024,
        use_native_types: false,
        use_rdf_type: false,
        rdf_direction: None,
    }
}

fn budget(limit: usize) -> NonZeroUsize {
    NonZeroUsize::new(limit).unwrap()
}

fn list_projection(document: &Value) -> Vec<(Option<String>, String, String, Value)> {
    let mut lists = Vec::new();
    for root in document.as_array().unwrap() {
        let nodes = root
            .get("@graph")
            .map_or(std::slice::from_ref(root), |graph| {
                graph.as_array().unwrap().as_slice()
            });
        let graph = root
            .get("@graph")
            .map(|_| root["@id"].as_str().unwrap().to_owned());
        for node in nodes {
            let subject = node["@id"].as_str().unwrap().to_owned();
            assert!(!subject.starts_with("_:"), "list cells must be suppressed");
            for (property, values) in node.as_object().unwrap() {
                for value in values.as_array().into_iter().flatten() {
                    if let Some(list) = value.get("@list") {
                        lists.push((
                            graph.clone(),
                            subject.clone(),
                            property.clone(),
                            list.clone(),
                        ));
                    }
                }
            }
        }
    }
    lists.sort_by(|left, right| left.2.cmp(&right.2));
    lists
}

fn assert_dataset_equivalent(nquads: &[u8], jsonld: &[u8]) {
    use oxrdf::dataset::CanonicalizationAlgorithm::Unstable;
    let mut expected = oxttl::NQuadsParser::new()
        .for_slice(nquads)
        .collect::<Result<oxrdf::Dataset, _>>()
        .unwrap();
    let mut actual = oxjsonld::JsonLdParser::new()
        .for_slice(jsonld)
        .collect::<Result<oxrdf::Dataset, _>>()
        .unwrap();
    expected.canonicalize(Unstable);
    actual.canonicalize(Unstable);
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn indexed_writer_folds_pinned_nonempty_lists_in_default_and_named_graphs() {
    for (input, expected) in [
        (
            include_bytes!("w3c/fromRdf/0004-in.nq").as_slice(),
            include_bytes!("w3c/fromRdf/0004-out.jsonld").as_slice(),
        ),
        (
            include_bytes!("w3c/fromRdf/0005-in.nq").as_slice(),
            include_bytes!("w3c/fromRdf/0005-out.jsonld").as_slice(),
        ),
    ] {
        let dataset = Dataset::parse(input);
        let bytes = JsonLdWriter::new(Vec::new(), options())
            .write_indexed_dataset(&dataset, budget(1000))
            .await
            .unwrap();
        let output: Value = serde_json::from_slice(&bytes).unwrap();
        let expected: Value = serde_json::from_slice(expected).unwrap();
        assert_eq!(list_projection(&output), list_projection(&expected));
        assert_dataset_equivalent(input, &bytes);
        let mut reader = JsonLdReader::new(
            bytes.as_slice(),
            ReadOptions {
                form: InputForm::Streaming,
                processing_mode: ProcessingMode::JsonLd1_1,
                scope: iri("urn:reader"),
                base: None,
                max_bytes: 8192,
                max_quads: 32,
                json_literals: JsonLiteralForm::Engine,
            },
        )
        .unwrap();
        let mut count = 0;
        while reader.next_quad().await.unwrap().is_some() {
            count += 1;
        }
        assert_eq!(count, dataset.0.len());
    }
}

#[tokio::test]
async fn indexed_writer_preserves_cycles_and_reports_probe_exhaustion() {
    for bytes in [
        include_bytes!("w3c/fromRdf/0012-in.nq").as_slice(),
        br#"_:a <http://www.w3.org/1999/02/22-rdf-syntax-ns#first> "value" .
_:a <http://www.w3.org/1999/02/22-rdf-syntax-ns#rest> _:a ."#
            .as_slice(),
    ] {
        let dataset = Dataset::parse(bytes);
        let actual = JsonLdWriter::new(Vec::new(), options())
            .write_indexed_dataset(&dataset, budget(1000))
            .await
            .unwrap();
        let mut control = JsonLdWriter::new(Vec::new(), options());
        for item in &dataset.0 {
            control.write_dataset_item(item).await.unwrap();
        }
        assert_eq!(actual, control.finish().await.unwrap());
        assert_dataset_equivalent(bytes, &actual);
        assert!(matches!(
            JsonLdWriter::new(Vec::new(), options())
                .write_indexed_dataset(&dataset, budget(1))
                .await,
            Err(IndexedWriteError::ProbeLimit { limit: 1 })
        ));
    }
}

struct ObservedDataset {
    data: Dataset,
    pulls: AtomicUsize,
}

struct ObservedCursor<'a> {
    cursor: Cursor<'a>,
    pulls: &'a AtomicUsize,
}

impl IndexedCursor for ObservedCursor<'_> {
    type Error = Infallible;

    async fn next(&mut self) -> Result<Option<DatasetItem>, Self::Error> {
        if self.cursor.scan == Scan::All {
            self.pulls.fetch_add(1, Ordering::Relaxed);
        }
        self.cursor.next().await
    }
}

impl IndexedDataset for ObservedDataset {
    type Error = Infallible;
    type Cursor<'a> = ObservedCursor<'a>;

    async fn scan(&self, scan: Scan) -> Result<Self::Cursor<'_>, Self::Error> {
        Ok(ObservedCursor {
            cursor: self.data.scan(scan).await?,
            pulls: &self.pulls,
        })
    }
}

#[tokio::test]
async fn indexed_writer_waits_for_the_sink_before_pulling_the_next_item() {
    let dataset = ObservedDataset {
        data: Dataset::parse(include_bytes!("w3c/fromRdf/0004-in.nq")),
        pulls: AtomicUsize::new(0),
    };
    let (sink, _paused_receiver) = tokio::io::duplex(1);
    let writer = JsonLdWriter::new(sink, options());
    let mut output = std::pin::pin!(writer.write_indexed_dataset(&dataset, budget(1000)));
    poll_fn(|cx| {
        assert!(std::future::Future::poll(output.as_mut(), cx).is_pending());
        assert_eq!(dataset.pulls.load(Ordering::Relaxed), 1);
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn a_tail_used_as_an_empty_graph_name_is_never_eliminated() {
    let mut dataset = Dataset::parse(include_bytes!("w3c/fromRdf/0004-in.nq"));
    dataset
        .0
        .push(DatasetItem::Graph(GraphName::BlankNode(blank("b"))));
    let bytes = JsonLdWriter::new(Vec::new(), options())
        .write_indexed_dataset(&dataset, budget(1000))
        .await
        .unwrap();
    let output: Value = serde_json::from_slice(&bytes).unwrap();
    let output = output.as_array().unwrap();
    assert!(output.iter().any(|item| {
        item.get("http://example.com/literalList")
            .is_some_and(|values| values[0].get("@id").is_some())
    }));
    assert!(
        output
            .iter()
            .any(|item| item["@id"] == "_:b62" && item["@graph"] == serde_json::json!([]))
    );
}

#[tokio::test]
async fn unrelated_graph_outgoing_statements_prevent_folding() {
    let input = [
        include_bytes!("w3c/fromRdf/0004-in.nq").as_slice(),
        b"_:b <urn:extra> \"still asserted\" <urn:another-graph> .\n",
    ]
    .concat();
    let dataset = Dataset::parse(&input);
    let bytes = JsonLdWriter::new(Vec::new(), options())
        .write_indexed_dataset(&dataset, budget(1000))
        .await
        .unwrap();
    let output: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(output.as_array().unwrap().iter().any(|item| {
        item.get("http://example.com/literalList")
            .is_some_and(|values| values[0].get("@id").is_some())
    }));
    assert_dataset_equivalent(&input, &bytes);
}

#[tokio::test]
async fn suppression_is_independent_of_outer_dataset_order() {
    let input = include_bytes!("w3c/fromRdf/0004-in.nq");
    let mut dataset = Dataset::parse(input);
    let expected: Value =
        serde_json::from_slice(include_bytes!("w3c/fromRdf/0004-out.jsonld")).unwrap();
    for _ in 0..2 {
        let bytes = JsonLdWriter::new(Vec::new(), options())
            .write_indexed_dataset(&dataset, budget(1000))
            .await
            .unwrap();
        let output: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(list_projection(&output), list_projection(&expected));
        assert_dataset_equivalent(input, &bytes);
        dataset.0.reverse();
    }
}

#[tokio::test]
async fn an_oversized_proven_list_returns_the_item_limit_before_emission() {
    let mut input = String::from("<urn:s> <urn:p> _:b0 .\n");
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    for member in 0..12 {
        use std::fmt::Write as _;
        let rest = if member == 11 {
            format!("<{rdf}nil>")
        } else {
            format!("_:b{}", member + 1)
        };
        writeln!(input, "_:b{member} <{rdf}first> \"member\" .").unwrap();
        writeln!(input, "_:b{member} <{rdf}rest> {rest} .").unwrap();
    }
    let dataset = Dataset::parse(input.as_bytes());
    let mut sink = Vec::new();
    let mut configuration = options();
    configuration.max_item_bytes = 128;
    assert!(matches!(
        JsonLdWriter::new(&mut sink, configuration)
            .write_indexed_dataset(&dataset, budget(2000))
            .await,
        Err(IndexedWriteError::Output(
            rdf_jsonld_codec::EncodeError::ItemLimit { limit: 128 }
        ))
    ));
    assert!(sink.is_empty());
}

struct FaultyDataset(Dataset);

struct FaultyCursor<'a> {
    inner: Cursor<'a>,
    observed_match: bool,
}

impl IndexedCursor for FaultyCursor<'_> {
    type Error = std::io::Error;

    async fn next(&mut self) -> Result<Option<DatasetItem>, Self::Error> {
        if self.observed_match && matches!(self.inner.scan, Scan::Object(_)) {
            return Err(std::io::Error::other("indexed read failed before EOF"));
        }
        let row = self.inner.next().await.unwrap();
        self.observed_match = row.is_some();
        Ok(row)
    }
}

impl IndexedDataset for FaultyDataset {
    type Error = std::io::Error;
    type Cursor<'a> = FaultyCursor<'a>;

    async fn scan(&self, query: Scan) -> Result<Self::Cursor<'_>, Self::Error> {
        Ok(FaultyCursor {
            inner: self.0.scan(query).await.unwrap(),
            observed_match: false,
        })
    }
}

#[tokio::test]
async fn a_probe_failure_after_one_match_cannot_certify_a_single_reference() {
    let mut data = Dataset::parse(include_bytes!("w3c/fromRdf/0004-in.nq"));
    data.0.reverse();
    let mut sink = Vec::new();
    let error = JsonLdWriter::new(&mut sink, options())
        .write_indexed_dataset(&FaultyDataset(data), budget(1000))
        .await
        .unwrap_err();
    assert!(
        matches!(error, IndexedWriteError::Source(error) if error.to_string() == "indexed read failed before EOF")
    );
    assert!(sink.is_empty());
}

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
        assert_dataset_equivalent(input, &bytes);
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
            assert_dataset_equivalent(input, &bytes);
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
    assert_dataset_equivalent(&input, &bytes);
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
        assert_dataset_equivalent(input, &bytes);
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
    assert_dataset_equivalent(input, &bytes);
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
