//! Contexts of types and terms where RDFLib applies them. What the option gives
//! is what RDFLib 7.6.0 reads from the same documents.

mod common;

use common::Dataset;
use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DataLoss, DecodeError, JsonLdReader, LossKind, LostData, ReadOptions};

fn options(rdflib_scoped_contexts: bool) -> ReadOptions {
    ReadOptions {
        rdflib_scoped_contexts,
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

/// A node of the type `A`, whose context has `terms` and `n`, with `members`.
/// Outside that context, `n` is another property, and `p` has a context.
fn document(terms: &str, members: &str) -> String {
    format!(
        r#"{{"@context":{{"n":"urn:n","q":"urn:q",
            "p":{{"@id":"urn:p","@context":{{"u":"urn:u"}}}},
            "e":{{"@id":"urn:e","@context":{{}}}},
            "ix":{{"@id":"urn:ix","@container":"@index"}},
            "im":{{"@id":"urn:im","@container":"@id"}},
            "tm":{{"@id":"urn:tm","@container":"@type"}},
            "g":{{"@id":"@nest","@context":{{"n":"urn:nest:n"}}}},
            "B":{{"@id":"urn:B","@context":{{"m":"urn:B:m"}}}},
            "A":{{"@id":"urn:A","@context":{{"n":"urn:A:n"{terms}}}}}}},
            "@id":"urn:s","@type":"A",{members}}}"#
    )
}

/// `statements` and the type of the node, with `A` for its predicate.
fn typed(statements: &[&str]) -> Dataset {
    let mut text = "<urn:s> A <urn:A> .\n".to_owned();
    for statement in statements {
        text += &format!("{statement} .\n");
    }
    let rdf = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    let text = text
        .replace(" A ", &format!(" <{rdf}type> "))
        .replace("<first>", &format!("<{rdf}first>"))
        .replace("<rest>", &format!("<{rdf}rest>"))
        .replace("<nil>", &format!("<{rdf}nil>"));
    Dataset::parse_nquads(text.as_bytes())
}

/// Terms in the context of `A`, members, what JSON-LD 1.1 gives and what RDFLib
/// gives.
type Case = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

async fn check(cases: &[Case]) {
    for (terms, members, by_default, with_option) in cases {
        let document = document(terms, members);
        for (option, expected) in [(false, by_default), (true, with_option)] {
            let (statements, _) = read(&document, options(option)).await;
            let (found, expected) = (statements.unwrap(), typed(expected));
            assert!(found.isomorphic(&expected), "{option} {document} {found:?}");
        }
    }
}

const S_P: &str = "<urn:s> <urn:p> <urn:r>";
const S_Q: &str = "<urn:s> <urn:q> <urn:r>";

