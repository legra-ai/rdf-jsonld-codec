//! The peak heap of one long text that many parts of a document use.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DataLoss, DecodeError, InputForm, JsonLdReader, ReadOptions, ResourceLimit,
};
use tokio::runtime::Runtime;

use crate::measure::PeakAllocator;

const MIB: usize = 1 << 20;
/// Bytes of the long text.
const LONG: usize = 500_000;

/// How a document may be read.
#[derive(Clone, Copy)]
enum Heap {
    /// In heap for a few copies of the document.
    Shared,
    /// As `Shared`, when the members of `@graph` are read one by one.
    Streamed,
    /// Up to the default limit on the text that expansion adds.
    Limited,
}

impl Heap {
    const fn most(self, document: usize) -> usize {
        match self {
            Self::Shared | Self::Streamed => 9 * document + MIB,
            Self::Limited => 16 * MIB + (32 + 9) * document + MIB,
        }
    }
}

/// `number` copies of `text` with their index in the place of `#`.
fn repeat(number: usize, text: &str) -> String {
    let copies: Vec<String> = (0..number)
        .map(|index| text.replace('#', &index.to_string()))
        .collect();
    copies.join(",")
}

fn documents() -> Vec<(&'static str, Heap, String)> {
    let long = "v".repeat(LONG);
    let map = |definition: &str, item: &str| {
        let items = repeat(400, item);
        format!(
            r#"{{"@context":{{"p":{{"@id":"urn:p","@container":{definition}}}}},"p":{{"urn:{long}":[{items}]}}}}"#
        )
    };
    let values = |context: &str, item: &str| {
        let items = repeat(400, item);
        format!(r#"{{"@context":{{{context}}},"p":[{items}]}}"#)
    };
    let members = |context: &str, member: &str| format!("{{{context},{}}}", repeat(400, member));
    let vocab = format!(r#""@context":{{"@vocab":"urn:{long}"}}"#);
    let node = r#"{"urn:q":#}"#;
    vec![
        (
            "language",
            Heap::Shared,
            values(&format!(r#""p":"urn:p","@language":"{long}""#), r#""a#""#),
        ),
        (
            "datatype",
            Heap::Shared,
            values(
                &format!(r#""p":{{"@id":"urn:p","@type":"urn:{long}"}}"#),
                r#""a#""#,
            ),
        ),
        (
            "one type",
            Heap::Shared,
            values(
                &format!(r#""p":"urn:p","T":"urn:{long}""#),
                r#"{"@type":"T"}"#,
            ),
        ),
        ("index map", Heap::Shared, map(r#""@index""#, r#""a#""#)),
        (
            "property index",
            Heap::Shared,
            map(r#""@index","@index":"urn:i""#, node),
        ),
        ("id map", Heap::Shared, map(r#""@id""#, node)),
        ("type map", Heap::Shared, map(r#""@type""#, node)),
        (
            "language map",
            Heap::Shared,
            map(r#""@language""#, r#""a#""#),
        ),
        (
            "nested property",
            Heap::Shared,
            format!(
                r#"{{"@context":{{"p":"urn:{long}"}},"@graph":[{}1{}]}}"#,
                r#"{"p":[1,"#.repeat(120),
                ",2]}".repeat(120)
            ),
        ),
        (
            "one name with a prefix",
            Heap::Shared,
            format!(
                r#"{{"@context":{{"x":"urn:{long}:"}},"@graph":[{}]}}"#,
                repeat(400, r#"{"x:a":#}"#)
            ),
        ),
        (
            "vocabulary of a stream",
            Heap::Streamed,
            format!(
                r#"{{{vocab},"@graph":[{}]}}"#,
                repeat(1000, r##"{"a#":1}"##)
            ),
        ),
        (
            "empty graphs",
            Heap::Streamed,
            format!(
                r#"{{"@context":{{"@base":"http://e/{long}/"}},"@graph":[{}]}}"#,
                repeat(1000, r##"{"@id":"a#","@graph":[]}"##)
            ),
        ),
        ("vocabulary", Heap::Limited, members(&vocab, r##""a#":1"##)),
        (
            "types",
            Heap::Limited,
            format!(r#"{{{vocab},"@type":[{}]}}"#, repeat(400, r##""a#""##)),
        ),
        (
            "prefix",
            Heap::Limited,
            members(
                &format!(r#""@context":{{"p":"urn:{long}:"}}"#),
                r##""p:a#":1"##,
            ),
        ),
        (
            "base",
            Heap::Limited,
            values(
                &format!(r#""p":"urn:p","@base":"http://e/{long}/""#),
                r##"{"@id":"a#"}"##,
            ),
        ),
    ]
}

/// Read `document` to its end or to a limit or loss.
fn read(runtime: &Runtime, document: &str, heap: Heap) {
    let scope = Iri::parse_owned("urn:long-text".to_owned()).expect("an IRI");
    let mut options = ReadOptions::new(scope);
    if let Heap::Streamed = heap {
        options.form = InputForm::Streaming;
        options.data_loss = DataLoss::Refuse;
    }
    runtime.block_on(async {
        let mut reader = JsonLdReader::new(document.as_bytes(), options).expect("options");
        loop {
            match reader.next_quad().await {
                Ok(Some(_)) => {}
                Ok(None)
                | Err(DecodeError::DataLoss(_))
                | Err(DecodeError::ResourceLimit(ResourceLimit::ExpandedBytes { .. })) => break,
                Err(error) => panic!("{error}"),
            }
        }
    });
}

/// The heap must not hold the long text once for each of its uses.
pub fn check(allocator: &PeakAllocator, runtime: &Runtime) {
    for (name, heap, document) in documents() {
        let peak = allocator.peak_of(|| read(runtime, &document, heap));
        println!(
            "long text, {name}: {} bytes: peak heap {:.1} MiB",
            document.len(),
            peak as f64 / MIB as f64
        );
        let most = heap.most(document.len());
        assert!(peak <= most, "{peak} bytes, more than {most}");
    }
}
