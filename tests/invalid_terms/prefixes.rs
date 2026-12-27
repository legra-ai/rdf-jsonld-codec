//! An ignored term that is meant for a prefix: its compact IRIs are left out.

use rdf_jsonld_codec::{JsonLdErrorCode, LossKind, ReadOptions};

use crate::common::Dataset;
use crate::reading::{Reading, options};

/// Definitions of `t` whose author means a prefix.
const PREFIXES: [&str; 6] = [
    r#""http://e.org/{x}#""#,
    r#""http://[x]/""#,
    r#""http://e.org/a b?""#,
    r#""http://e.org/a b:""#,
    r#"{"@id":"http://e.org/a b/"}"#,
    r#"{"@id":"http://e.org/a b","@prefix":true}"#,
];

/// Definitions of `t` that are invalid, but not meant for a prefix.
const OTHERS: [&str; 3] = [
    r#""http://e.org/a b""#,
    r#"{"@id":"http://e.org/a b"}"#,
    r#"{"@id":"http://e.org/{x}#","@prefix":false}"#,
];

/// Contexts for `t`, with other terms in the place of `TERMS`.
const CONTEXTS: [&str; 3] = [
    r#"{"@vocab":"urn:v:","t":DEFTERMS}"#,
    r#"[{"@vocab":"urn:v:","t":"urn:t:"},{"t":DEFTERMS}]"#,
    r#"[{"t":DEFTERMS},{"@vocab":"urn:v:"}]"#,
];

