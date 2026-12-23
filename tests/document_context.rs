//! What a reader says about the document beside its statements.

use std::collections::BTreeMap;
use std::io;
use std::num::NonZeroU64;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    BlankNodeOrigin, DecodeError, DocumentPosition, InputForm, JsonLdReader, RdfDirection,
    ReadOptions,
};
use rdf_structural_model::{Quad, Subject, Term};
use tokio::io::{AsyncRead, ReadBuf};

fn options() -> ReadOptions {
    ReadOptions::new(Iri::parse_owned("urn:test:document".to_owned()).unwrap())
}

/// The origins of the blank nodes of a document, by label.
async fn origins(
    json: &str,
    options: ReadOptions,
) -> (Vec<Quad>, BTreeMap<String, BlankNodeOrigin>) {
    let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
    let (mut quads, mut origins) = (Vec::new(), BTreeMap::new());
    while let Some(quad) = reader.next_quad().await.unwrap() {
        if let Subject::BlankNode(id) = quad.triple().subject() {
            origins.insert(id.label().to_owned(), reader.blank_node_origin(id));
        }
        if let Term::BlankNode(id) = quad.triple().object() {
            origins.insert(id.label().to_owned(), reader.blank_node_origin(id));
        }
        quads.push(quad);
    }
    (quads, origins)
}

fn count(origins: &BTreeMap<String, BlankNodeOrigin>) -> (usize, usize) {
    let labelled = origins.values().filter(|origin| origin.is_labelled());
    let labelled = labelled.count();
    (labelled, origins.len() - labelled)
}

#[tokio::test]
async fn equal_anonymous_nodes_stay_two_nodes() {
    let json = r#"[{"@id":"ex:s","ex:p":[{"ex:q":"o"},{"ex:q":"o"}]}]"#;
    let (quads, origins) = origins(json, options()).await;
    assert_eq!(quads.len(), 4);
    assert_eq!(count(&origins), (0, 2));
}

