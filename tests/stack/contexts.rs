//! Contexts nested as deep as the limits allow.

use std::num::NonZeroUsize;

use rdf_jsonld_codec::{DecodeError, ExpandContext, ReadLimits, ResourceLimit};

use crate::harness::{Contexts, count, nest, options, quads_with, read};

const MOST: usize = ReadLimits::MAX_DEPTH;

/// Remote contexts that continue one another.
const CHAIN: usize = 2;

/// Contexts of the term `u`, each in the definition of the one around it.
fn nested(levels: usize, inner: &str) -> String {
    nest(levels, r#"{"u":{"@id":"urn:u","@context":"#, inner, "}}")
}

#[test]
fn a_context_in_the_document() {
    let context = nested((MOST - 4) / 2, "{}");
    let node = format!(r#"{{"@context":{context},"@id":"urn:s","urn:p":1}}"#);
    assert_eq!(count(node.clone()).unwrap(), 1);
    assert_eq!(count(format!("[{node}]")).unwrap(), 1);
}

#[test]
fn a_context_from_the_options() {
    let context = nested((MOST - 2) / 2, "{}");
    for text in [format!(r#"{{"@context":{context}}}"#), context] {
        let mut options = options();
        options.expand_context = Some(ExpandContext::Json(text));
        let document = r#"{"@id":"urn:s","urn:p":1}"#.to_owned();
        let quads = quads_with(document, Contexts::default(), options);
        assert_eq!(quads.unwrap().len(), 1);
    }
}

/// Every node has a context of its own.
#[test]
fn a_context_in_every_node() {
    let node = r#"{"@id":"urn:o"}"#;
    let document = nest(MOST - 2, r#"{"@context":{"p":"urn:p"},"p":"#, node, "}");
    assert_eq!(count(document).unwrap(), MOST - 2);
}

/// Each node is read with the contexts of its property.
#[test]
fn contexts_used_as_deep_as_they_nest() {
    let levels = 200;
    let nodes = nest(levels, r#"{"u":"#, r#"{"@id":"urn:o"}"#, "}");
    let document = format!(
        r#"{{"@context":{},"@id":"urn:s",{}"#,
        nested(levels, "{}"),
        &nodes[1..]
    );
    assert_eq!(count(document).unwrap(), levels);
}

/// A chain of remote contexts nests as deep as all its documents together.
#[test]
fn nested_contexts_that_continue_in_remote_ones() {
    let mut contexts = Contexts::default();
    for index in 0..CHAIN {
        let inner = match index {
            last if last == CHAIN - 1 => "{}".to_owned(),
            _ => format!(r#""https://c.example/{}""#, index + 1),
        };
        let body = format!(r#"{{"@context":{}}}"#, nested((MOST - 4) / 2, &inner));
        contexts
            .0
            .insert(format!("https://c.example/{index}"), body);
    }
    let node = r#"{"@context":"https://c.example/0","@id":"urn:x","urn:p":1}"#;
    let document = nest(MOST - 2, r#"{"urn:p":"#, node, "}");
    assert_eq!(read(document, contexts).unwrap(), MOST - 1);
}

/// Every term is defined by the next, so the first needs all the others.
#[test]
fn terms_that_build_on_one_another() {
    let last = ReadLimits::MAX_TERM_CHAIN - 1;
    let terms: Vec<String> = (0..last)
        .map(|index| format!(r#""t{index:04}":"t{:04}:""#, index + 1))
        .collect();
    let document = format!(
        r#"{{"@context":{{{},"t{last:04}":"urn:t"}},"@id":"urn:s","t0000:p":1}}"#,
        terms.join(",")
    );
    assert_eq!(count(document).unwrap(), 1);
}

/// Every `null` in a type-scoped context links to the context before it, which
/// takes memory for each.
#[test]
fn a_long_list_of_null_contexts() {
    let document = format!(
        r#"{{"@context":{{"T":{{"@id":"urn:T","@context":[{}null]}}}},"@id":"urn:s","@type":"T"}}"#,
        "null,".repeat(200_000)
    );
    let mut options = options();
    options.limits = options
        .limits
        .with_max_context_bytes(NonZeroUsize::new(16 << 20).unwrap());
    assert!(matches!(
        quads_with(document.clone(), Contexts::default(), options),
        Err(DecodeError::ResourceLimit(
            ResourceLimit::ContextBytes { .. }
        ))
    ));
    // That is in proportion to the document, so the default allows it.
    assert_eq!(count(document).unwrap(), 1);
}
