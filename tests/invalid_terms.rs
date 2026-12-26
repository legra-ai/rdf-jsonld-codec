//! Terms without a valid IRI, which a reader can ignore.

mod common;

use common::Dataset;
use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DataLoss, DecodeError, ExpandContext, JsonLdErrorCode, JsonLdReader, LossKind, LostData,
    ProcessingMode, ReadOptions, ReaderBuffers,
};
use rdf_structural_model::Quad;

fn options() -> ReadOptions {
    ReadOptions {
        ignore_invalid_terms: true,
        ..ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    }
}

struct Reading {
    result: Result<Vec<Quad>, DecodeError>,
    losses: Vec<LostData>,
}

impl Reading {
    async fn of(document: &str, options: ReadOptions) -> Self {
        let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
        let mut quads = Vec::new();
        let result = loop {
            match reader.next_quad().await {
                Ok(Some(quad)) => quads.push(quad),
                Ok(None) => break Ok(quads),
                Err(error) => break Err(error),
            }
        };
        let losses = std::iter::from_fn(|| reader.next_loss()).collect();
        Self { result, losses }
    }

    fn quads(&self) -> &[Quad] {
        self.result.as_ref().unwrap()
    }

    fn code(&self) -> Option<JsonLdErrorCode> {
        match &self.result {
            Err(DecodeError::Syntax(error)) => Some(error.code()),
            _ => None,
        }
    }

    fn predicates(&self) -> Vec<&str> {
        let quads = self.quads().iter();
        quads
            .map(|quad| quad.triple().predicate().as_str())
            .collect()
    }

    fn dataset(&self) -> Dataset {
        let mut dataset = Dataset::default();
        for quad in self.quads() {
            dataset.insert_quad(quad);
        }
        dataset
    }

