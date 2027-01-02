//! The memory that is counted for an item, beside what the allocator gives.

use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use rdf_structural_model::DocumentPosition;
use tokio::io::{AsyncRead, ReadBuf};

use super::JsonLdReader;
use crate::json::JsonValue;
use crate::{DataLoss, DecodeError, JsonLiteralForm, ReadOptions, ResourceLimit};

mod deep;
mod kinds;
mod streams;

use self::kinds::{KINDS, Kind};

/// What else a reader takes: tables of names, its window and other buffers.
const BESIDES: usize = 256 * 1024;

impl Kind {
    /// An array of one item that has about `bytes` of JSON.
    fn document(&self, bytes: usize) -> String {
        let mut members = Vec::new();
        let mut length = 0;
        while length < bytes {
            let member = (self.member)(members.len());
            length += member.len() + 1;
            members.push(member);
        }
        let Self {
            context,
            before,
            after,
            ..
        } = self;
        let members = members.join(",");
        format!(r#"[{{"@context":{{{context}}},{before}{members}{after}}}]"#)
    }
}

fn options(data_loss: DataLoss, json_literals: JsonLiteralForm) -> ReadOptions {
    let mut options = ReadOptions::new(iri_rfc3987::Iri::parse("urn:scope").unwrap().into());
    options.data_loss = data_loss;
    options.json_literals = json_literals;
    options
}

/// A document that arrives in pieces of a fixed length.
struct Pieces<'a>(&'a [u8], usize);

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        let length = this.0.len().min(this.1).min(buffer.remaining());
        let (piece, rest) = this.0.split_at(length);
        buffer.put_slice(piece);
        this.0 = rest;
        Poll::Ready(Ok(()))
    }
}

/// What reading a document came to.
struct Cost {
    outcome: Result<usize, DecodeError>,
    /// The most that was counted for an item.
    counted: usize,
    /// The most that the allocator gave.
    given: usize,
    /// Where reading failed.
    failed_at: Option<DocumentPosition>,
}

impl Cost {
    fn of(document: &str, piece: usize, options: ReadOptions) -> Self {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut counted = 0;
        let mut failed_at = None;
        let mut outcome = Ok(0);
        let given = allocation_counter::measure(|| {
            outcome = runtime.block_on(async {
                let input = Pieces(document.as_bytes(), piece);
                let mut reader = JsonLdReader::new(input, options).unwrap();
                let mut quads = 0;
                let outcome = loop {
                    match reader.lend_quad().await {
                        Ok(Some(_)) => quads += 1,
                        Ok(None) => break Ok(quads),
                        Err(error) => break Err(error),
                    }
                };
                counted = reader.document.peak();
                failed_at = reader.error_position();
                outcome
            });
        });
        Self {
            outcome,
            counted,
            failed_at,
            given: usize::try_from(given.bytes_max).unwrap(),
        }
    }
}

#[test]
fn no_less_is_counted_than_is_taken() {
    for kind in KINDS {
        for (data_loss, form, most) in [
            (DataLoss::Allow, JsonLiteralForm::Engine, 1.6),
            (DataLoss::Refuse, JsonLiteralForm::Engine, 1.6),
            (DataLoss::Allow, JsonLiteralForm::Jcs, 2.7),
        ] {
            if form == JsonLiteralForm::Jcs && !kind.context.contains("json") {
                continue;
            }
            let document = kind.document(100_000);
            let cost = Cost::of(&document, usize::MAX, options(data_loss, form));
            let Cost { counted, given, .. } = cost;
            let what = format!("{}, {data_loss:?}: {counted} of {given}", kind.name);
            assert!(counted + BESIDES >= given, "{what}");
            assert!(counted as f64 <= given as f64 * most, "{what}");
        }
    }
}

/// The limit is refused exactly where the count passes it, however the input is
/// cut.
#[test]
fn an_item_takes_the_same_in_pieces() {
    for kind in KINDS {
        let document = kind.document(5_000);
        let read = |piece, limit: usize| {
            let mut options = options(DataLoss::Allow, JsonLiteralForm::Engine);
            let limit = NonZeroUsize::new(limit).unwrap();
            options.limits = options.limits.with_max_item_memory_bytes(limit);
            Cost::of(&document, piece, options)
        };
        let whole = read(usize::MAX, usize::MAX);
        let (quads, limit) = (whole.outcome.unwrap(), whole.counted);
        let refusals: Vec<_> = [limit / 8, limit / 3, limit / 2, limit - 1]
            .map(|limit| (limit, read(usize::MAX, limit).failed_at))
            .into();
        for piece in [1, 7, usize::MAX] {
            let what = format!("{} in pieces of {piece}", kind.name);
            let enough = read(piece, limit);
            assert_eq!(enough.outcome.unwrap(), quads, "{what}");
            assert_eq!(enough.counted, limit, "{what}");
            for &(limit, failed_at) in &refusals {
                let refused = read(piece, limit);
                let error = refused.outcome.unwrap_err();
                let expected = ResourceLimit::ItemMemory { limit };
                assert!(
                    matches!(error, DecodeError::ResourceLimit(found) if found == expected),
                    "{what}: {error}"
                );
                assert!(failed_at.is_some(), "{what}");
                assert_eq!(refused.failed_at, failed_at, "{what}, {limit} bytes");
            }
        }
    }
}

/// A value without a datatype, a language or a direction takes its place in the item
/// and in its expansion, and no object.
#[test]
fn a_plain_value_takes_no_object() {
    const COUNT: usize = 1 << 15;
    let values = vec!["1"; COUNT].join(",");
    for list in [format!("[{values}]"), format!(r#"{{"@list":[{values}]}}"#)] {
        let document = format!(r#"[{{"urn:p":{list}}}]"#);
        let options = options(DataLoss::Allow, JsonLiteralForm::Engine);
        let Cost { given, .. } = Cost::of(&document, usize::MAX, options);
        // Beside the document, each list grows once more with both places held.
        let most = document.len() + 3 * COUNT * size_of::<JsonValue>() + BESIDES;
        assert!(given <= most, "{given} of {most}");
    }
}
