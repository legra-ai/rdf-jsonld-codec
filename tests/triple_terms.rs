//! `@triple` as an explicit choice, and the W3C drafts' own cases for it.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    BlankNodeOrigin, DecodeError, JsonLdErrorCode, JsonLdReader, RdfDirection, ReadOptions,
    ReaderBuffers,
};
use rdf_line_codec::{LineSyntax, RdfVersion};
use rdf_structural_model::{GraphName, Quad, Subject, Term, Triple};

fn options() -> ReadOptions {
    ReadOptions::new(Iri::parse_owned("urn:test:document".to_owned()).unwrap())
}

fn with_triple_terms() -> ReadOptions {
    let mut options = options();
    options.triple_terms = true;
    options
}

async fn read(json: &str, options: ReadOptions) -> Result<Vec<Quad>, DecodeError> {
    let mut reader = JsonLdReader::new(json.as_bytes(), options)?;
    let mut quads = Vec::new();
    while let Some(quad) = reader.next_quad().await? {
        quads.push(quad);
    }
    Ok(quads)
}

/// Statements as text, with blank nodes numbered as they first appear.
#[derive(Default)]
struct Shown(HashMap<String, usize>);

impl Shown {
    fn quads(quads: &[Quad]) -> Vec<String> {
        let mut shown = Self::default();
        quads
            .iter()
            .map(|quad| {
                assert!(matches!(quad.graph(), GraphName::Default));
                shown.triple(quad.triple())
            })
            .collect()
    }

    fn triple(&mut self, triple: &Triple) -> String {
        let subject = match triple.subject() {
            Subject::Iri(iri) => iri.as_str().to_owned(),
            Subject::BlankNode(id) => self.blank(id.label()),
            Subject::Extension(never) => match *never {},
        };
        let object = match triple.object() {
            Term::Iri(iri) => iri.as_str().to_owned(),
            Term::BlankNode(id) => self.blank(id.label()),
            Term::Literal(literal) => format!("{:?}", literal.lexical()),
            Term::Triple(inner) => format!("<<( {} )>>", self.triple(inner)),
            Term::Extension(never) => match *never {},
        };
        format!("{subject} {} {object}", triple.predicate().as_str())
    }

    fn blank(&mut self, label: &str) -> String {
        let next = self.0.len();
        format!("_:{}", self.0.entry(label.to_owned()).or_insert(next))
    }
}

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/w3c/triple-terms")
        .join(name);
    fs::read_to_string(path).unwrap()
}

#[tokio::test]
async fn the_draft_cases_give_their_triple_terms() {
    let scope = Iri::parse_owned("urn:test:expected".to_owned()).unwrap();
    let syntax = LineSyntax::new(scope, RdfVersion::V12, 32);
    for case in ["04", "05", "06", "07", "08", "09", "10", "36"] {
        let expected: Vec<Quad> = fixture(&format!("st{case}-out.nq"))
            .lines()
            .filter_map(|line| syntax.parse_nquad(line.as_bytes()).unwrap())
            .collect();
        let read = read(
            &fixture(&format!("st{case}-in.jsonld")),
            with_triple_terms(),
        )
        .await
        .unwrap();
        assert_eq!(read.len(), 1, "st{case}");
        assert_eq!(Shown::quads(&read), Shown::quads(&expected), "st{case}");
    }
}

async fn refused(json: &str, options: ReadOptions) -> JsonLdErrorCode {
    match read(json, options).await {
        Err(DecodeError::Syntax(error)) => error.code(),
        other => panic!("{json}: {other:?}"),
    }
}

#[tokio::test]
async fn a_node_that_is_not_one_triple_is_refused() {
    let code = JsonLdErrorCode::InvalidTripleTerm;
    for case in ["11", "12", "13", "14"] {
        let json = fixture(&format!("st{case}-in.jsonld"));
        assert_eq!(refused(&json, with_triple_terms()).await, code, "st{case}");
    }
    for term in [
        r#""ex:o""#,
        r#"[{"ex:p":"o"}]"#,
        r#"{"@value":"o"}"#,
        r#"{"@triple":{"ex:p":"o"}}"#,
        r#"{"@reverse":{"ex:p":{"@id":"ex:o"}}}"#,
        r#"{"ex:p":"o","@graph":[{"ex:p":"o"}]}"#,
        r#"{"ex:p":"o","@included":[{"ex:p":"o"}]}"#,
        r#"{"ex:p":{"@id":"ex:o","ex:p":"o"}}"#,
        r#"{"ex:p":{"@list":["o"]}}"#,
        r#"{"ex:p":{"@graph":[]}}"#,
    ] {
        let json = format!(r#"{{"@id":"ex:s","ex:p":{{"@triple":{term}}}}}"#);
        assert_eq!(refused(&json, with_triple_terms()).await, code, "{term}");
    }
    let beside = r#"{"@id":"ex:s","ex:p":{"@triple":{"ex:p":"o"},"@id":"ex:t"}}"#;
    assert_eq!(refused(beside, with_triple_terms()).await, code);
}

#[tokio::test]
async fn a_triple_term_is_no_subject() {
    let reverse = r#"{"@id":"ex:s","@reverse":{"ex:p":{"@triple":{"ex:p":"o"}}}}"#;
    assert_eq!(
        refused(reverse, with_triple_terms()).await,
        JsonLdErrorCode::InvalidReversePropertyValue
    );
}

#[tokio::test]
async fn the_keyword_is_reserved_only_when_chosen() {
    let redefined = r#"{"@context":{"@triple":"ex:p"},"@id":"ex:s","ex:p":"o"}"#;
    assert_eq!(
        refused(redefined, with_triple_terms()).await,
        JsonLdErrorCode::KeywordRedefinition
    );
    assert_eq!(read(redefined, options()).await.unwrap().len(), 1);
}

#[tokio::test]
async fn without_the_option_the_keyword_is_ignored() {
    let json = r#"{"@id":"ex:s","ex:p":{"@triple":{"@id":"ex:t","ex:q":"o"}}}"#;
    let quads = read(json, options()).await.unwrap();
    assert_eq!(Shown::quads(&quads), ["ex:s ex:p _:0"]);
}

#[tokio::test]
async fn a_triple_term_can_be_a_list_item_and_repeats_no_assertion() {
    let json = r#"{"@id":"ex:s","ex:p":{"@list":[{"@triple":{"@id":"_:x","ex:q":{"@list":[]}}}]},
        "ex:r":{"@id":"_:x"}}"#;
    let mut quads = Shown::quads(&read(json, with_triple_terms()).await.unwrap());
    quads.sort();
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    assert_eq!(quads.len(), 4);
    let first = format!("{rdf}first <<( _:");
    assert!(
        quads
            .iter()
            .any(|quad| { quad.contains(&first) && quad.ends_with(&format!("ex:q {rdf}nil )>>")) })
    );
    assert!(!quads.iter().any(|quad| quad.starts_with("_:0 ex:q")));
}

