//! Throughput and peak heap of the asynchronous reader (toRdf) and writer
//! (fromRdf) against the Rust JSON-LD crates: oxjsonld, json-ld, sophia_jsonld,
//! oxixml-jsonld and jsonld (the json-ld fork; toRdf only). The competitors
//! are comparison-only dev-dependencies.
//!
//! The name of a reading operation says which mode the readers were in:
//! `streaming` relies on the order of the streaming form, `general` does not.
//! Only readers in the same mode are compared.
//!
//! Run with `cargo bench --bench codec`. `BENCH_NODES` sets the corpus size;
//! without `--bench`, as under `cargo test`, a small corpus runs as a smoke
//! test. `BENCH_RESULTS=<path>` writes one TSV row per subject for
//! `scripts/competitor_watch.py`. `BENCH_SUBJECT=<index>` runs only that
//! subject repeatedly, for a profiler. The peak heap of nested contexts and
//! of long texts and tokens is checked against a bound first.

mod contexts;
mod corpus;
mod long_text;
mod long_token;
mod measure;
mod read;
mod sink;
mod subjects;
mod write;

use corpus::Workload;
use measure::{Measurement, PeakAllocator};
use rdf_jsonld_codec::InputForm;
use subjects::Subject;
use tokio::runtime::Runtime;
use write::Quads;

#[global_allocator]
static ALLOCATOR: PeakAllocator = PeakAllocator::new();

fn profile(runtime: &Runtime, subject: Subject, workload: &Workload) {
    if Subject::readers(workload.form).contains(&subject) {
        for _ in 0..10 {
            subject.read(runtime, workload);
        }
        return;
    }
    let quads = Quads::decode(runtime, workload);
    for _ in 0..10 {
        subject.write(runtime, &quads);
    }
}

/// Every reader with the workload's mode on `workload`; all must read the same number of quads.
fn readers(runtime: &Runtime, workload: &Workload) -> Vec<Measurement> {
    let rows: Vec<Measurement> = Subject::readers(workload.form)
        .iter()
        .map(|&subject| {
            Measurement::take(
                &ALLOCATOR,
                workload.operation(),
                subject,
                workload.bytes.len(),
                || subject.read(runtime, workload),
            )
        })
        .collect();
    for row in &rows {
        assert_eq!(
            row.quads, rows[0].quads,
            "the readers disagree on quad count"
        );
    }
    rows
}

/// Every writer on the same decoded quads; all outputs must read back alike.
fn writers(runtime: &Runtime, workload: &Workload) -> Vec<Measurement> {
    let quads = Quads::decode(runtime, workload);
    Subject::WRITERS
        .into_iter()
        .map(|subject| {
            let written = subject.written_quads(runtime, &quads);
            assert_eq!(
                written,
                quads.len(),
                "{} output reads back differently",
                subject.name()
            );
            Measurement::take(&ALLOCATOR, "write", subject, workload.bytes.len(), || {
                subject.write(runtime, &quads);
                quads.len()
            })
        })
        .collect()
}

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("tokio current-thread runtime");
    let count = corpus::node_count();
    let graph = Workload::graph(count);
    if let Some(subject) = Subject::from_env() {
        profile(&runtime, subject, &graph.in_form(InputForm::General));
        return;
    }
    contexts::check(&ALLOCATOR, &runtime);
    long_text::check(&ALLOCATOR, &runtime);
    long_token::check(&ALLOCATOR, &runtime);
    let array = Workload::array(count);
    println!(
        "corpus: {count} nodes, {} and {} bytes",
        graph.bytes.len(),
        array.bytes.len()
    );
    println!("{}", Measurement::HEADER);
    let mut rows = writers(&runtime, &graph);
    for workload in [graph, array] {
        rows.extend(readers(&runtime, &workload));
        rows.extend(readers(&runtime, &workload.in_form(InputForm::General)));
    }
    for row in &rows {
        println!("{row}");
    }
    if let Some(path) = std::env::var_os("BENCH_RESULTS") {
        let tsv: String = std::iter::once(Measurement::TSV_HEADER.to_owned())
            .chain(rows.iter().map(Measurement::tsv))
            .collect();
        std::fs::write(path, tsv).expect("write BENCH_RESULTS");
    }
}
