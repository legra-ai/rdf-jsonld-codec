//! Expansion on a blocking thread, driven step by step by the async reader.
//!
//! The published expansion engine loads contexts through a synchronous
//! callback. It therefore runs on Tokio's blocking pool. Every input chunk,
//! context load, and result crosses a one-slot channel and is served by the
//! pending `next_quad` call, so the source and the loader advance only on
//! demand and no async worker thread ever blocks.

use std::io::{self, Read};
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, PoisonError};

use iri_rfc3987::Iri;
use oxjsonld::{
    JsonLdLoadDocumentOptions, JsonLdParseError, JsonLdParser, JsonLdProfile, JsonLdRemoteDocument,
};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::mpsc;

use crate::context::{
    ContextLoadError, ContextResolver, DocumentLoader, DocumentRequest, RequestProfile,
    ResolvedContext,
};
use crate::limit::LimitedInput;

/// Largest input chunk handed to the engine per request.
const CHUNK: usize = 8 * 1024;

enum Demand {
    Bytes(usize),
    Context(Option<DocumentRequest>),
    Item(Result<oxrdf::Quad, JsonLdParseError>),
    End,
}

enum Supply {
    Bytes(io::Result<Vec<u8>>),
    Context(Option<Arc<ResolvedContext>>),
}

/// The engine thread's half of the one-slot rendezvous.
struct Link {
    demands: mpsc::Sender<Demand>,
    supplies: Mutex<mpsc::Receiver<Supply>>,
}

impl Link {
    fn exchange(&self, demand: Demand) -> Option<Supply> {
        self.demands.blocking_send(demand).ok()?;
        self.supplies
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .blocking_recv()
    }

    fn load(&self, url: &str, options: &JsonLdLoadDocumentOptions) -> Option<JsonLdRemoteDocument> {
        let profile = if options.request_profile.contains(JsonLdProfile::Context) {
            RequestProfile::Context
        } else {
            RequestProfile::Document
        };
        let request = Iri::parse_owned(url.to_owned())
            .ok()
            .map(|url| DocumentRequest::new(url, profile));
        let Some(Supply::Context(Some(context))) = self.exchange(Demand::Context(request)) else {
            return None;
        };
        Some(JsonLdRemoteDocument {
            document: context.body().to_vec(),
            document_url: context.document_url().as_str().to_owned(),
        })
    }
}

struct EngineInput(Arc<Link>);

impl Read for EngineInput {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        match self.0.exchange(Demand::Bytes(buffer.len().min(CHUNK))) {
            Some(Supply::Bytes(Ok(chunk))) => {
                buffer[..chunk.len()].copy_from_slice(&chunk);
                Ok(chunk.len())
            }
            Some(Supply::Bytes(Err(error))) => Err(error),
            _ => Err(io::Error::from(io::ErrorKind::BrokenPipe)),
        }
    }
}

/// What the async side must do next for the engine thread.
pub(crate) enum Step {
    Quad(oxrdf::Quad),
    Failed(JsonLdParseError, Option<(String, ContextLoadError)>),
    End,
    Stopped,
}

/// The async side: owns the source, the resolver, and the per-document budget.
pub(crate) struct ExpansionWorker<R, L> {
    parser: Option<JsonLdParser>,
    input: LimitedInput<R>,
    resolver: ContextResolver<L>,
    demands: Option<mpsc::Receiver<Demand>>,
    supplies: Option<mpsc::Sender<Supply>>,
    loads: usize,
    failure: Option<(String, ContextLoadError)>,
}

impl<R: AsyncRead + Unpin, L: DocumentLoader> ExpansionWorker<R, L> {
    pub(crate) fn new(
        parser: JsonLdParser,
        input: LimitedInput<R>,
        resolver: ContextResolver<L>,
    ) -> Self {
        Self {
            parser: Some(parser),
            input,
            resolver,
            demands: None,
            supplies: None,
            loads: 0,
            failure: None,
        }
    }

    /// Serve engine demands until it yields a result.
    pub(crate) async fn step(&mut self) -> Step {
        self.start();
        loop {
            let Some(demands) = self.demands.as_mut() else {
                return Step::Stopped;
            };
            let Some(demand) = demands.recv().await else {
                return Step::Stopped;
            };
            if let Some(step) = self.serve(demand).await {
                return step;
            }
        }
    }

    fn start(&mut self) {
        let Some(parser) = self.parser.take() else {
            return;
        };
        let (demand_tx, demand_rx) = mpsc::channel(1);
        let (supply_tx, supply_rx) = mpsc::channel(1);
        let link = Arc::new(Link {
            demands: demand_tx,
            supplies: Mutex::new(supply_rx),
        });
        self.demands = Some(demand_rx);
        self.supplies = Some(supply_tx);
        drop(tokio::task::spawn_blocking(move || Self::run(parser, link)));
    }

    fn run(parser: JsonLdParser, link: Arc<Link>) {
        let loader = AssertUnwindSafe(Arc::clone(&link));
        let items = parser
            .for_reader(EngineInput(Arc::clone(&link)))
            .with_load_document_callback(move |url, options| {
                loader
                    .load(url, options)
                    .ok_or_else(|| "the context resolver refused the request".into())
            });
        for item in items {
            if link.demands.blocking_send(Demand::Item(item)).is_err() {
                return;
            }
        }
        // A closed channel means the reader was dropped; nothing to report.
        link.demands.blocking_send(Demand::End).ok();
    }

    async fn serve(&mut self, demand: Demand) -> Option<Step> {
        let supply = match demand {
            Demand::Item(Ok(quad)) => return Some(Step::Quad(quad)),
            Demand::Item(Err(error)) => return Some(Step::Failed(error, self.failure.take())),
            Demand::End => return Some(Step::End),
            Demand::Bytes(size) => {
                let mut chunk = vec![0; size];
                Supply::Bytes(self.input.read(&mut chunk).await.map(|count| {
                    chunk.truncate(count);
                    chunk
                }))
            }
            Demand::Context(request) => Supply::Context(self.resolve(request).await),
        };
        let delivered = match &self.supplies {
            Some(supplies) => supplies.send(supply).await.is_ok(),
            None => false,
        };
        (!delivered).then_some(Step::Stopped)
    }

    async fn resolve(&mut self, request: Option<DocumentRequest>) -> Option<Arc<ResolvedContext>> {
        let Some(request) = request else {
            self.failure = Some((String::new(), ContextLoadError::InvalidRequest));
            return None;
        };
        let limit = self.resolver.limits().max_loads_per_document().get();
        let outcome = if self.loads == limit {
            Err(ContextLoadError::LoadLimit { limit })
        } else {
            self.loads += 1;
            self.resolver.resolve(&request).await
        };
        outcome
            .map_err(|error| self.failure = Some((request.url().as_str().to_owned(), error)))
            .ok()
    }
}
