//! What an item may have counts each name in it, at the top level too.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdReader, ReadLimits, ReadOptions, ResourceLimit};
use tokio::io::{AsyncRead, ReadBuf};

const MIB: usize = 1 << 20;

/// Gives at most `size` bytes at a time, and tells how many it gave.
struct Pieces<'a> {
    rest: &'a [u8],
    size: usize,
    given: Arc<AtomicUsize>,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let count = self.rest.len().min(self.size).min(buffer.remaining());
        let (now, later) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = later;
        self.given.fetch_add(count, Ordering::Relaxed);
        Poll::Ready(Ok(()))
    }
}

struct Outcome {
    /// The error and its byte in the document.
    failure: Option<(DecodeError, Option<u64>)>,
    /// The bytes that the reader took from its source.
    given: usize,
    /// The most memory it had.
    peak: usize,
}

impl Outcome {
    /// Read `document` in pieces of `size` bytes, with items of at most
    /// `limit` bytes and tokens of at most `token`.
    fn of(document: &str, size: usize, limit: usize, token: usize) -> Self {
        let nonzero = |value| NonZeroUsize::new(value).unwrap();
        let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
        options.limits = ReadLimits::default()
            .with_max_item_bytes(nonzero(limit))
            .with_max_value_bytes(nonzero(token));
        let given = Arc::new(AtomicUsize::new(0));
        let source = Pieces {
            rest: document.as_bytes(),
            size,
            given: Arc::clone(&given),
        };
        let runtime = tokio::runtime::Builder::new_current_thread().build();
        let runtime = runtime.unwrap();
        let mut failure = None;
        let cost = allocation_counter::measure(|| {
            runtime.block_on(async {
                let mut reader = JsonLdReader::new(source, options).unwrap();
                failure = loop {
                    match reader.lend_quad().await {
                        Ok(Some(_)) => {}
                        Ok(None) => break None,
                        Err(error) => {
                            let place = reader.error_position();
                            break Some((error, place.map(|place| place.byte_offset())));
                        }
                    }
                };
            });
        });
        Self {
            failure,
            given: given.load(Ordering::Relaxed),
            peak: usize::try_from(cost.bytes_max).unwrap(),
        }
    }

    /// Where the item is too large for `limit` bytes.
    fn too_large(&self, limit: usize) -> Option<usize> {
        match &self.failure {
            Some((DecodeError::ResourceLimit(ResourceLimit::ItemBytes { limit: at }), place))
                if *at == limit =>
            {
                Some(usize::try_from(place.unwrap()).unwrap())
            }
            _ => None,
        }
    }
}

/// What the text of an item counts: 16 bytes for each name, scalar and
/// bracket, and the text of strings. It has no escapes and one-digit numbers.
fn weight(text: &str) -> usize {
    let mut parts = text.split('"');
    let mut bytes = 0;
    while let Some(outside) = parts.next() {
        let tokens = outside
            .chars()
            .filter(|byte| "{}[]".contains(*byte) || byte.is_ascii_digit());
        bytes += 16 * tokens.count();
        if let Some(string) = parts.next() {
            bytes += 16 + string.len();
        }
    }
    bytes
}

/// `document`, of which `item` counts, is read with that limit, and with one
/// byte less it is refused at the start of `last`.
#[track_caller]
fn takes(document: &str, item: usize, last: &str) {
    let place = document.rfind(last).unwrap();
    for size in [usize::MAX, 7, 1] {
        let fits = Outcome::of(document, size, item, MIB);
        assert!(fits.failure.is_none(), "{document}: {:?}", fits.failure);
        let refused = Outcome::of(document, size, item - 1, MIB);
        let at = refused.too_large(item - 1);
        assert_eq!(
            at,
            Some(place),
            "by {size}: {document}: {:?}",
            refused.failure
        );
    }
}

/// Members with names of different lengths, one of them twice.
const MEMBERS: &str = r#""urn:a":1,"urn:bb":"text","urn:a":2,"urn:ccc":3"#;

