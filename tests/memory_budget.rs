//! Reading under every memory budget: same quads, same promptness.

use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    InputForm, JsonLdReader, MemoryBudget, ReadLimits, ReadOptions, ReaderBuffers,
};
use rdf_structural_model::Quad;
use tokio::io::{AsyncRead, ReadBuf};

/// Budgets from the minimum to far beyond every document below.
fn budgets() -> impl Iterator<Item = MemoryBudget> {
    let minimum = ReadLimits::MINIMUM_MEMORY_BUDGET.bytes();
    [minimum, minimum + 1, 1024, 4096, 1 << 16, 1 << 20]
        .into_iter()
        .map(MemoryBudget::new)
        .chain([ReadLimits::DEFAULT_MEMORY_BUDGET])
}

fn options(budget: MemoryBudget, form: InputForm) -> ReadOptions {
    ReadOptions {
        form,
        limits: ReadLimits::default().with_memory_budget(budget).unwrap(),
        ..ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    }
}

/// Delivers the released bytes, then stays pending; counts its polls.
struct Stalling<'a> {
    released: &'a [u8],
    polls: usize,
}

impl<'a> Stalling<'a> {
    fn new(released: &'a str) -> Self {
        Self {
            released: released.as_bytes(),
            polls: 0,
        }
    }
}

impl AsyncRead for &mut Stalling<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.polls += 1;
        if self.released.is_empty() {
            return Poll::Pending;
        }
        let count = self.released.len().min(buffer.remaining());
        let (now, rest) = self.released.split_at(count);
        buffer.put_slice(now);
        self.released = rest;
        Poll::Ready(Ok(()))
    }
}

const NODE: &str = r#"{"@id":"urn:s","urn:p":["a","b"]}"#;

/// Unfinished documents, each with the quads its bytes complete.
fn unfinished() -> Vec<(InputForm, String, usize)> {
    let mut documents = vec![(InputForm::General, NODE.to_owned(), 2)];
    for form in [InputForm::General, InputForm::Streaming] {
        documents.push((form, format!("[{NODE}"), 2));
        documents.push((form, format!("[{NODE},{NODE},{{\"@id\":"), 4));
    }
    let graph = format!(r#"{{"@context":{{"q":"urn:q"}},"@graph":[{NODE},{NODE}"#);
    documents.push((InputForm::Streaming, graph, 4));
    documents
}

#[test]
fn a_quad_is_returned_once_its_bytes_have_arrived() {
    for budget in budgets() {
        // New buffers, then buffers whose window has grown to the budget.
        let mut buffers = ReaderBuffers::new();
        for _ in 0..2 {
            for (form, document, quads) in unfinished() {
                let mut source = Stalling::new(&document);
                let options = options(budget, form);
                let mut reader = JsonLdReader::with_buffers(&mut source, options, buffers).unwrap();
                let mut cx = Context::from_waker(Waker::noop());
                for _ in 0..quads {
                    let pull = pin!(reader.next_quad()).poll(&mut cx);
                    assert!(
                        matches!(pull, Poll::Ready(Ok(Some(_)))),
                        "{budget:?} withheld a quad that had arrived: {document}"
                    );
                }
                assert!(pin!(reader.next_quad()).poll(&mut cx).is_pending());
                buffers = reader.into_buffers();
            }
            let long = format!("[{NODE}{}]", " ".repeat(1 << 21));
            let mut source = long.as_bytes();
            let options = options(budget, InputForm::General);
            let mut reader = JsonLdReader::with_buffers(&mut source, options, buffers).unwrap();
            let mut cx = Context::from_waker(Waker::noop());
            while let Poll::Ready(Ok(Some(_))) = pin!(reader.next_quad()).poll(&mut cx) {}
            buffers = reader.into_buffers();
        }
    }
}

#[test]
fn the_source_is_read_only_while_polled() {
    for budget in budgets() {
        let document = format!("[{NODE}");
        let mut source = Stalling::new(&document);
        let mut reader =
            JsonLdReader::new(&mut source, options(budget, InputForm::General)).unwrap();
        drop(reader.next_quad());
        let mut cx = Context::from_waker(Waker::noop());
        assert!(pin!(reader.next_quad()).poll(&mut cx).is_ready());
        assert!(pin!(reader.next_quad()).poll(&mut cx).is_ready());
        drop(reader);
        // The document fits in one read of any budget.
        assert_eq!(source.polls, 1, "{budget:?}");
    }
}

async fn read_all(document: &str, options: ReadOptions) -> Vec<Quad> {
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut quads = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        quads.push(quad);
    }
    quads
}

#[tokio::test]
async fn every_budget_reads_the_same_quads() {
    // Strings longer than the small windows, so that tokens outgrow them.
    let nodes: Vec<String> = (0..60)
        .map(|index| {
            let long = "xé".repeat(if index % 7 == 0 { 5000 } else { index });
            format!(r#"{{"@id":"urn:s{index}","urn:p{index}":["{long}",{index}.5,"\u00fc"]}}"#)
        })
        .collect();
    let document = format!("[{}]", nodes.join(" , "));
    for form in [InputForm::General, InputForm::Streaming] {
        let default = options(ReadLimits::DEFAULT_MEMORY_BUDGET, form);
        let expected = read_all(&document, default).await;
        assert_eq!(expected.len(), 60 * 3);
        for budget in budgets() {
            assert_eq!(
                read_all(&document, options(budget, form)).await,
                expected,
                "{budget:?}"
            );
        }
    }
}

#[test]
fn a_budget_below_the_minimum_is_a_typed_error() {
    let budget = MemoryBudget::new(ReadLimits::MINIMUM_MEMORY_BUDGET.bytes() - 1);
    let error = ReadLimits::default()
        .with_memory_budget(budget)
        .unwrap_err();
    assert_eq!(error.requested(), budget);
    assert_eq!(error.minimum(), ReadLimits::MINIMUM_MEMORY_BUDGET);
}
