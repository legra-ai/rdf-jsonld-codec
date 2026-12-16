//! Throughput, peak heap and allocations of the native reader and writer
//! against oxjsonld.
//!
//! Run with `cargo bench --bench codec`. oxjsonld is a comparison-only
//! dev-dependency; it never reaches the library.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{InputForm, JsonLdReader, JsonLdWriter, ReadOptions, WriteOptions};
use rdf_structural_model::Quad;
use tokio::io::AsyncWrite;

/// Counts live and peak heap bytes.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        let live = LIVE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// One generated input shape.
struct Workload {
    name: &'static str,
    bytes: Vec<u8>,
    form: InputForm,
}

const CONTEXT: &str = r#"{"@vocab":"http://schema.org/","xsd":"http://www.w3.org/2001/XMLSchema#",
"knows":{"@type":"@id"},"birthDate":{"@type":"xsd:date"},"tags":{"@container":"@set"},
"name":{"@language":"en"}}"#;

fn person(index: usize) -> String {
    format!(
        r#"{{"@type":"Person","@id":"http://example.org/person/{index}","name":"Person {index}","birthDate":"1990-01-{day:02}","age":{age},"knows":["http://example.org/person/{next}"],"tags":["a","b"],"address":{{"@type":"PostalAddress","streetAddress":"{index} Main Street","postalCode":"{index:05}"}}}}"#,
        day = index % 28 + 1,
        age = index % 90,
        next = index + 1,
    )
}

impl Workload {
    fn graph(count: usize) -> Self {
        let members: Vec<String> = (0..count).map(person).collect();
        Self {
            name: "@context + @graph (streaming form)",
            bytes: format!(
                r#"{{"@context":{CONTEXT},"@graph":[{}]}}"#,
                members.join(",")
            )
            .into_bytes(),
            form: InputForm::Streaming,
        }
    }