    /// The terms told as ignored, each at its name in `document`.
    fn ignored(&self, document: &str) -> Vec<&str> {
        let of_terms = |lost: &&LostData| lost.kind() == LossKind::InvalidTerm;
        let terms = self.losses.iter().filter(of_terms);
        terms
            .map(|lost| {
                let place = lost.position().unwrap().byte_offset();
                let rest = &document[usize::try_from(place).unwrap()..];
                assert!(
                    rest.starts_with(&format!(r#""{}":"#, lost.text())),
                    "{rest}"
                );
                lost.text()
            })
            .collect()
    }
}

/// Definitions of `t` that have a relative or invalid IRI.
const INVALID: [&str; 11] = [
    r#""x""#,
    r#""""#,
    r#""../x""#,
    r#""http://e.org/a b""#,
    r#""http://e.org/%zz""#,
    r#"{"@id":"x"}"#,
    r#"{"@id":"x","@type":"@id","@container":"@set"}"#,
    r#"{"@type":"@id"}"#,
    r#"{"@id":"http://e.org/a b"}"#,
    r#"{"@id":"http://e.org/a b/","@prefix":true}"#,
    r#"{"@id":"x","@context":{"@vocab":"urn:w:"}}"#,
];

#[tokio::test]
async fn a_term_without_a_valid_iri_is_ignored() {
    for definition in INVALID {
        let document = format!(
            r#"{{"@context":{{"t":{definition},"p":"urn:p"}},"@id":"urn:s","t":"v","p":"w"}}"#
        );
        let reading = Reading::of(&document, options()).await;
        assert_eq!(reading.predicates(), ["urn:p"], "{document}");
        assert_eq!(reading.ignored(&document), ["t"], "{document}");
        // The use is a loss as well.
        assert_eq!(reading.losses.len(), 2, "{:?}", reading.losses);
        assert_eq!(reading.losses[1].kind(), LossKind::UnmappedMember);
        assert!(reading.losses[1].position().is_some());

        let refuse = ReadOptions {
            data_loss: DataLoss::Refuse,
            ..options()
        };
        let reading = Reading::of(&document, refuse).await;
        let Err(DecodeError::DataLoss(lost)) = &reading.result else {
            panic!("{document}: {:?}", reading.result);
        };
        assert_eq!((lost.kind(), lost.text()), (LossKind::InvalidTerm, "t"));

        // Without the option, the error of the specification.
        for data_loss in [DataLoss::Allow, DataLoss::Refuse] {
            let strict = ReadOptions {
                data_loss,
                ignore_invalid_terms: false,
                ..options()
            };
            let reading = Reading::of(&document, strict).await;
            assert!(reading.code().is_some(), "{document}");
            assert!(reading.losses.is_empty());
        }
    }
}

/// A use of an ignored term gives no statement, whatever the vocabulary.
#[tokio::test]
async fn a_member_gives_nothing() {
    for definition in INVALID {
        let mut contexts = vec![format!(r#"[{{"t":{definition}}},{{"@vocab":"urn:v:"}}]"#)];
        // Beside a vocabulary, a relative IRI is valid.
        if definition.contains("http://") {
            contexts.push(format!(
                r#"[{{"t":"urn:t","@vocab":"urn:v:"}},{{"t":{definition}}}]"#
            ));
            contexts.push(format!(r#"{{"@vocab":"urn:v:","t":{definition}}}"#));
        }
        for context in contexts {
            let document = format!(r#"{{"@context":{context},"@id":"urn:s","t":"v","p":"w"}}"#);
            let reading = Reading::of(&document, options()).await;
            assert_eq!(reading.predicates(), ["urn:v:p"], "{document}");
            assert_eq!(reading.ignored(&document), ["t"], "{document}");
        }
    }
}

/// The definition of `t` that the next test ignores, and what a valid one is.
const BROKEN: &str = "http://e.org/a b/";
const VALID: &str = "http://e.org/ab/";

#[tokio::test]
async fn a_use_never_adds_or_changes_a_statement() {
    const P: &str = "<urn:s> <urn:v:p> <urn:o> .\n";
    // Terms besides `t`, members, and the statements.
    for (terms, members, expected) in [
        // As a member, a type and a type of a value.
        (r#""#, r#""t":"v""#, ""),
        ("", r#""@type":"t""#, ""),
        (
            "",
            r#""@type":["t","t:x","U"]"#,
            "<urn:s> <TYPE> <urn:v:U> .\n",
        ),
        ("", r#""q":{"@value":"1","@type":"t"}"#, ""),
        ("", r#""q":{"@value":"1","@type":"t:x"}"#, ""),
        // As the prefix of a compact IRI.
        ("", r#""t:x":"v""#, ""),
        ("", r#""@type":"t:x""#, ""),
        ("", r#""q":{"@id":"t:x"}"#, ""),
        (
            "",
            r#""q":{"@id":"t:x","r":{"@id":"urn:o","p":{"@id":"urn:o"}}}"#,
            "<urn:o> <urn:v:p> <urn:o> .\n",
        ),
        (
            "",
            r#""@included":{"@id":"t:x","p":"v","@reverse":{"p":{"@id":"urn:o"}}}"#,
            "",
        ),
        ("", r#""@graph":{"@id":"t:x","p":"v"}"#, ""),
        (
            "",
            r#""@included":{"@id":"t:x","@graph":{"@id":"urn:s","p":"v"}}"#,
            "",
        ),
        // This is no compact IRI.
        (
            "",
            r#""q":{"@id":"t://x"}"#,
            "<urn:s> <urn:v:q> <t://x> .\n",
        ),
        // In the values of a term.
        (r#","q":{"@type":"@id"}"#, r#""q":["t:x"]"#, ""),
        (r#","q":{"@type":"@vocab"}"#, r#""q":["t","t:x"]"#, ""),
        // A list keeps the places of its items.
        (
            r#","q":{"@type":"@vocab","@container":"@list"}"#,
            r#""q":["t","urn:o"]"#,
            "<urn:s> <urn:v:q> _:a .\n_:a <REST> _:b .\n_:b <FIRST> <urn:o> .\n_:b <REST> <NIL> .\n",
        ),
        (
            "",
            r#""q":{"@list":[{"@value":"1","@type":"t:x"},{"@id":"urn:o"}]}"#,
            "<urn:s> <urn:v:q> _:a .\n_:a <REST> _:b .\n_:b <FIRST> <urn:o> .\n_:b <REST> <NIL> .\n",
        ),
        // Reversed.
        (
            "",
            r#""@reverse":{"t":{"@id":"urn:o"},"t:x":{"@id":"urn:o"}}"#,
            "",
        ),
        ("", r#""@reverse":{"p":{"@id":"t:x"}}"#, ""),
        // Terms made from it.
        (r#","u":"t:x""#, r#""u":"v","u:y":"v""#, ""),
        (r#","u":"t""#, r#""u":"v""#, ""),
        (r#","u":{"@id":"t:x","@type":"@id"}"#, r#""u":"urn:o""#, ""),
        (r#","t:x":{"@type":"@id"}"#, r#""t:x":"urn:o""#, ""),
        (r#","t:x":{"@id":"http://e.org/ab/x"}"#, r#""t:x":"v""#, ""),
        // In nested properties.
        (
            r#","n":"@nest""#,
            r#""n":{"t":"v","t:x":"v","@type":"t"}"#,
            "",
        ),
        ("", r#""t":{"p":"v"}"#, ""),
        // As the key of a map.
        (
            r#","q":{"@container":"@id"}"#,
            r#""q":{"t:x":{"p":"v"}}"#,
            "",
        ),
        (
            r#","q":{"@container":"@type"}"#,
            r#""q":{"t":{"@id":"urn:o"},"t:x":{"@id":"urn:o"}}"#,
            "<urn:s> <urn:v:q> <urn:o> .\n",
        ),
        (
            r#","q":{"@container":["@graph","@id"]}"#,
            r#""q":{"t:x":{"@id":"urn:s","p":"v"}}"#,
            "",
        ),
    ] {
        for context in [
            format!(r#"{{"@vocab":"urn:v:","t":"{BROKEN}"{terms}}}"#),
            // The vocabulary and an outer definition do not count either.
            format!(r#"[{{"@vocab":"urn:v:","t":"urn:t:"}},{{"t":"{BROKEN}"{terms}}}]"#),
        ] {
            let document = format!(
                r#"{{"@context":{context},"@id":"urn:s","p":{{"@id":"urn:o"}},{members}}}"#
            );
            let reading = Reading::of(&document, options()).await;
            let expected = format!("{P}{expected}")
                .replace("<TYPE>", "<RDFtype>")
                .replace("<REST>", "<RDFrest>")
                .replace("<FIRST>", "<RDFfirst>")
                .replace("<NIL>", "<RDFnil>")
                .replace("RDF", "http://www.w3.org/1999/02/22-rdf-syntax-ns#");
            let found = reading.dataset();
            let expected = Dataset::parse_nquads(expected.as_bytes());
            assert!(found.isomorphic(&expected), "{document}: {found:?}");
            assert_eq!(reading.ignored(&document)[0], "t");
            // Each use is told as well.
            let told = reading
                .losses
                .iter()
                .any(|lost| matches!(lost.kind(), LossKind::UnmappedMember | LossKind::InvalidIri));
            assert!(
                told || members.contains("//"),
                "{document}: {:?}",
                reading.losses
            );

            // No statement but those of the document with a valid IRI.
            let valid = Reading::of(&document.replace(BROKEN, VALID), options()).await;
            let valid = valid.dataset();
            if !valid.has_blank() {
                assert!(found.0.is_subset(&valid.0), "{document}");
            }
        }
    }
}

#[tokio::test]
async fn the_rest_of_the_context_counts() {
    for (context, node, predicates) in [
        // Later contexts can define the term.
        (r#"[{"t":"x"},{"t":"urn:t"}]"#, r#""t":1"#, &["urn:t"][..]),
        // In the context of a term.
        (
            r#"{"p":{"@id":"urn:p","@context":{"t":"x"}}}"#,
            r#""p":{"t":1}"#,
            &["urn:p"],
        ),
        // The type is lost, but its context applies.
        (
            r#"{"p":"urn:p","t":{"@id":"x","@context":{"p":"urn:of-t"}}}"#,
            r#""@type":"t","p":1"#,
            &["urn:of-t"],
        ),
        // As a vocabulary.
        (r#"[{"t":"x"},{"@vocab":"t:"}]"#, r#""a":1"#, &[]),
        (r#"[{"t":"x"},{"@vocab":"t"}]"#, r#""a":1,"@type":"b""#, &[]),
        // The property of an index.
        (
            r#"[{"i":"urn:i","p":{"@id":"urn:p","@container":"@index","@index":"i"}},{"i":"x"}]"#,
            r#""p":{"1":{"@id":"urn:o"}}"#,
            &["urn:p"],
        ),
        // JSON-LD 1.1 never takes such a term for a prefix.
        (r#"{"t":{"@id":"x"}}"#, r#""t:a":1"#, &["t:a"]),
    ] {
        let document = format!(r#"{{"@context":{context},"@id":"urn:s",{node}}}"#);
        let reading = Reading::of(&document, options()).await;
        assert_eq!(reading.predicates(), predicates, "{document}");
        assert_eq!(reading.ignored(&document).len(), 1, "{document}");
    }
}

#[tokio::test]
async fn in_json_ld_1_0_every_term_is_a_prefix() {
    let document = r#"{"@context":{"@vocab":"urn:v:","t":{"@id":"http://e.org/a b"}},"@id":"urn:s",
        "t":1,"t:a":1,"p":{"@id":"t:a"}}"#;
    let options = ReadOptions {
        processing_mode: ProcessingMode::JsonLd1_0,
        ..options()
    };
    let reading = Reading::of(document, options).await;
    assert!(reading.quads().is_empty());
    assert_eq!(reading.ignored(document), ["t"]);
}

#[tokio::test]
async fn other_mistakes_stay_errors() {
    for (context, code) in [
        (r#"{"t":1}"#, JsonLdErrorCode::InvalidTermDefinition),
        (r#"{"t":{"@id":1}}"#, JsonLdErrorCode::InvalidIriMapping),
        (
            r#"{"i":"@id","t":{"@reverse":"i"}}"#,
            JsonLdErrorCode::InvalidIriMapping,
        ),
        // Such a term has an IRI, but means something else.
        (
            r#"{"@vocab":"urn:v:","t":{"@id":"urn:t","@type":"x y"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@type":"date"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"x","@type":"date"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@container":"@index","@index":"x"}}"#,
            JsonLdErrorCode::InvalidTermDefinition,
        ),
        (
            r#"{"@vocab":"urn:v:","t":{"@reverse":"http://e.org/a b"}}"#,
            JsonLdErrorCode::InvalidIriMapping,
        ),
        // These build on an ignored term.
        (
            r#"{"u":"x","t":{"@id":"urn:t","@type":"u"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"u":"x","t":{"@reverse":"u:a"}}"#,
            JsonLdErrorCode::InvalidIriMapping,
        ),
        // The rest of the definition of an ignored term.
        (
            r#"{"t":{"@id":"x","@container":"y"}}"#,
            JsonLdErrorCode::InvalidContainerMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@type":1}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@type":"_:b"}}"#,
            JsonLdErrorCode::InvalidTypeMapping,
        ),
        (
            r#"{"t":{"@id":"urn:t","@container":"x"}}"#,
            JsonLdErrorCode::InvalidContainerMapping,
        ),
        (
            r#"{"t":"u:a","u":"t:b"}"#,
            JsonLdErrorCode::CyclicIriMapping,
        ),
        (r#"{"@id":"x"}"#, JsonLdErrorCode::KeywordRedefinition),
        (r#"{"@base":"x"}"#, JsonLdErrorCode::InvalidBaseIri),
        // Ignoring it would undo the protection.
        (
            r#"[{"@protected":true,"t":"urn:t"},{"t":"x"}]"#,
            JsonLdErrorCode::InvalidIriMapping,
        ),
    ] {
        let document = format!(r#"{{"@context":{context},"@id":"urn:s","t":1}}"#);
        let reading = Reading::of(&document, options()).await;
        assert_eq!(reading.code(), Some(code), "{document}");
    }
}

/// Every definition is told where it is, once, however often its context
/// applies or repeats, and also to a reader with the buffers of another one.
#[tokio::test]
async fn each_definition_is_told_once() {
    let item = r#"{"@context":{"t":"x","p":{"@id":"urn:p","@context":{"u":"y"}}},
        "p":[{"u":1},{"u":2}],"q":{"p":{"u":3}}}"#;
    let document = format!("[{item},{item},{item}]");
    let mut buffers = ReaderBuffers::new();
    for _ in 0..2 {
        let mut reader =
            JsonLdReader::with_buffers(document.as_bytes(), options(), buffers).unwrap();
        while reader.next_quad().await.unwrap().is_some() {}
        let mut places: Vec<u64> = std::iter::from_fn(|| reader.next_loss())
            .filter(|lost| lost.kind() == LossKind::InvalidTerm)
            .map(|lost| lost.position().unwrap().byte_offset())
            .collect();
        assert_eq!(places.len(), 6);
        places.dedup();
        assert_eq!(places.len(), 6);
        buffers = reader.into_buffers();
    }
}

#[tokio::test]
async fn a_context_from_the_caller_can_have_one() {
    let options = ReadOptions {
        expand_context: Some(ExpandContext::Json(r#"{"t":"x","p":"urn:p"}"#.to_owned())),
        ..options()
    };
    let reading = Reading::of(r#"{"@id":"urn:s","p":1,"t":2}"#, options).await;
    assert_eq!(reading.predicates(), ["urn:p"]);
    assert_eq!(reading.losses[0].kind(), LossKind::InvalidTerm);
    // It is not in the document.
    assert_eq!(reading.losses[0].position(), None);
}
