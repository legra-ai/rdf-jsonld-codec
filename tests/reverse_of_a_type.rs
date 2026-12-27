//! The context of a type and the members of `@reverse`.

mod common;

use common::Dataset;
use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DataLoss, DecodeError, JsonLdReader, LossKind, LostData, ReadOptions};

fn options(type_context_in_reverse: bool) -> ReadOptions {
    ReadOptions {
        type_context_in_reverse,
        ..ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    }
}

/// The statements of `document` and its losses.
async fn read(
    document: &str,
    options: ReadOptions,
) -> (Result<Dataset, DecodeError>, Vec<LostData>) {
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut statements = Dataset::default();
    let result = loop {
        match reader.next_quad().await {
            Ok(Some(quad)) => statements.insert_quad(&quad),
            Ok(None) => break Ok(statements),
            Err(error) => break Err(error),
        }
    };
    (result, std::iter::from_fn(|| reader.next_loss()).collect())
}

/// `statements` and the type of the node.
fn typed(statements: &[&str]) -> Dataset {
    let kind = "<urn:s> <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <urn:Z> .\n";
    let lines = statements
        .iter()
        .map(|statement| format!("{statement} .\n"));
    Dataset::parse_nquads((kind.to_owned() + &lines.collect::<String>()).as_bytes())
}

/// A node of a type whose context is `context`, with `members`.
fn document(context: &str, members: &str) -> String {
    format!(
        r#"{{"@context":{{"o":"urn:outer","Z":{{"@id":"urn:Z","@context":{context}}}}},
            "@id":"urn:s","@type":"Z",{members}}}"#
    )
}

#[tokio::test]
async fn the_context_of_a_type_does_not_reach_the_reverse_map() {
    let document = document(r#"{"t":"urn:t"}"#, r#""@reverse":{"t":{"@id":"urn:r"}}"#);
    let (statements, losses) = read(&document, options(false)).await;
    assert_eq!(statements.unwrap().0, typed(&[]).0);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(losses[0].kind(), LossKind::UnmappedMember);
    assert_eq!(losses[0].text(), "t");

    let refuse = ReadOptions {
        data_loss: DataLoss::Refuse,
        ..options(false)
    };
    let (result, _) = read(&document, refuse).await;
    let Err(DecodeError::DataLoss(lost)) = result else {
        panic!("{result:?}");
    };
    assert_eq!((lost.kind(), lost.text()), (LossKind::UnmappedMember, "t"));
}

#[tokio::test]
async fn the_option_keeps_it() {
    for (context, members, by_default, with_option) in [
        (
            r#"{"t":"urn:t"}"#,
            r#""@reverse":{"t":{"@id":"urn:r"}}"#,
            &[][..],
            &["<urn:r> <urn:t> <urn:s>"][..],
        ),
        // The coercion of the term counts as well.
        (
            r#"{"t":{"@id":"urn:t","@type":"@id"}}"#,
            r#""@reverse":{"t":["urn:r","urn:q"]}"#,
            &[],
            &["<urn:r> <urn:t> <urn:s>", "<urn:q> <urn:t> <urn:s>"],
        ),
        // The type redefines a term.
        (
            r#"{"o":"urn:t"}"#,
            r#""@reverse":{"o":{"@id":"urn:r"}}"#,
            &["<urn:r> <urn:outer> <urn:s>"],
            &["<urn:r> <urn:t> <urn:s>"],
        ),
        // A reverse term in it is forward again.
        (
            r#"{"t":{"@reverse":"urn:t"}}"#,
            r#""@reverse":{"t":{"@id":"urn:r"}}"#,
            &[],
            &["<urn:s> <urn:t> <urn:r>"],
        ),
        // The nodes in the map are objects of their own either way.
        (
            r#"{"t":"urn:t"}"#,
            r#""@reverse":{"o":{"@id":"urn:r","t":"v"}}"#,
            &["<urn:r> <urn:outer> <urn:s>"],
            &["<urn:r> <urn:outer> <urn:s>"],
        ),
        // A context that propagates applies either way.
        (
            r#"{"@propagate":true,"t":"urn:t"}"#,
            r#""@reverse":{"t":{"@id":"urn:r"}}"#,
            &["<urn:r> <urn:t> <urn:s>"],
            &["<urn:r> <urn:t> <urn:s>"],
        ),
        // Outside `@reverse` the option changes nothing.
        (
            r#"{"t":{"@reverse":"urn:t"}}"#,
            r#""t":{"@id":"urn:r","t":{"@id":"urn:q"}}"#,
            &["<urn:r> <urn:t> <urn:s>"],
            &["<urn:r> <urn:t> <urn:s>"],
        ),
    ] {
        let document = document(context, members);
        for (option, expected) in [(false, by_default), (true, with_option)] {
            let (statements, _) = read(&document, options(option)).await;
            assert_eq!(
                statements.unwrap().0,
                typed(expected).0,
                "{option} {document}"
            );
        }
    }
}