#[test]
fn names_of_a_top_level_object() {
    // The brackets of the object itself do not count.
    takes(&format!("{{{MEMBERS}}}"), weight(MEMBERS), "3");
    // The last member is a long string, and then a long name.
    let long = "x".repeat(5000);
    let members = format!(r#"{MEMBERS},"urn:d":"{long}""#);
    takes(&format!("{{{members}}}"), weight(&members), "\"xxx");
    let context = r#""@context":{"p":"urn:p"}"#;
    let members = format!("{MEMBERS},{context}");
    takes(&format!("{{{members}}}"), weight(&members), "}}");
}

#[test]
fn a_name_that_is_too_much() {
    let long = format!("\"urn:{}\"", "x".repeat(5000));
    let before = weight(MEMBERS);
    // The name fits and its value, which counts 16 bytes, does not.
    let document = format!("{{{MEMBERS},{long}:1}}");
    let item = before + weight(&long) + 16;
    takes(&document, item, "1}");
    for size in [usize::MAX, 100, 1] {
        for limit in [item - 17, item - 1000, before + 100] {
            let refused = Outcome::of(&document, size, limit, MIB);
            let place = document.find("\"urn:xxx");
            assert_eq!(refused.too_large(limit), place, "{:?}", refused.failure);
        }
    }
}

#[test]
fn names_of_each_object_of_an_array() {
    let object = format!("{{{MEMBERS}}}");
    let larger = format!(r#"{{{MEMBERS},"urn:e":4}}"#);
    let document = format!("[{object},{object},{larger}]");
    takes(&document, weight(&larger), "}");
}

#[test]
fn names_of_nested_objects() {
    for (start, end) in [
        (r#""@id":"urn:g","@graph":["#, "]"),
        (r#""@included":["#, "]"),
        (r#""@reverse":{"urn:r":["#, "]}"),
        (r#""@context":{"n":"@nest"},"n":["#, "]"),
        (r#""urn:q":["#, "]"),
    ] {
        for objects in [1, 3] {
            let objects = vec![format!(r#"{{{MEMBERS}}}"#); objects].join(",");
            let members = format!("{start}{objects}{end}");
            let last = end.chars().last().unwrap().to_string();
            let document = format!("{{{members}}}");
            // The last bracket is that of the object itself.
            let inner = &document[..document.len() - 1];
            let place = inner.rfind(&last).unwrap();
            takes(&document, weight(&members), &document[place..]);
        }
    }
}

/// An escape counts as what it stands for, also while a name is incomplete.
#[test]
fn names_with_escapes() {
    let plain = format!("urn:{}", "x".repeat(300));
    let escaped = plain.replace('x', "\\u0078");
    let item = 16 + plain.len() + 16;
    takes(&format!("{{\"{escaped}\":1}}"), item, "1}");
    takes(&format!("[{{\"{escaped}\":1}}]"), item + 32, "}]");
}

/// A string can be too long for a token as it is written and for an item by its
/// text. Which one it exceeds does not depend on how the input is cut.
#[test]
fn escapes_count_as_text_in_a_token_that_is_too_long() {
    const TOKEN: usize = 600;
    // The end of the first string is the first byte too much.
    for escapes in [101, 102, 1000] {
        let string = "\\u0078".repeat(escapes);
        for document in [
            format!("{{\"{string}\":1}}"),
            format!("{{\"urn:p\":\"{string}\"}}"),
            format!("[{{\"urn:p\":{{\"{string}\":1}}}}]"),
        ] {
            for (limit, item) in [(50, true), (90, true), (250, false), (5000, false)] {
                for size in [usize::MAX, 7, 1] {
                    let outcome = Outcome::of(&document, size, limit, TOKEN - 1 + escapes % 2 * 6);
                    let (error, _) = outcome.failure.as_ref().unwrap();
                    let is_item = outcome.too_large(limit).is_some();
                    assert_eq!(is_item, item, "{limit}, by {size}, {escapes}: {error}");
                    assert!(is_item || matches!(error, DecodeError::Json(_)), "{error}");
                }
            }
        }
    }
}

/// A graph streams as before when it is larger than an item: then each of its
/// members has the limit to itself.
#[test]
fn a_top_level_graph_still_streams() {
    let object = format!("{{{MEMBERS}}}");
    let objects = vec![object.as_str(); 100].join(",");
    for start in ["", r#""@context":{"p":"urn:p"},"#] {
        let document = format!(r#"{{{start}"@graph":[{objects}]}}"#);
        for size in [usize::MAX, 1] {
            let outcome = Outcome::of(&document, size, weight(&object), MIB);
            assert!(outcome.failure.is_none(), "{:?}", outcome.failure);
        }
    }
}

/// Neither one long name or string nor many of them take much more memory
/// than an item may have.
#[test]
fn long_text_is_refused_before_it_is_in_memory() {
    const LIMIT: usize = MIB;
    let long = "x".repeat(8 * MIB);
    let name = "x".repeat(LIMIT * 3 / 4);
    let many: Vec<String> = (0..40).map(|n| format!(r#""urn:{n}{name}":1"#)).collect();
    let many = many.join(",");
    for (what, document) in [
        ("a name", format!(r#"{{"urn:{long}":1}}"#)),
        ("a string", format!(r#"{{"urn:p":"{long}"}}"#)),
        (
            "a nested name",
            format!(r#"[{{"urn:p":{{"urn:{long}":1}}}}]"#),
        ),
        ("a string of the array", format!(r#"["{long}"]"#)),
        ("many names", format!("{{{many}}}")),
        ("many nested names", format!(r#"[{{{many}}}]"#)),
    ] {
        for size in [usize::MAX, 1000] {
            let outcome = Outcome::of(&document, size, LIMIT, 16 * MIB);
            assert!(outcome.too_large(LIMIT).is_some(), "{what}");
            assert!(outcome.given < 2 * LIMIT, "{what}: {} bytes", outcome.given);
            assert!(outcome.peak < 4 * LIMIT, "{what}: {} bytes", outcome.peak);
        }
    }
}

/// Many short names take the same at the top level as in a nested object.
#[test]
fn many_short_names_count_at_any_level() {
    const LIMIT: usize = MIB;
    let names: Vec<String> = (0..200_000).map(|n| format!(r#""urn:{n:06}":1"#)).collect();
    let names = names.join(",");
    let most = LIMIT / weight(r#""urn:000000":1"#);
    let mut peaks = Vec::new();
    for document in [format!("{{{names}}}"), format!("[{{{names}}}]")] {
        let outcome = Outcome::of(&document, usize::MAX, LIMIT, MIB);
        let read = outcome.too_large(LIMIT).unwrap() / r#""urn:000000":1,"#.len();
        assert!(read.abs_diff(most) < 2, "{read} members instead of {most}");
        peaks.push(outcome.peak);
    }
    assert!(peaks.iter().all(|peak| *peak < 8 * LIMIT), "{peaks:?}");
}
