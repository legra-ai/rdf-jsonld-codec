//! The peak heap of one long string, name or number.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{JsonLdReader, ReadLimits, ReadOptions};
use tokio::runtime::Runtime;

use crate::measure::PeakAllocator;

/// Bytes of the token.
const LONG: usize = 4_000_000;

fn read(runtime: &Runtime, document: &str) {
    let scope = Iri::parse_owned("urn:long-token".to_owned()).expect("an IRI");
    let mut options = ReadOptions::new(scope);
    options.limits = ReadLimits::default().with_max_value_bytes(NonZeroUsize::MAX);
    runtime.block_on(async {
        let mut reader = JsonLdReader::new(document.as_bytes(), options).expect("options");
        assert!(reader.next_quad().await.expect("a statement").is_some());
        assert!(reader.next_quad().await.expect("the end").is_none());
    });
}

/// The window must grow with the token, and not by far more than it needs.
/// Beside it, a token is there as text up to three times: read, expanded and
/// in the canonical form of a JSON literal.
pub fn check(allocator: &PeakAllocator, runtime: &Runtime) {
    let of = |unit: &str| unit.repeat(LONG / unit.len());
    let documents = [
        ("plain", format!(r#"{{"urn:p":"{}"}}"#, of("x"))),
        ("line ends", format!(r#"{{"urn:p":"{}"}}"#, of(r"\n"))),
        ("one escape", format!(r#"{{"urn:p":"\n{}"}}"#, of("x"))),
        (
            "JSON literal",
            format!(
                r#"{{"urn:p":{{"@type":"@json","@value":["{}"]}}}}"#,
                of("x")
            ),
        ),
        ("name left out", format!(r#"{{"{}":1,"urn:p":1}}"#, of("x"))),
    ];
    for (name, document) in documents {
        let peak = allocator.peak_of(|| read(runtime, &document));
        let times = peak as f64 / document.len() as f64;
        println!("long token, {name}: peak heap {times:.2} times the document");
        assert!(times <= 4.25, "{peak} bytes");
    }
}
