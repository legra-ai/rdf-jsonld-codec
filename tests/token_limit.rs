//! A token over the limit is refused, and never read as a shorter one.

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdReader, JsonSyntaxError, ReadLimits, ReadOptions};
use tokio::io::{AsyncRead, ReadBuf};

const LIMIT: usize = 100;

/// Gives at most `size` bytes at a time.
struct Drops<'a> {
    rest: &'a [u8],
    size: usize,
}

impl AsyncRead for Drops<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let count = self.rest.len().min(self.size).min(buffer.remaining());
        let (part, rest) = self.rest.split_at(count);
        buffer.put_slice(part);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

/// What comes out of `text`: the quads as text, and how reading ended.
struct Outcome {
    quads: Vec<String>,
    /// The error and its byte.
    failure: Option<(DecodeError, Option<u64>)>,
}

impl Outcome {
    async fn of(text: &str, size: usize) -> Self {
        let scope = Iri::parse_owned("urn:token-limit".to_owned()).unwrap();
        let mut options = ReadOptions::new(scope);
        let limit = NonZeroUsize::new(LIMIT).unwrap();
        options.limits = ReadLimits::default().with_max_value_bytes(limit);
        let source = Drops {
            rest: text.as_bytes(),
            size,
        };
        let mut reader = JsonLdReader::new(source, options).unwrap();
        let mut quads = Vec::new();
        let failure = loop {
            match reader.next_quad().await {
                Ok(Some(quad)) => quads.push(format!("{quad:?}")),
                Ok(None) => break None,
                Err(error) => {
                    let place = reader.error_position();
                    break Some((error, place.map(|at| at.byte_offset())));
                }
            }
        };
        Self { quads, failure }
    }
}

/// Documents with a place for a value. The first statement of some is
/// complete before the value.
const SHAPES: [&str; 7] = [
    r#"{"@id":"urn:s","urn:p":VALUE}"#,
    r#"{"@id":"urn:s","urn:p":{"@value":VALUE}}"#,
    r#"{"@id":"urn:s","urn:p":{"@list":[VALUE,1]}}"#,
    r#"{"@id":"urn:s","urn:p":{"@list":[1,VALUE]}}"#,
    r#"{"@id":"urn:s","urn:p":{"@type":"@json","@value":{"a":[VALUE]}}}"#,
    r#"[{"@id":"urn:s","urn:p":true},{"@id":"urn:s","urn:p":VALUE}]"#,
    r#"{"@context":{},"@graph":[{"@id":"urn:s","urn:p":true},{"@id":"urn:s","urn:p":VALUE}]}"#,
];

async fn refused(value: &str) -> Vec<String> {
    let mut faults = Vec::new();
    for shape in SHAPES {
        let place = shape.find("VALUE").unwrap() as u64;
        let text = shape.replace("VALUE", value);
        for size in [usize::MAX, 1] {
            let outcome = Outcome::of(&text, size).await;
            let before = usize::from(shape.contains("true"));
            let is_wrong = outcome.quads.len() > before
                || outcome.quads.iter().any(|quad| !quad.contains("true"));
            let is_refused = matches!(
                &outcome.failure,
                Some((DecodeError::Json(JsonSyntaxError::ValueLimit { limit: LIMIT }), Some(at)))
                    if *at == place
            );
            if is_wrong || !is_refused {
                let Outcome { quads, failure } = outcome;
                faults.push(format!(
                    "{shape} by {size}: wrong quads: {is_wrong}, {} quads, ended with {failure:?}, value at {place}",
                    quads.len()
                ));
            }
        }
    }
    faults
}

#[tokio::test]
async fn a_long_number_is_refused_where_it_is() {
    let mut faults = Vec::new();
    for number in [
        "1".repeat(LIMIT + 1),
        "1".repeat(LIMIT + 3),
        "1".repeat(5000),
        format!("0.{}", "1".repeat(5000)),
    ] {
        faults.extend(refused(&number).await);
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[tokio::test]
async fn a_long_string_is_refused_where_it_is() {
    let mut faults = Vec::new();
    for string in ["x".repeat(LIMIT + 1), r"\n".repeat(LIMIT), "x".repeat(5000)] {
        faults.extend(refused(&format!("\"{string}\"")).await);
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
