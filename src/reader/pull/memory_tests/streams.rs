//! What a reader holds while a top-level `@graph` begins to stream.

use std::num::NonZeroUsize;

use super::{BESIDES, Cost, options};
use crate::{DataLoss, DecodeError, JsonLiteralForm};

const LIMIT: usize = 4 * 1024 * 1024;

/// The largest number up to `most` that `fits`.
fn largest(most: usize, fits: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, most);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}

fn read(document: &str) -> Cost {
    let mut options = options(DataLoss::Allow, JsonLiteralForm::Engine);
    let limit = NonZeroUsize::new(LIMIT).unwrap();
    options.limits = options.limits.with_max_item_memory_bytes(limit);
    Cost::of(document, usize::MAX, options)
}

/// `count` of `item`, with a comma between them.
fn repeated(item: &str, count: usize) -> String {
    vec![item; count].join(",")
}

/// A context with `count` empty ones before it.
fn context(count: usize) -> String {
    let base = "b".repeat(4_000);
    let empty = "{},".repeat(count);
    format!(
        r#"[{empty}{{"@base":"http://example.org/{base}/","p":{{"@id":"urn:p","@type":"@id"}}}}]"#
    )
}

/// A small node whose expanded form is large: it has `count` short references,
/// and the base is long.
fn small_then_large(count: usize) -> String {
    let references: Vec<_> = (0..count).map(|n| format!(r#""{n}""#)).collect();
    format!(r#"{{"p":[{}]}}"#, references.join(","))
}

/// A node whose expanded form is empty, for its context has no such term.
fn large_then_empty(count: usize) -> String {
    format!(
        r#"{{"none":[{}]}}"#,
        repeated(&format!(r#""{}""#, "x".repeat(1_000)), count)
    )
}

/// The nodes that waited, the one read last and the one that is expanded are
/// there at the same time.
#[test]
fn a_graph_that_begins_to_stream_holds_two_items_and_what_waited() {
    let short = context(0);
    let first = largest(4_000, |count| {
        let node = small_then_large(count);
        read(&format!(r#"[{{"@context":{short},"@graph":[{node}]}}]"#))
            .outcome
            .is_ok()
    });
    let first = small_then_large(first);
    let waits = |count| {
        let small = ",{\"none\":\"waits for its turn\"}".repeat(count);
        format!("{first}{small}")
    };
    // A member after an array that streams is refused.
    let waiting = largest(40_000, |count| {
        let waiting = waits(count);
        !matches!(
            read(&format!(
                r#"{{"@context":{short},"@graph":[{waiting}],"none":1}}"#
            ))
            .outcome,
            Err(DecodeError::StreamingOrder { .. })
        )
    });
    let waiting = waits(waiting);
    let last = largest(8_000, |count| {
        let last = large_then_empty(count);
        read(&format!(
            r#"{{"@context":{short},"@graph":[{waiting},{last}]}}"#
        ))
        .outcome
        .is_ok()
    });
    let last = large_then_empty(last);
    let empty = largest(100_000, |count| {
        read(&format!(r#"{{"@context":{}}}"#, context(count)))
            .outcome
            .is_ok()
    });
    // The reader remembers the JSON of the last context, here an item's worth.
    for (what, context, items) in [("short", short, 0), ("long", context(empty), 1)] {
        let cost = read(&format!(
            r#"{{"@context":{context},"@graph":[{waiting},{last}]}}"#
        ));
        cost.outcome.unwrap();
        let given = cost.given;
        let most = LIMIT * 9 / 4 + items * LIMIT;
        assert!(given <= most + BESIDES, "{what} context: {given} of {most}");
        assert!(
            given >= most - LIMIT / 10,
            "{what} context: {given} of {most}"
        );
    }
}
