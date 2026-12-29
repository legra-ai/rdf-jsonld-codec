//! JSON-LD as a format for a program that takes any.
#![cfg(feature = "format")]

mod unreliable;

use std::{num::NonZeroU64, sync::Arc};

use iri_rfc3987::Iri;
use owl_structural_model::{
    DocumentBytes, DocumentLocation, DocumentSyntax, FormatError, FormatErrorKind, FormatInput,
    PassedOver, TripleFormat, TripleReader,
};
use rdf_jsonld_codec::{DecodeError, JsonLdFormat};
use rdf_structural_model::{Subject, Term, Triple};
use unreliable::Unreliable;

const SHOP: &str = r#"[{"@id": "urn:e:a", "urn:e:p": {"urn:e:q": {"@id": "item"}}}"#;

fn location(iri: &str) -> DocumentLocation {
    DocumentLocation::new(Iri::parse(iri).expect("an IRI").into())
}

/// The triples of `source` up to the first error, and what was left out.
async fn read<S: DocumentBytes + 'static>(
    source: S,
    location: &str,
) -> (Vec<Triple>, PassedOver, Option<FormatError>) {
    let location = self::location(location);
    let mut input = FormatInput::new(source, &location, DocumentSyntax::JsonLd);
    let mut reader = JsonLdFormat.triples(&mut input).await.unwrap();
    let mut triples = Vec::new();
    loop {
        match reader.next_triple().await {
            Ok(Some(triple)) => triples.push(triple),
            Ok(None) => return (triples, reader.passed_over(), None),
            Err(error) => return (triples, reader.passed_over(), Some(error)),
        }
    }
}

fn text(text: &str) -> Arc<[u8]> {
    text.as_bytes().into()
}

#[tokio::test]
async fn it_gives_the_triples_of_the_document_at_its_location() {
    assert!(JsonLdFormat.reads(DocumentSyntax::JsonLd));
    assert!(!JsonLdFormat.reads(DocumentSyntax::OwlJson));
    let document = format!("{SHOP}]");
    let (here, left_out, error) = read(text(&document), "file:///data/shop").await;
    assert!(error.is_none(), "{error:?}");
    assert!(left_out.is_nothing(), "{left_out}");
    let (there, ..) = read(text(&document), "file:///other/shop").await;
    let item = |triples: &[Triple]| {
        triples.iter().find_map(|triple| match triple.object() {
            Term::Iri(iri) => Some(iri.as_str().to_owned()),
            _ => None,
        })
    };
    assert_eq!(item(&here).as_deref(), Some("file:///data/item"));
    assert_eq!(item(&there).as_deref(), Some("file:///other/item"));
    let node = |triples: &[Triple]| {
        triples.iter().find_map(|triple| match triple.subject() {
            Subject::BlankNode(node) => Some(node.clone()),
            _ => None,
        })
    };
    assert!(node(&here).is_some());
    assert_ne!(node(&here), node(&there));
}

/// Statements of named graphs are left out, and the reader says how many.
#[tokio::test]
async fn statements_in_named_graphs_are_counted() {
    let graph = r#"{"@id": "urn:e:g", "@graph": [{"@id": "urn:e:b", "urn:e:p": [1, 2]}]}"#;
    let (triples, left_out, _) = read(text(&format!("{SHOP}, {graph}]")), "file:///shop").await;
    assert_eq!(triples.len(), 2);
    assert_eq!(left_out, PassedOver::NOTHING.with_named_graph_statements(2));
}

/// A lost value and a member without a meaning are not the same to a reader of
/// the message, and each has its line.
#[tokio::test]
async fn what_is_lost_and_what_is_not_mapped_have_their_first_line() {
    let document = format!(
        r#"{SHOP},
{{"@id": "urn:e:b", "note": 1,
"urn:e:p": 1, "remark": 2,
"urn:e:q": {{"@id": "urn:e:not valid"}}, "urn:e:p": 2}}]"#
    );
    let (triples, left_out, error) = read(text(&document), "file:///shop").await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(triples.len(), 3);
    let line = |first: Option<owl_structural_model::FirstLeftOut>| {
        let first = first.expect("a first one");
        let position = first.position().expect("its place");
        (first.reason(), position.line().get())
    };
    let losses = left_out.json_ld_losses;
    assert_eq!(losses.count(), 2, "{left_out}");
    assert_eq!(
        line(losses.first()),
        ("a value that a later member with the same name replaces", 3)
    );
    let members = left_out.json_ld_unmapped_members;
    assert_eq!(members.count(), 2, "{left_out}");
    assert_eq!(line(members.first()).1, 2);
}

/// More of them than the reader keeps are still counted, each as its sort.
#[tokio::test]
async fn none_of_very_many_is_left_out_of_the_count() {
    let members: String = (0..3000).map(|n| format!(r#""m{n}": 1, "#)).collect();
    let values = r#"{"@id": "urn:e:not valid"},"#.repeat(2000);
    let document = format!(r#"[{{"@id": "urn:e:b", {members} "urn:e:p": [{values} 1]}}]"#);
    let (triples, left_out, error) = read(text(&document), "file:///shop").await;
    assert!(error.is_none(), "{error:?}");
    assert_eq!(triples.len(), 1);
    assert_eq!(left_out.json_ld_unmapped_members.count(), 3000);
    assert_eq!(left_out.json_ld_losses.count(), 2000);
}

/// JSON-LD processors round this integer.
#[tokio::test]
async fn a_large_integer_keeps_its_digits() {
    let document = r#"{"@id": "urn:e:b", "urn:e:p": 9007199254740993}"#;
    let (triples, left_out, _) = read(text(document), "file:///shop").await;
    let Term::Literal(value) = triples[0].object() else {
        panic!("{triples:?}");
    };
    assert_eq!(value.lexical(), "9007199254740993");
    assert!(left_out.is_nothing(), "{left_out}");
}

#[tokio::test]
async fn an_error_has_its_line_and_the_error_of_the_codec() {
    for (rest, line) in [
        (",\n{\"@id\": x}]", 2),
        // Nothing is fetched.
        (
            ",\n{\"@context\": \"https://example.org/c\", \"@id\": \"urn:e:b\"}]",
            2,
        ),
    ] {
        let (_, _, error) = read(text(&format!("{SHOP}{rest}")), "file:///shop").await;
        let error = error.expect(rest);
        assert_eq!(error.kind(), FormatErrorKind::Decode, "{error}");
        assert_eq!(error.position().map(|at| at.line()), NonZeroU64::new(line));
        assert!(error.cause().unwrap().is::<DecodeError>());
    }
}

/// A valid document beyond a limit is not a broken one.
#[tokio::test]
async fn a_document_beyond_a_limit_is_an_error_of_that_kind() {
    let (open, close) = ("[".repeat(100_000), "]".repeat(100_000));
    let (_, _, error) = read(text(&format!("{SHOP},{open}{close}]")), "file:///shop").await;
    let error = error.expect("an error");
    assert_eq!(error.kind(), FormatErrorKind::Limit, "{error}");
}

/// A connection that breaks after the statements is not the fault of the
/// document.
#[tokio::test]
async fn a_source_that_fails_halfway_is_not_a_broken_document() {
    let source = Unreliable {
        text: SHOP.to_owned(),
        whole: 0,
    };
    let (triples, _, error) = read(source, "file:///shop").await;
    let error = error.expect("an error");
    assert_eq!(triples.len(), 2);
    assert_eq!(error.kind(), FormatErrorKind::Source, "{error}");
}