#[tokio::test]
async fn a_direction_is_refused_only_as_a_compound_literal() {
    let json = r#"{"@id":"ex:s","ex:p":{"@triple":
        {"ex:q":{"@value":"o","@direction":"rtl"}}}}"#;
    let mut options = with_triple_terms();
    options.rdf_direction = Some(RdfDirection::I18nDatatype);
    assert_eq!(read(json, options.clone()).await.unwrap().len(), 1);
    options.rdf_direction = Some(RdfDirection::CompoundLiteral);
    assert_eq!(
        refused(json, options).await,
        JsonLdErrorCode::InvalidTripleTerm
    );
}

#[tokio::test]
async fn nesting_has_the_limit_of_the_rdf_model() {
    let nested = |depth: usize| {
        let mut term = r#""o""#.to_owned();
        for _ in 0..depth {
            term = format!(r#"{{"@triple":{{"@id":"ex:s","ex:p":{term}}}}}"#);
        }
        format!(r#"{{"@id":"ex:s","ex:p":{term}}}"#)
    };
    assert_eq!(
        read(&nested(32), with_triple_terms()).await.unwrap().len(),
        1
    );
    assert_eq!(
        refused(&nested(33), with_triple_terms()).await,
        JsonLdErrorCode::InvalidTripleTerm
    );
}

#[tokio::test]
async fn a_blank_predicate_inside_needs_generalized_rdf() {
    let json = r#"{"@id":"ex:s","ex:p":{"@triple":{"@id":"ex:t","_:q":"o"}}}"#;
    assert!(read(json, with_triple_terms()).await.unwrap().is_empty());
    let mut options = with_triple_terms();
    options.produce_generalized_rdf = true;
    assert!(matches!(
        read(json, options.clone()).await,
        Err(DecodeError::UnsupportedTerm)
    ));
    let mut reader = JsonLdReader::new(json.as_bytes(), options).unwrap();
    assert!(reader.next_generalized_quad().await.unwrap().is_some());
    assert!(reader.next_generalized_quad().await.unwrap().is_none());
}

#[tokio::test]
async fn blank_nodes_inside_keep_their_origin() {
    let json = r#"{"@id":"ex:s","ex:p":[{"@triple":{"ex:q":{"@id":"_:g0"}}}]}"#;
    let mut reader = JsonLdReader::new(json.as_bytes(), with_triple_terms()).unwrap();
    let quad = reader.next_quad().await.unwrap().unwrap();
    let Term::Triple(term) = quad.triple().object() else {
        panic!("a triple term");
    };
    let (Subject::BlankNode(subject), Term::BlankNode(object)) = (term.subject(), term.object())
    else {
        panic!("two blank nodes");
    };
    assert_eq!(
        reader.blank_node_origin(subject),
        BlankNodeOrigin::Anonymous
    );
    assert_eq!(reader.blank_node_origin(object), BlankNodeOrigin::Labelled);
}

/// A context remembered under one choice is not reused under the other.
#[tokio::test]
async fn buffers_carry_no_choice_to_the_next_document() {
    let json = r#"{"@context":{"triple":"@triple","ex":"http://example/"},
        "@id":"ex:s","ex:p":{"triple":{"@id":"ex:t","ex:q":"o"}}}"#;
    let mut buffers = ReaderBuffers::new();
    for chosen in [false, true, false, true, true] {
        let options = if chosen {
            with_triple_terms()
        } else {
            options()
        };
        let mut reader = JsonLdReader::with_buffers(json.as_bytes(), options, buffers).unwrap();
        let quad = reader.next_quad().await.unwrap().unwrap();
        assert_eq!(
            matches!(quad.triple().object(), Term::Triple(_)),
            chosen,
            "{quad:?}"
        );
        assert!(reader.next_quad().await.unwrap().is_none());
        buffers = reader.into_buffers();
    }
}