fn documents(terms: &str, members: &str, definitions: &[&str]) -> Vec<String> {
    let contexts = CONTEXTS.iter().flat_map(|context| {
        let definitions = definitions.iter();
        definitions.map(move |definition| context.replace("DEF", definition))
    });
    contexts
        .map(|context| {
            let context = context.replace("TERMS", terms);
            format!(r#"{{"@context":{context},"@id":"urn:s","p":"w",{members}}}"#)
        })
        .collect()
}

/// Uses of `t:x`: other terms, members and the text of the loss.
const USES: [(&str, &str, &str); 19] = [
    ("", r#""t:x":"v""#, "t:x"),
    ("", r#""@type":"t:x""#, "t:x"),
    ("", r#""@type":["t:x"]"#, "t:x"),
    ("", r#""q":{"@id":"t:x"}"#, "t:x"),
    ("", r#""q":{"@id":"t:x","p":"v"}"#, "t:x"),
    ("", r#""@included":{"@id":"t:x","p":"v"}"#, "t:x"),
    // Not the string "v", nor the number 1.
    ("", r#""q":{"@value":"v","@type":"t:x"}"#, "t:x"),
    ("", r#""q":[{"@value":1,"@type":"t:x"}]"#, "t:x"),
    ("", r#""@reverse":{"t:x":{"@id":"urn:o"}}"#, "t:x"),
    ("", r#""@reverse":{"q":{"@id":"t:x"}}"#, "t:x"),
    (
        r#","q":{"@id":"urn:v:q","@type":"@id"}"#,
        r#""q":"t:x""#,
        "t:x",
    ),
    (
        r#","q":{"@id":"urn:v:q","@type":"@vocab"}"#,
        r#""q":"t:x""#,
        "t:x",
    ),
    // Terms made from it.
    (r#","u":"t:x""#, r#""u":"v""#, "u"),
    (r#","u":"t:""#, r#""u:x":"v""#, "u:x"),
    (r#","t:x":{"@type":"@id"}"#, r#""t:x":"urn:o""#, "t:x"),
    (r#","t:x":{"@id":"http://e.org/x"}"#, r#""t:x":"v""#, "t:x"),
    (r#","u":{"@id":"urn:u","@type":"t:x"}"#, r#""u":"v""#, "u"),
    (r#","u":{"@reverse":"t:x"}"#, r#""u":{"@id":"urn:o"}"#, "u"),
    // As the key of a map.
    (
        r#","q":{"@id":"urn:v:q","@container":"@id"}"#,
        r#""q":{"t:x":{"p":"v"}}"#,
        "t:x",
    ),
];

#[tokio::test]
async fn a_compact_iri_is_left_out_and_told() {
    let expected = Dataset::parse_nquads(b"<urn:s> <urn:v:p> \"w\" .\n");
    for (terms, members, lost) in USES {
        for document in documents(terms, members, &PREFIXES) {
            let reading = Reading::of(&document, options()).await;
            assert_eq!(reading.dataset().0, expected.0, "{document}");
            assert_eq!(reading.ignored(&document)[0], "t", "{document}");
            let told = reading.losses.iter().any(|loss| {
                loss.text() == lost
                    && matches!(loss.kind(), LossKind::UnmappedMember | LossKind::InvalidIri)
            });
            assert!(told, "{document}: {:?}", reading.losses);
        }
        // Without the option, the error of the specification.
        for document in documents(terms, members, &PREFIXES) {
            let strict = ReadOptions {
                ignore_invalid_terms: false,
                ..options()
            };
            let reading = Reading::of(&document, strict).await;
            assert!(reading.code().is_some(), "{document}");
        }
    }
}

/// The value of a type map stays, without that type.
#[tokio::test]
async fn a_type_map_keeps_its_nodes() {
    let terms = r#","q":{"@id":"urn:v:q","@container":"@type"}"#;
    for document in documents(terms, r#""q":{"t:x":{"@id":"urn:o"}}"#, &PREFIXES) {
        let reading = Reading::of(&document, options()).await;
        assert_eq!(reading.predicates(), ["urn:v:q", "urn:v:p"], "{document}");
        let told = |loss: &rdf_jsonld_codec::LostData| loss.text() == "t:x";
        assert!(reading.losses.iter().any(told), "{document}");
    }
}

/// So does that of a map with such a property for its keys.
#[tokio::test]
async fn an_index_map_keeps_its_nodes() {
    // The order of the terms does not count.
    for term in ["q", "z"] {
        let terms =
            format!(r#","{term}":{{"@id":"urn:v:q","@container":"@index","@index":"t:x"}}"#);
        let members = format!(r#""{term}":{{"a":{{"@id":"urn:o"}}}}"#);
        for document in documents(&terms, &members, &PREFIXES) {
            let reading = Reading::of(&document, options()).await;
            assert_eq!(reading.quads().len(), 2, "{document}");
            let told = |loss: &rdf_jsonld_codec::LostData| loss.text() == "t:x";
            assert!(reading.losses.iter().any(told), "{document}");
        }
    }
}

/// No term would have a meaning.
#[tokio::test]
async fn a_vocabulary_is_an_error() {
    for definition in PREFIXES {
        let document = format!(
            r#"{{"@context":[{{"t":{definition}}},{{"@vocab":"t:v/"}}],"@id":"urn:s","p":"w"}}"#
        );
        let reading = Reading::of(&document, options()).await;
        let code = Some(JsonLdErrorCode::InvalidVocabMapping);
        assert_eq!(reading.code(), code, "{document}");
    }
}

#[tokio::test]
async fn a_list_never_loses_an_item() {
    for (terms, members) in [
        ("", r#""q":{"@list":["a",{"@id":"t:x"}]}"#),
        ("", r#""q":{"@list":["a",{"@value":"v","@type":"t:x"}]}"#),
        ("", r#""q":{"@list":[{"@list":[{"@id":"t:x"}]}]}"#),
        ("", r#""q":{"@list":[{"@language":"en","t:x":"v"}]}"#),
        (
            r#","q":{"@id":"urn:v:q","@type":"@id","@container":"@list"}"#,
            r#""q":["urn:o","t:x"]"#,
        ),
    ] {
        for document in documents(terms, members, &PREFIXES) {
            let reading = Reading::of(&document, options()).await;
            let code = Some(JsonLdErrorCode::InvalidIriMapping);
            assert_eq!(reading.code(), code, "{document}");
        }
    }
}

/// `t:x` is an IRI if `t` is not meant for a prefix, and `t://x` always is.
#[tokio::test]
async fn other_iris_stay() {
    for (members, definitions) in [
        (r#""t:x":"v""#, &OTHERS[..]),
        (r#""t://x":"v""#, &PREFIXES[..]),
    ] {
        for document in documents("", members, definitions) {
            let reading = Reading::of(&document, options()).await;
            assert_eq!(reading.quads().len(), 2, "{document}");
        }
    }
}

/// The term itself is null, whatever it is meant for.
#[tokio::test]
async fn the_term_itself_is_null() {
    let datatype = r#""q":{"@value":"v","@type":"t"}"#;
    for document in documents("", datatype, &PREFIXES) {
        let reading = Reading::of(&document, options()).await;
        let code = Some(JsonLdErrorCode::InvalidTypedValue);
        assert_eq!(reading.code(), code, "{document}");
    }
}