#[tokio::test]
async fn the_context_of_a_term_adds_to_that_of_the_type() {
    check(&[
        (
            "",
            r#""p":{"@id":"urn:r","n":"v","u":"w"}"#,
            &[S_P, r#"<urn:r> <urn:n> "v""#, r#"<urn:r> <urn:u> "w""#],
            &[S_P, r#"<urn:r> <urn:A:n> "v""#, r#"<urn:r> <urn:u> "w""#],
        ),
        // An empty one too, and both go on to deeper nodes.
        (
            "",
            r#""e":{"@id":"urn:r","q":{"@id":"urn:r","n":"v"}}"#,
            &[
                "<urn:s> <urn:e> <urn:r>",
                "<urn:r> <urn:q> <urn:r>",
                r#"<urn:r> <urn:n> "v""#,
            ],
            &[
                "<urn:s> <urn:e> <urn:r>",
                "<urn:r> <urn:q> <urn:r>",
                r#"<urn:r> <urn:A:n> "v""#,
            ],
        ),
        // The language of the type.
        (
            r#","@language":"de""#,
            r#""p":{"@id":"urn:r","q":"v"}"#,
            &[S_P, r#"<urn:r> <urn:q> "v""#],
            &[S_P, r#"<urn:r> <urn:q> "v"@de"#],
        ),
        // In a map by type, below the context of that type.
        (
            r#","t":{"@id":"urn:p","@container":"@type","@context":{}}"#,
            r#""t":{"B":{"@id":"urn:r","n":"v","m":"w"}}"#,
            &[
                S_P,
                "<urn:r> A <urn:B>",
                r#"<urn:r> <urn:n> "v""#,
                r#"<urn:r> <urn:B:m> "w""#,
            ],
            &[
                S_P,
                "<urn:r> A <urn:B>",
                r#"<urn:r> <urn:A:n> "v""#,
                r#"<urn:r> <urn:B:m> "w""#,
            ],
        ),
        // Without propagation, the one of the term does not reach the node.
        (
            r#","t":{"@id":"urn:p","@context":{"@propagate":false,"u":"urn:u"}}"#,
            r#""t":{"@id":"urn:r","n":"v","u":"w"}"#,
            &[S_P, r#"<urn:r> <urn:n> "v""#, r#"<urn:r> <urn:u> "w""#],
            &[S_P, r#"<urn:r> <urn:A:n> "v""#],
        ),
        // A term without one leaves the context of the type, as in JSON-LD.
        (
            "",
            r#""q":{"@id":"urn:r","n":"v"}"#,
            &[S_Q, r#"<urn:r> <urn:n> "v""#],
            &[S_Q, r#"<urn:r> <urn:n> "v""#],
        ),
    ])
    .await;
}

#[tokio::test]
async fn sets_lists_and_reverse_keep_the_context_of_the_type() {
    check(&[
        (
            r#","t":{"@id":"urn:q","@type":"@id"}"#,
            r#""t":{"@list":["urn:r"]}"#,
            &[
                "<urn:s> <urn:q> _:l",
                r#"_:l <first> "urn:r""#,
                "_:l <rest> <nil>",
            ],
            &[
                "<urn:s> <urn:q> _:l",
                "_:l <first> <urn:r>",
                "_:l <rest> <nil>",
            ],
        ),
        (
            r#","@language":"de""#,
            r#""q":{"@set":["v"]}"#,
            &[r#"<urn:s> <urn:q> "v""#],
            &[r#"<urn:s> <urn:q> "v"@de"#],
        ),
        // But the nodes in them do not.
        (
            "",
            r#""q":{"@set":[{"@id":"urn:r","n":"v"}]}"#,
            &[S_Q, r#"<urn:r> <urn:n> "v""#],
            &[S_Q, r#"<urn:r> <urn:n> "v""#],
        ),
        (
            r#","t":"urn:q""#,
            r#""@reverse":{"t":{"@id":"urn:r","n":"v"}}"#,
            &[],
            &["<urn:r> <urn:q> <urn:s>", r#"<urn:r> <urn:n> "v""#],
        ),
        (
            "",
            r#""@reverse":{"p":{"@id":"urn:r","n":"v"}}"#,
            &["<urn:r> <urn:p> <urn:s>", r#"<urn:r> <urn:n> "v""#],
            &["<urn:r> <urn:p> <urn:s>", r#"<urn:r> <urn:A:n> "v""#],
        ),
    ])
    .await;
}

#[tokio::test]
async fn index_maps_nests_and_references_leave_the_context_of_the_type() {
    check(&[
        (
            "",
            r#""ix":{"a":{"@id":"urn:r","n":"v"}}"#,
            &["<urn:s> <urn:ix> <urn:r>", r#"<urn:r> <urn:A:n> "v""#],
            &["<urn:s> <urn:ix> <urn:r>", r#"<urn:r> <urn:n> "v""#],
        ),
        (
            "",
            r#""im":{"urn:r":{"n":"v"}}"#,
            &["<urn:s> <urn:im> <urn:r>", r#"<urn:r> <urn:n> "v""#],
            &["<urn:s> <urn:im> <urn:r>", r#"<urn:r> <urn:n> "v""#],
        ),
        (
            "",
            r#""tm":{"B":{"@id":"urn:r","n":"v","m":"w"}}"#,
            &[
                "<urn:s> <urn:tm> <urn:r>",
                "<urn:r> A <urn:B>",
                r#"<urn:r> <urn:n> "v""#,
                r#"<urn:r> <urn:B:m> "w""#,
            ],
            &[
                "<urn:s> <urn:tm> <urn:r>",
                "<urn:r> A <urn:B>",
                r#"<urn:r> <urn:n> "v""#,
                r#"<urn:r> <urn:B:m> "w""#,
            ],
        ),
        (
            "",
            r#""n":"v","@nest":{"n":"x"}"#,
            &[r#"<urn:s> <urn:A:n> "v""#, r#"<urn:s> <urn:A:n> "x""#],
            &[r#"<urn:s> <urn:A:n> "v""#, r#"<urn:s> <urn:n> "x""#],
        ),
        // The context of the nesting term does not count, that of a type does.
        (
            "",
            r#""g":{"n":"x"}"#,
            &[r#"<urn:s> <urn:nest:n> "x""#],
            &[r#"<urn:s> <urn:n> "x""#],
        ),
        (
            "",
            r#""q":{"@id":"urn:r","@nest":{"@type":"A","n":"x"}}"#,
            &[S_Q, "<urn:r> A <urn:A>", r#"<urn:r> <urn:n> "x""#],
            &[S_Q, "<urn:r> A <urn:A>", r#"<urn:r> <urn:A:n> "x""#],
        ),
        (
            r#","f":"urn:f:""#,
            r#""q":{"@id":"f:x"}"#,
            &["<urn:s> <urn:q> <urn:f:x>"],
            &["<urn:s> <urn:q> <f:x>"],
        ),
    ])
    .await;
}

/// The type of a node in a node is looked up where the node is.
#[tokio::test]
async fn a_type_can_be_defined_by_the_type_around_it() {
    check(&[(
        r#","B":{"@id":"urn:other","@context":{"m":"urn:other:m"}}"#,
        r#""q":{"@id":"urn:r","@type":"B","n":"v","m":"w"}"#,
        &[
            S_Q,
            "<urn:r> A <urn:B>",
            r#"<urn:r> <urn:n> "v""#,
            r#"<urn:r> <urn:B:m> "w""#,
        ],
        &[
            S_Q,
            "<urn:r> A <urn:B>",
            r#"<urn:r> <urn:n> "v""#,
            r#"<urn:r> <urn:other:m> "w""#,
        ],
    )])
    .await;
}

/// By default, a member that only the context of the type defines is a loss
/// where that context does not apply.
#[tokio::test]
async fn a_member_without_a_meaning_is_told() {
    for members in [
        r#""p":{"@id":"urn:r","t":"v"}"#,
        r#""@reverse":{"t":{"@id":"urn:r"}}"#,
    ] {
        let document = document(r#","t":"urn:t""#, members);
        let (_, losses) = read(&document, options(false)).await;
        let losses: Vec<_> = losses
            .iter()
            .map(|lost| (lost.kind(), lost.text()))
            .collect();
        assert_eq!(losses, [(LossKind::UnmappedMember, "t")], "{document}");
        let refuse = ReadOptions {
            data_loss: DataLoss::Refuse,
            ..options(false)
        };
        let (result, _) = read(&document, refuse).await;
        assert!(
            matches!(result, Err(DecodeError::DataLoss(_))),
            "{document}"
        );
        let (_, losses) = read(&document, options(true)).await;
        assert!(losses.is_empty(), "{document}: {losses:?}");
    }
}
