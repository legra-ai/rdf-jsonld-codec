//! The peak heap of contexts that nest and are all in use.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{JsonLdReader, ReadLimits, ReadOptions};
use std::num::NonZeroUsize;
use tokio::runtime::Runtime;

use crate::measure::PeakAllocator;

/// Each of `levels` nodes has a context with `terms` terms of its own.
fn document(levels: usize, terms: usize) -> String {
    let nodes: String = (0..levels)
        .map(|level| {
            let context: Vec<String> = (0..terms)
                .map(|term| format!(r#""p{level}_{term}":"urn:p{level}_{term}""#))
                .collect();
            format!(r#"{{"@context":{{{}}},"p{level}_0":"#, context.join(","))
        })
        .collect();
    format!("{nodes}1{}", "}".repeat(levels))
}

fn read(runtime: &Runtime, document: &str) -> usize {
    let scope = Iri::parse_owned("urn:contexts".to_owned()).expect("an IRI");
    let mut options = ReadOptions::new(scope);
    options.limits = ReadLimits::default()
        .with_max_depth(NonZeroUsize::MAX)
        .with_max_context_terms(NonZeroUsize::MAX);
    runtime.block_on(async {
        let mut reader = JsonLdReader::new(document.as_bytes(), options).expect("options");
        let mut quads = 0;
        while reader.next_quad().await.expect("a statement").is_some() {
            quads += 1;
        }
        quads
    })
}

/// The heap must grow with the document, not with the square of its depth.
pub fn check(allocator: &PeakAllocator, runtime: &Runtime) {
    for (levels, terms) in [(1024, 1), (2048, 1), (1024, 10), (2048, 10), (512, 50)] {
        let document = document(levels, terms);
        let peak = allocator.peak_of(|| assert_eq!(read(runtime, &document), levels));
        println!(
            "contexts: {levels} levels of {terms} terms, {} bytes: peak heap {:.1} MiB",
            document.len(),
            peak as f64 / (1 << 20) as f64
        );
        // A definition takes about ten times its text, and each level a
        // few nodes of the tree and the expansion of its node.
        let most = 25 * document.len() + 4096 * levels;
        assert!(peak <= most, "{peak} bytes, more than {most}");
    }
}
