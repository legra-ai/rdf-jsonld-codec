//! Lists in lists, where something waits at every level.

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
        let mut options = options(DataLoss::Allow, JsonLiteralForm::Engine);
        let depth = NonZeroUsize::new(ReadLimits::MAX_DEPTH).unwrap();
        options.limits = options.limits.with_max_depth(depth);
        let document = format!(
            r#"[{{"urn:p":{}{{}}{}}}]"#,
            format!(r#"{{"@list":[{items},"#).repeat(LEVELS),
            "]}".repeat(LEVELS),
        );
        let cost = Cost::of(&document, usize::MAX, options);
        cost.outcome.unwrap();
        let (counted, given) = (cost.counted, cost.given);
        let what = format!("{what} at each level: {counted} of {given}");
        assert!(counted + BESIDES >= given, "{what}");
        assert!(counted as f64 <= given as f64 * 1.6, "{what}");
    }
}