#[tokio::test]
async fn labels_that_look_generated_are_labelled() {
    for label in ["_anon0", "b0", "b1", "g0", "g1"] {
        let json = format!(r#"[{{"@id":"_:{label}","ex:p":{{"ex:q":"o"}}}},{{"ex:p":"o"}}]"#);
        let (quads, origins) = origins(&json, options()).await;
        assert_eq!(quads.len(), 3, "{label}");
        assert_eq!(count(&origins), (1, 2), "{label}");
        let Subject::BlankNode(first) = quads[0].triple().subject() else {
            panic!("a blank node");
        };
        assert!(origins[first.label()].is_labelled(), "{label}");
    }
}

#[tokio::test]
async fn syntax_without_an_identifier_is_anonymous() {
    let mut directions = options();
    directions.rdf_direction = Some(RdfDirection::CompoundLiteral);
    for (json, expected) in [
        (r#"{"@id":"ex:s","ex:p":{"@list":["a","b"]}}"#, (0, 2)),
        (r#"{"@id":"ex:s","ex:p":{}}"#, (0, 1)),
        (
            r#"{"@id":"ex:s","ex:p":{"@value":"a","@direction":"ltr"}}"#,
            (0, 1),
        ),
        (r#"{"@id":"ex:s","@type":"_:t"}"#, (1, 0)),
    ] {
        let (_, origins) = origins(json, directions.clone()).await;
        assert_eq!(count(&origins), expected, "{json}");
    }
}

/// Gives at most `step` bytes per read, then fails when told to.
struct Steps<'a> {
    rest: &'a [u8],
    step: usize,
    broken: bool,
}

impl AsyncRead for Steps<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.rest.is_empty() && self.broken {
            return Poll::Ready(Err(io::Error::other("gone")));
        }
        let count = self.step.min(self.rest.len()).min(buffer.remaining());
        let (now, later) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = later;
        Poll::Ready(Ok(()))
    }
}

async fn failure(
    source: Steps<'_>,
    options: ReadOptions,
) -> (DecodeError, Option<DocumentPosition>) {
    let mut reader = JsonLdReader::new(source, options).unwrap();
    loop {
        assert_eq!(reader.error_position(), None);
        match reader.next_quad().await {
            Ok(Some(_)) => {}
            Ok(None) => panic!("the document must fail"),
            Err(error) => {
                let position = reader.error_position();
                assert!(matches!(
                    reader.next_quad().await,
                    Err(DecodeError::Stopped)
                ));
                assert_eq!(reader.error_position(), position);
                return (error, position);
            }
        }
    }
}

/// `§` marks where the document fails and is not part of it.
fn marked(document: &str) -> (String, DocumentPosition) {
    let at = document.find('§').unwrap();
    let lines = document[..at].matches('\n').count() as u64;
    (
        document.replace('§', ""),
        DocumentPosition::new(at as u64, NonZeroU64::new(1 + lines).unwrap()),
    )
}

#[tokio::test]
async fn the_position_does_not_depend_on_the_reads() {
    let padding = "{\"@id\":\"ex:é\",\r\n\"ex:p\":\"o\"},\n".repeat(300);
    for tail in [
        "§}",
        "{\"@id\" §1}",
        "{\"@id\":\"a§\nb\"}",
        "{\"@id\":\"ex:s\",\n\n§x}",
        "{}]\n §x",
        "{\"@id\":\"ex:s\"§",
        "{\"@id\":\"ex:s\",\n\"@type\":1}§,\n{}]",
        "{\"@context\":\"ex:remote\",\n\"ex:p\":1}§\n]",
    ] {
        let (document, expected) = marked(&format!("[{padding}{tail}"));
        for step in [1, 7, 512, usize::MAX] {
            let source = Steps {
                rest: document.as_bytes(),
                step,
                broken: false,
            };
            let (error, position) = failure(source, options()).await;
            assert_eq!(position, Some(expected), "{tail} by {step}: {error}");
        }
    }
}

#[tokio::test]
async fn a_streamed_graph_fails_at_its_member() {
    let (document, expected) =
        marked("{\"@context\":{},\n\"@graph\":[{\"@id\":\"ex:s\"},\n{\"@id\":1}§]}");
    let mut options = options();
    options.form = InputForm::Streaming;
    let source = Steps {
        rest: document.as_bytes(),
        step: usize::MAX,
        broken: false,
    };
    assert_eq!(failure(source, options).await.1, Some(expected));
}

#[tokio::test]
async fn a_failed_source_has_no_position() {
    let source = Steps {
        rest: b"[{\"@id\":",
        step: 4,
        broken: true,
    };
    let (error, position) = failure(source, options()).await;
    assert!(matches!(error, DecodeError::Io(_)));
    assert_eq!(position, None);
}

/// What else is in the document does not change the label of `_:x`, and no
/// two nodes share one.
#[tokio::test]
async fn a_labelled_node_keeps_its_label() {
    async fn subject(before: &str, name: &str) -> String {
        let json = format!(r#"[{before}{{"@id":"_:{name}","ex:p":"o"}}]"#);
        let options = ReadOptions::new(Iri::parse_owned("urn:test:document".to_owned()).unwrap());
        let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
        let mut last = None;
        while let Some(quad) = reader.next_quad().await.unwrap() {
            last = Some(quad);
        }
        match last.unwrap().triple().subject() {
            Subject::BlankNode(id) => {
                assert!(reader.blank_node_origin(id).is_labelled());
                id.label().to_owned()
            }
            other => panic!("{other:?}"),
        }
    }
    let mut labels = std::collections::HashSet::new();
    for name in ["x", "g0", "0", "78", "x78", "a.b", "é", "a b"] {
        let label = subject("", name).await;
        let after = r#"{"@id":"_:other","ex:p":"o"},{"ex:p":"o"},"#;
        assert_eq!(label, subject(after, name).await);
        assert!(label.bytes().all(|byte| byte.is_ascii_alphanumeric()));
        assert!(labels.insert(label), "{name}");
    }
}

#[tokio::test]
async fn the_position_follows_the_items_read() {
    let first = "[\n{\"@id\":\"ex:a\",\"ex:p\":[1,2]}";
    let json = format!("{first},\n\n{{\"@id\":\"ex:b\",\"ex:p\":1}}\n]");
    for budget in [512, 4096] {
        let mut options =
            ReadOptions::new(Iri::parse_owned("urn:test:document".to_owned()).unwrap());
        options.limits = rdf_jsonld_codec::ReadLimits::default()
            .with_memory_budget(rdf_jsonld_codec::MemoryBudget::new(budget))
            .unwrap();
        let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
        let mut seen = Vec::new();
        while reader.next_quad().await.unwrap().is_some() {
            let position = reader.position();
            seen.push((position.line().get(), position.byte_offset()));
        }
        let (first, second) = (first.len() as u64, json.len() as u64 - 2);
        assert_eq!(seen, [(2, first), (2, first), (4, second)]);
    }
}
