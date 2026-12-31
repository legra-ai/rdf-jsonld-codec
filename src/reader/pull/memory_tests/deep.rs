//! Lists in lists, where something waits at every level, and nodes in nodes.

use std::num::NonZeroUsize;

use super::{BESIDES, Cost, options};
use crate::{DataLoss, JsonLiteralForm, ReadLimits};

/// The place of a list, and those for its last few items, are there once for
/// each level. That is little beside the items, unless each level has few.
#[test]
fn no_less_is_counted_for_lists_that_nest() {
    // An object and an array for each level, and what is around and in them.
    const LEVELS: usize = (ReadLimits::MAX_DEPTH - 5) / 2;
    for (what, items) in [
        ("a node", "{}"),
        ("a node with an identifier", r#"{"@id":"urn:n","urn:q":1}"#),
        ("a node and values", "{},1,1,1,1,1,1"),
        ("few nodes", "{},{},{},{},{},{},{},{}"),
        (
            "more nodes",
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
        ),
    ] {
        let document = format!(
            r#"[{{"urn:p":{}{{}}{}}}]"#,
            format!(r#"{{"@list":[{items},"#).repeat(LEVELS),
            "]}".repeat(LEVELS),
        );
        compare(what, &document, 1.6);
    }
}

/// Compare the count with the allocator, for a document of any depth.
fn compare(what: &str, document: &str, most: f64) {
    let mut options = options(DataLoss::Allow, JsonLiteralForm::Engine);
    let depth = NonZeroUsize::new(ReadLimits::MAX_DEPTH).unwrap();
    options.limits = options.limits.with_max_depth(depth);
    let cost = Cost::of(document, usize::MAX, options);
    cost.outcome.unwrap();
    let (counted, given) = (cost.counted, cost.given);
    let what = format!("{what}: {counted} of {given}");
    assert!(counted + BESIDES >= given, "{what}");
    assert!(counted as f64 <= given as f64 * most, "{what}");
}

/// Each node that another one is in stays open. `EXTRA` levels are around them.
#[test]
fn no_less_is_counted_for_nodes_that_nest() {
    const DEFAULT: usize = 256;
    const EXTRA: usize = 4;
    for (what, open, close, depth) in [
        ("properties", r#"{"urn:p":"#, "}", 1),
        ("identifiers", r#"{"@id":"urn:n","urn:p":"#, "}", 1),
        ("included nodes", r#"{"urn:p":1,"@included":["#, "]}", 2),
        ("graphs", r#"{"urn:p":1,"@graph":["#, "]}", 2),
        ("reverse", r#"{"@reverse":{"urn:p":"#, "}}", 2),
        ("implied graphs", r#"{"g":"#, "}", 1),
        ("items", r#"{"urn:p":{"@list":[{},"#, "]}}", 3),
        ("sets", r#"{"urn:p":{"@set":["#, "]}}", 3),
    ] {
        for levels in [DEFAULT, 1_100, 4_097, ReadLimits::MAX_DEPTH] {
            let levels = (levels - EXTRA) / depth;
            let context = r#""@context":{"g":{"@id":"urn:g","@container":"@graph"}}"#;
            let document = format!(
                r#"[{{{context},"urn:p":{}{{"urn:p":1}}{}}}]"#,
                open.repeat(levels),
                close.repeat(levels),
            );
            compare(&format!("{levels} {what}"), &document, 2.1);
        }
    }
}