    fn array(count: usize) -> Self {
        let members: Vec<String> = (0..count)
            .map(|index| {
                let body = person(index);
                format!(r#"{{"@context":{CONTEXT},{}"#, &body[1..])
            })
            .collect();
        Self {
            name: "array of nodes with embedded contexts",
            bytes: format!("[{}]", members.join(",")).into_bytes(),
            form: InputForm::General,
        }
    }
}

/// Elapsed time, quads and peak heap above the starting live bytes.
struct Measurement {
    elapsed: Duration,
    quads: usize,
    peak: usize,
    allocations: usize,
}

fn measure(run: impl FnOnce() -> usize) -> Measurement {
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let allocations = ALLOCATIONS.load(Ordering::Relaxed);
    let start = Instant::now();
    let quads = run();
    Measurement {
        elapsed: start.elapsed(),
        quads,
        peak: PEAK.load(Ordering::Relaxed) - base,
        allocations: ALLOCATIONS.load(Ordering::Relaxed) - allocations,
    }
}

impl Measurement {
    /// Keep the fastest time and the largest observed peak heap.
    fn keep_best(&mut self, other: Self) {
        self.peak = self.peak.max(other.peak);
        self.elapsed = self.elapsed.min(other.elapsed);
    }
}

const RUNS: usize = 9;

fn scope() -> Iri<String> {
    Iri::parse_owned("urn:bench".to_owned()).unwrap()
}

fn read_options(workload: &Workload) -> ReadOptions {
    let mut options = ReadOptions::new(scope());
    options.form = workload.form;
    options
}

fn native(runtime: &tokio::runtime::Runtime, workload: &Workload) -> usize {
    runtime.block_on(async {
        let mut reader =
            JsonLdReader::new(workload.bytes.as_slice(), read_options(workload)).unwrap();
        let mut quads = 0;
        while reader.next_quad().await.unwrap().is_some() {
            quads += 1;
        }
        quads
    })
}

fn oxjsonld(runtime: &tokio::runtime::Runtime, workload: &Workload) -> usize {
    runtime.block_on(async {
        let mut parser = oxjsonld::JsonLdParser::new();
        if workload.form == InputForm::Streaming {
            parser = parser.with_profile(oxjsonld::JsonLdProfile::Streaming);
        }
        let mut parser = parser.for_tokio_async_reader(workload.bytes.as_slice());
        let mut quads = 0;
        while let Some(quad) = parser.next().await {
            quad.unwrap();
            quads += 1;
        }
        quads
    })
}

/// The workload's quads, decoded once by each engine, for the writers.
struct WriterInput {
    native: Vec<Quad>,
    oxjsonld: Vec<oxrdf::Quad>,
}

impl WriterInput {
    fn decode(runtime: &tokio::runtime::Runtime, workload: &Workload) -> Self {
        runtime.block_on(async {
            let mut reader =
                JsonLdReader::new(workload.bytes.as_slice(), read_options(workload)).unwrap();
            let mut native = Vec::new();
            while let Some(quad) = reader.next_quad().await.unwrap() {
                native.push(quad);
            }
            let mut parser =
                oxjsonld::JsonLdParser::new().for_tokio_async_reader(workload.bytes.as_slice());
            let mut oxjsonld = Vec::new();
            while let Some(quad) = parser.next().await {
                oxjsonld.push(quad.unwrap());
            }
            Self { native, oxjsonld }
        })
    }
}

/// Bytes written; quads go to a sink that discards them.
fn native_writer(runtime: &tokio::runtime::Runtime, quads: &[Quad]) -> usize {
    runtime.block_on(async {
        let options = WriteOptions {
            scope: scope(),
            max_item_bytes: 1 << 24,
            use_rdf_type: false,
            use_native_types: false,
            rdf_direction: None,
        };
        let mut writer = JsonLdWriter::new(Counter::default(), options);
        for quad in quads {
            writer.write_quad(quad).await.unwrap();
        }
        writer.finish().await.unwrap().bytes
    })
}

fn oxjsonld_writer(runtime: &tokio::runtime::Runtime, quads: &[oxrdf::Quad]) -> usize {
    runtime.block_on(async {
        let mut serializer =
            oxjsonld::JsonLdSerializer::new().for_tokio_async_writer(Counter::default());
        for quad in quads {
            serializer.serialize_quad(quad).await.unwrap();
        }
        serializer.finish().await.unwrap().bytes
    })
}

/// An async sink that counts the bytes written to it.
#[derive(Default)]
struct Counter {
    bytes: usize,
}

impl AsyncWrite for Counter {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.bytes += buffer.len();
        Poll::Ready(Ok(buffer.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn report(engine: &str, bytes: usize, measurement: &Measurement) {
    let seconds = measurement.elapsed.as_secs_f64();
    println!(
        "  {engine:<9} {:>7.1} ms {:>6.1} MB/s {:>9.0} quads/s  peak heap {:>8.1} KiB  {:>5.1} allocations/quad",
        seconds * 1e3,
        bytes as f64 / seconds / 1e6,
        measurement.quads as f64 / seconds,
        measurement.peak as f64 / 1024.0,
        measurement.allocations as f64 / measurement.quads as f64,
    );
}

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let count = std::env::var("BENCH_NODES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(20_000);
    if std::env::var("BENCH_PROFILE_NATIVE").is_ok() {
        // Profiling aid: run only the native reader on the first workload.
        let workload = Workload::graph(count);
        for _ in 0..RUNS {
            native(&runtime, &workload);
        }
        return;
    }
    for workload in [Workload::graph(count), Workload::array(count)] {
        println!(
            "{} — {} nodes, {} bytes",
            workload.name,
            count,
            workload.bytes.len()
        );
        // Warm up both engines once before measuring.
        native(&runtime, &workload);
        oxjsonld(&runtime, &workload);
        // Interleave the engines so that machine load affects both alike.
        let mut ours = measure(|| native(&runtime, &workload));
        let mut theirs = measure(|| oxjsonld(&runtime, &workload));
        for _ in 1..RUNS {
            ours.keep_best(measure(|| native(&runtime, &workload)));
            theirs.keep_best(measure(|| oxjsonld(&runtime, &workload)));
        }
        assert_eq!(
            ours.quads, theirs.quads,
            "the engines disagree on quad count"
        );
        report("native", workload.bytes.len(), &ours);
        report("oxjsonld", workload.bytes.len(), &theirs);
    }
    let workload = Workload::graph(count);
    let input = WriterInput::decode(&runtime, &workload);
    // Warm up, and record each engine's output size.
    let sizes = (
        native_writer(&runtime, &input.native),
        oxjsonld_writer(&runtime, &input.oxjsonld),
    );
    let native_run = || {
        native_writer(&runtime, &input.native);
        input.native.len()
    };
    let oxjsonld_run = || {
        oxjsonld_writer(&runtime, &input.oxjsonld);
        input.oxjsonld.len()
    };
    let mut ours = measure(native_run);
    let mut theirs = measure(oxjsonld_run);
    for _ in 1..RUNS {
        ours.keep_best(measure(native_run));
        theirs.keep_best(measure(oxjsonld_run));
    }
    println!(
        "writer: the same {} quads to a counting sink",
        input.native.len()
    );
    report("native", sizes.0, &ours);
    report("oxjsonld", sizes.1, &theirs);
}
