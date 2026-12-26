//! Every way in which values nest.

use rdf_jsonld_codec::{DataLoss, DecodeError, JsonLiteralForm, LossKind, ReadLimits};

use crate::harness::{Contexts, count, nest, options, quads_with};

const MOST: usize = ReadLimits::MAX_DEPTH;
const NODE: &str = r#"{"@id":"urn:o"}"#;
const LABELLED: &str = r#"{"@id":"urn:x","urn:p":1}"#;

#[test]
fn a_caller_can_ask_for_ten_thousand_levels() {
    assert_eq!(MOST, 10_000);
    assert_eq!(ReadLimits::default().max_depth(), 256);
}

/// `document(repetitions)` at the deepest nesting that `levels` of JSON for
/// each repetition allow, and its number of statements for each repetition.
fn deepest(name: &str, levels: usize, open: &str, inner: &str, close: &str, statements: usize) {
    let repetitions = (MOST - 2) / levels;
    let result = count(nest(repetitions, open, inner, close));
    let expected = repetitions * statements;
    assert!(
        result.as_ref().is_ok_and(|n| n.abs_diff(expected) <= 1),
        "{name}: {result:?}, not about {expected}"
    );
}

#[test]
fn nodes() {
    deepest("nodes", 1, r#"{"urn:p":"#, NODE, "}", 1);
}

#[test]
fn reverse_properties() {
    let open = r#"{"@id":"urn:s","@reverse":{"urn:p":"#;
    deepest("reverse", 2, open, NODE, "}}", 1);
}

#[test]
fn lists_of_nodes() {
    deepest("lists", 3, r#"{"urn:p":{"@list":["#, "1", "]}}", 3);
}

#[test]
fn lists_in_lists() {
    let repetitions = (MOST - 1) / 2;
    let lists = nest(repetitions, r#"{"@list":["#, "1", "]}");
    let document = format!(r#"{{"@id":"urn:s","urn:p":{lists}}}"#);
    assert_eq!(count(document).unwrap(), 2 * repetitions + 1);
}

/// Arrays in a term with a `@list` container are lists too.
#[test]
fn arrays_in_a_list_term() {
    let lists = nest(MOST - 1, "[", "1", "]");
    let document = format!(
        r#"{{"@context":{{"l":{{"@id":"urn:l","@container":"@list"}}}},"@id":"urn:s","l":{lists}}}"#
    );
    assert_eq!(count(document).unwrap(), 2 * (MOST - 1) + 1);
}

#[test]
fn named_graphs() {
    let open = r#"{"@id":"urn:g","@graph":"#;
    let document = nest(MOST - 2, open, LABELLED, "}");
    assert_eq!(count(document).unwrap(), 1);
}

#[test]
fn included_nodes() {
    let open = r#"{"@id":"urn:s","@included":"#;
    let document = nest(MOST - 2, open, LABELLED, "}");
    assert_eq!(count(document).unwrap(), 1);
}

#[test]
fn sets() {
    let sets = nest((MOST - 2) / 2, r#"[{"@set":"#, NODE, "}]");
    let document = format!(r#"{{"@id":"urn:s","urn:p":{sets}}}"#);
    assert_eq!(count(document).unwrap(), 1);
}

#[test]
fn nested_properties() {
    let document = nest(
        MOST - 1,
        r#"{"@nest":"#,
        r#"{"@id":"urn:s","urn:p":1}"#,
        "}",
    );
    assert_eq!(count(document).unwrap(), 1);
}

#[test]
fn index_maps() {
    let repetitions = (MOST - 3) / 2;
    let maps = nest(repetitions, r#"{"i":{"a":"#, NODE, "}}");
    let document = format!(
        r#"{{"@context":{{"i":{{"@id":"urn:i","@container":"@index"}}}},"@id":"urn:s","urn:p":{maps}}}"#
    );
    assert_eq!(count(document).unwrap(), repetitions + 1);
}

#[test]
fn arrays() {
    for (inner, statements) in [("1", 1), ("1,2,3", 3)] {
        let arrays = nest(MOST - 1, "[", inner, "]");
        let document = format!(r#"{{"@id":"urn:s","urn:p":{arrays}}}"#);
        assert_eq!(count(document).unwrap(), statements);
    }
}

fn literal_document(json: &str) -> String {
    format!(r#"{{"@id":"urn:s","urn:p":{{"@type":"@json","@value":{json}}}}}"#)
}

fn lexical(document: String, form: JsonLiteralForm) -> String {
    let mut options = options();
    options.json_literals = form;
    let quads = quads_with(document, Contexts::default(), options).unwrap();
    assert_eq!(quads.len(), 1);
    match quads[0].triple().object() {
        rdf_structural_model::Term::Literal(literal) => literal.lexical().to_owned(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn json_literals() {
    for json in [
        nest(MOST - 2, "[", "1", "]"),
        nest((MOST - 2) / 2, r#"{"a":[null,"#, r#""x""#, r#"],"b":true}"#),
    ] {
        for form in [JsonLiteralForm::Engine, JsonLiteralForm::Jcs] {
            assert_eq!(lexical(literal_document(&json), form), json);
        }
        let by_term = format!(
            r#"{{"@context":{{"j":{{"@id":"urn:j","@type":"@json"}}}},"@id":"urn:s","j":{json}}}"#
        );
        assert_eq!(lexical(by_term, JsonLiteralForm::Engine), json);
    }
}

/// The check for integers that a double cannot hold goes as deep.
#[test]
fn a_rounded_integer_in_a_json_literal() {
    let mut options = options();
    options.data_loss = DataLoss::Refuse;
    options.json_literals = JsonLiteralForm::Jcs;
    let document = literal_document(&nest(MOST - 2, "[", "9007199254740993", "]"));
    let result = quads_with(document, Contexts::default(), options);
    assert!(
        matches!(&result, Err(DecodeError::DataLoss(lost)) if lost.kind() == LossKind::RoundedInteger),
        "{result:?}"
    );
}

/// Each member name then carries its place in the document.
#[test]
fn names_with_their_places() {
    let mut options = options();
    options.data_loss = DataLoss::Refuse;
    options.ignored_indexes = true;
    let levels = MOST - 2;
    let nodes = nest(levels, r#"{"@index":"i","urn:p":"#, NODE, "}");
    let quads = quads_with(nodes, Contexts::default(), options).unwrap();
    assert_eq!(quads.len(), levels);
}
