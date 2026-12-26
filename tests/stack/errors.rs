//! Wrong input at the deepest level.

use rdf_jsonld_codec::{DecodeError, JsonLdErrorCode, JsonSyntaxError, ReadLimits};

use crate::harness::{Contexts, count, nest, options, quads_with};

const MOST: usize = ReadLimits::MAX_DEPTH;
const NODES: &str = r#"{"urn:p":"#;

fn code(document: String) -> JsonLdErrorCode {
    match count(document) {
        Err(DecodeError::Syntax(error)) => {
            assert!(error.to_string().len() < 200, "a short message");
            error.code()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_higher_depth_counts_as_the_highest() {
    let list = |levels| nest(levels, r#"{"@list":["#, "1", "]}");
    for document in [
        nest(MOST + 1, "[", "1", "]"),
        nest(MOST + 1, NODES, "1", "}"),
        format!(r#"{{"urn:p":{}}}"#, list(MOST / 2)),
        format!(
            r#"{{"urn:p":{{"@type":"@json","@value":{}}}}}"#,
            nest(MOST - 1, "[", "1", "]")
        ),
    ] {
        assert!(matches!(
            count(document),
            Err(DecodeError::Json(JsonSyntaxError::DepthLimit { limit })) if limit == MOST
        ));
    }
}

#[test]
fn text_that_is_not_json() {
    for document in [
        nest(MOST, "[", "?", "]"),
        nest(MOST, NODES, "?", "}"),
        NODES.repeat(MOST),
        // Whole values precede the error.
        format!(
            r#"{{"urn:p":[{},{}"#,
            nest(MOST - 2, "[", "1", "]"),
            nest(MOST - 2, NODES, "1", "}")
        ),
    ] {
        assert!(matches!(count(document), Err(DecodeError::Json(_))));
    }
}

#[test]
fn an_invalid_node() {
    let document = nest(MOST - 1, NODES, r#"{"@id":1}"#, "}");
    assert_eq!(code(document), JsonLdErrorCode::InvalidIdValue);
    let lists = nest((MOST - 2) / 2, r#"{"@list":["#, r#"{"@id":1}"#, "]}");
    let document = format!(r#"{{"urn:p":{lists}}}"#);
    assert_eq!(code(document), JsonLdErrorCode::InvalidIdValue);
}

#[test]
fn an_invalid_context() {
    let open = r#"{"u":{"@id":"urn:u","@context":"#;
    let context = nest((MOST - 2) / 2, open, "1", "}}");
    let document = format!(r#"{{"@context":{context}}}"#);
    assert_eq!(code(document), JsonLdErrorCode::InvalidScopedContext);
}

/// The unit that waits for the context is as deep as can be.
#[test]
fn a_remote_context_that_is_refused() {
    let open = r#"{"u":{"@id":"urn:u","@context":"#;
    let context = nest((MOST - 2) / 2, open, r#""https://c.example/no""#, "}}");
    let document = format!(r#"{{"@context":{context}}}"#);
    assert!(matches!(
        count(document),
        Err(DecodeError::ContextLoad { .. })
    ));
}

/// Triple terms have a limit of their own.
#[test]
fn triple_terms() {
    let open = r#"{"@id":"urn:s","urn:p":{"@triple":"#;
    let document = nest(MOST / 2 - 1, open, r#"{"@id":"urn:s","urn:p":1}"#, "}}");
    let mut options = options();
    options.triple_terms = true;
    let result = quads_with(document, Contexts::default(), options);
    assert!(matches!(
        result,
        Err(DecodeError::Syntax(error)) if error.code() == JsonLdErrorCode::InvalidTripleTerm
    ));
}
