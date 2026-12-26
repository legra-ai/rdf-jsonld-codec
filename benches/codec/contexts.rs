//! The peak heap of contexts that nest and are all in use.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdReader, ReadLimits, ReadOptions, ResourceLimit};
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

/// Nodes in one another whose contexts make a text longer at each level, so
/// that it has the square of the length of the document.
fn growing(levels: usize) -> String {
    let open = format!(
        r#"{{"@context":{{"@vocab":"{}"}},"urn:p":"#,
        "v".repeat(1000)
    );
    format!(
        r#"{{"@context":{{"@vocab":"urn:"}},"urn:q":{}1{}}}"#,
        open.repeat(levels),
        "}".repeat(levels)
    )
}

/// One context with `terms` terms.
fn flat(terms: usize) -> String {
    let terms: Vec<String> = (0..terms)
        .map(|term| format!(r#""{term:x}":"u:""#))
        .collect();
    format!(r#"{{"@context":{{{}}},"urn:p":1}}"#, terms.join(","))
}

/// The number of statements, or `None` when the contexts need too much.
fn read(runtime: &Runtime, document: &str) -> Option<usize> {
    let scope = Iri::parse_owned("urn:contexts".to_owned()).expect("an IRI");
    let mut options = ReadOptions::new(scope);
    options.limits = ReadLimits::default()
        .with_max_depth(NonZeroUsize::MAX)
        .with_max_context_terms(NonZeroUsize::MAX);
    runtime.block_on(async {
        let mut reader = JsonLdReader::new(document.as_bytes(), options).expect("options");
        let mut quads = 0;
        loop {
            match reader.next_quad().await {
                Ok(Some(_)) => quads += 1,
                Ok(None) => return Some(quads),
                Err(DecodeError::ResourceLimit(ResourceLimit::ContextBytes { .. })) => return None,
                Err(error) => panic!("{error}"),
            }
        }
    })
}

/// The heap must grow with the document, not with the square of its depth.
pub fn check(allocator: &PeakAllocator, runtime: &Runtime) {
    for (levels, terms) in [(1024, 1), (2048, 1), (1024, 10), (2048, 10), (512, 50)] {
        let document = document(levels, terms);
        // A definition takes about ten times its text, and each level a
        // few nodes of the tree and the expansion of its node.
        let most = 25 * document.len() + 4096 * levels;
        let name = format!("{levels} levels of {terms} terms");
        check_one(allocator, runtime, &name, &document, Some(levels), most);
    }
    for terms in [50_000, 200_000] {
        let document = flat(terms);
        let name = format!("{terms} terms");
        check_one(
            allocator,
            runtime,
            &name,
            &document,
            Some(1),
            60 * document.len(),
        );
    }
    for levels in [250, 1000, 4000] {
        let document = growing(levels);
        // The default limit on contexts, and the item.
        let most = (16 << 20) + (32 + 4) * document.len() + 4096 * levels;
        let name = format!("{levels} levels that grow");
        check_one(allocator, runtime, &name, &document, None, most);
    }
}

fn check_one(
    allocator: &PeakAllocator,
    runtime: &Runtime,
    name: &str,
    document: &str,
    quads: Option<usize>,
    most: usize,
) {
    let peak = allocator.peak_of(|| assert_eq!(read(runtime, document), quads));
    println!(
        "contexts: {name}, {} bytes: peak heap {:.1} MiB",
        document.len(),
        peak as f64 / (1 << 20) as f64
    );
    assert!(peak <= most, "{peak} bytes, more than {most}");
}
