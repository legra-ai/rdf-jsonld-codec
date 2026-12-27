//! An ignored term is read as null.

use rdf_jsonld_codec::{JsonLdErrorCode, ProcessingMode, ReadOptions};

use crate::common::Dataset;
use crate::reading::{INVALID, Reading, options};

/// Read `document` with `definition` in the place of `DEF`, and compare it with
/// the document that has null there.
async fn read_as_null(document: &str, definition: &str, options: ReadOptions) -> Reading {
    let null = ReadOptions {
        ignore_invalid_terms: false,
        ..options.clone()
    };
    let null = Reading::of(&document.replace("DEF", "null"), null).await;
    let document = document.replace("DEF", definition);
    let reading = Reading::of(&document, options).await;
    assert_eq!(reading.code(), null.code(), "{document}");
    if reading.result.is_ok() {
        assert_eq!(reading.quads(), null.quads(), "{document}");
        assert_eq!(reading.ignored(&document)[0], "t", "{document}");
    }
    reading
}

/// Definitions of `t` that are invalid beside a vocabulary as well.
const BROKEN: [&str; 4] = [
    r#""http://e.org/a b""#,
    r#"{"@id":"http://e.org/a b/","@prefix":false}"#,
    r#"{"@id":"http://e.org/a b","@type":"@vocab","@container":["@list"]}"#,
    r#"{"@id":"http://e.org/a b","@context":{"@vocab":"urn:w:"},"@protected":true}"#,
];

/// Contexts for `t`, with other terms in the place of `TERMS`.
const CONTEXTS: [&str; 4] = [
    r#"{"@vocab":"urn:v:","t":DEFTERMS}"#,
    // The vocabulary and an outer definition do not count either.
    r#"[{"@vocab":"urn:v:","t":"urn:t:"},{"t":DEFTERMS}]"#,
    r#"[{"@vocab":"urn:v:","t":DEFTERMS},{"@vocab":"urn:v:"}]"#,
    r#"{"@vocab":"urn:v:","@protected":true,"t":DEFTERMS}"#,
];

#[tokio::test]
async fn a_term_is_read_as_null() {
    // Terms besides `t`, members, and the statements.
    for (terms, members, expected) in [
        // As a member, a type and in nested properties.
        ("", r#""t":"v""#, ""),
        ("", r#""t":{"p":"v"}"#, ""),
        ("", r#""@type":"t""#, ""),
        (
            "",
            r#""@type":["t","t:x","U"]"#,
            "<urn:s> <TYPE> <t:x> .\n<urn:s> <TYPE> <urn:v:U> .\n",
        ),
        (
            r#","n":"@nest""#,
            r#""n":{"t":"v","t:x":"v","@type":"t"}"#,
            "<urn:s> <t:x> \"v\" .\n",
        ),
        ("", r#""@reverse":{"t":{"@id":"urn:o"}}"#, ""),
        // It is no prefix.
        ("", r#""t:x":"v""#, "<urn:s> <t:x> \"v\" .\n"),
        ("", r#""@type":"t:x""#, "<urn:s> <TYPE> <t:x> .\n"),
        ("", r#""q":{"@id":"t:x"}"#, "<urn:s> <urn:v:q> <t:x> .\n"),
        (
            "",
            r#""q":{"@value":"1","@type":"t:x"}"#,
            "<urn:s> <urn:v:q> \"1\"^^<t:x> .\n",
        ),
        (
            "",
            r#""q":{"@list":[{"@id":"t:x"}]}"#,
            "<urn:s> <urn:v:q> _:a .\n_:a <FIRST> <t:x> .\n_:a <REST> <NIL> .\n",
        ),
        // In the values of a term.
        (
            r#","q":{"@type":"@vocab"}"#,
            r#""q":["t","t:x"]"#,
            "<urn:s> <urn:v:q> <t:x> .\n",
        ),
        // Terms made from it.
        (
            r#","u":"t:x""#,
            r#""u":"v","u:y":"v""#,
            "<urn:s> <t:x> \"v\" .\n<urn:s> <u:y> \"v\" .\n",
        ),
        (
            r#","t:x":{"@type":"@id"}"#,
            r#""t:x":"urn:o""#,
            "<urn:s> <t:x> <urn:o> .\n",
        ),
        // As the key of a map.
        (
            r#","q":{"@container":"@id"}"#,
            r#""q":{"t:x":{"p":"v"}}"#,
            "<urn:s> <urn:v:q> <t:x> .\n<t:x> <urn:v:p> \"v\" .\n",
        ),
        (
            r#","q":{"@container":"@type"}"#,
            r#""q":{"t":{"@id":"urn:o"}}"#,
            "<urn:s> <urn:v:q> <urn:o> .\n",
        ),
    ] {
        for (context, definition) in CONTEXTS.iter().flat_map(|context| {
            let definitions = BROKEN.iter();
            definitions.map(move |definition| (context.replace("TERMS", terms), definition))
        }) {
            let document = format!(r#"{{"@context":{context},"@id":"urn:s",{members}}}"#);
            let reading = read_as_null(&document, definition, options()).await;
            let expected = expected
                .replace("<TYPE>", "<RDFtype>")
                .replace("<REST>", "<RDFrest>")
                .replace("<FIRST>", "<RDFfirst>")
                .replace("<NIL>", "<RDFnil>")
                .replace("RDF", "http://www.w3.org/1999/02/22-rdf-syntax-ns#");
            let found = reading.dataset();
            let expected = Dataset::parse_nquads(expected.as_bytes());
            assert!(found.isomorphic(&expected), "{document}: {found:?}");
        }
    }
}

/// What null does not allow is an error.
#[tokio::test]
async fn null_can_be_an_error() {
    use JsonLdErrorCode::{InvalidIriMapping, InvalidTypeMapping, InvalidTypedValue};
    for (terms, members, code) in [
        ("", r#""q":{"@value":"v","@type":"t"}"#, InvalidTypedValue),
        (
            "",
            r#""q":{"@list":[{"@value":"v","@type":"t"}]}"#,
            InvalidTypedValue,
        ),
        (r#","u":"t""#, r#""u":"v""#, InvalidIriMapping),
        (
            r#","u":{"@id":"urn:u","@type":"t"}"#,
            r#""u":"v""#,
            InvalidTypeMapping,
        ),
        (
            r#","t:x":{"@id":"http://e.org/x"}"#,
            r#""t:x":"v""#,
            InvalidIriMapping,
        ),
    ] {
        for context in CONTEXTS {
            let context = context.replace("TERMS", terms);
            let document = format!(r#"{{"@context":{context},"@id":"urn:s",{members}}}"#);
            let strict = ReadOptions {
                ignore_invalid_terms: false,
                ..options()
            };
            let null = Reading::of(&document.replace("DEF", "null"), strict).await;
            assert_eq!(null.code(), Some(code), "{document}");
            // A term whose whole IRI is `t` has no valid IRI itself.
            if !terms.starts_with(r#","u":"t""#) {
                read_as_null(&document, BROKEN[0], options()).await;
            }
        }
    }
}

/// Null takes these items out of a list, which the option does not allow.
#[tokio::test]
async fn a_list_never_loses_an_item() {
    for (terms, members) in [
        (
            r#","q":{"@type":"@vocab","@container":"@list"}"#,
            r#""q":["urn:o","t"]"#,
        ),
        (
            r#","q":{"@type":"@vocab","@container":"@list"}"#,
            r#""q":"t""#,
        ),
        (
            r#","q":{"@type":"@vocab","@container":"@list"}"#,
            r#""q":[["t"]]"#,
        ),
        (
            r#","q":{"@type":"@vocab"}"#,
            r#""q":{"@list":["urn:o",{"@set":["t"]}]}"#,
        ),
        // These have another meaning without the member.
        ("", r#""q":{"@list":[{"@language":"en","t":"v"}]}"#),
        ("", r#""q":{"@list":[{"@value":null,"t":"v"}]}"#),
        (
            r#","n":"@nest""#,
            r#""q":{"@list":[{"@language":"en","n":[{"t":"v"}]}]}"#,
        ),
    ] {
        for (context, definition) in CONTEXTS
            .iter()
            .flat_map(|context| BROKEN.iter().map(move |definition| (context, definition)))
        {
            let context = context.replace("TERMS", terms).replace("DEF", definition);
            let document = format!(r#"{{"@context":{context},"@id":"urn:s",{members}}}"#);
            let reading = Reading::of(&document, options()).await;
            let code = Some(JsonLdErrorCode::InvalidIriMapping);
            assert_eq!(reading.code(), code, "{document}");
        }
    }
    // An item without the member is still an item, and so is a node in one.
    for members in [
        r#""q":{"@list":[{"t":"v"}]}"#,
        r#""q":{"@list":[{"@type":"t"}]}"#,
        r#""q":{"@list":[{"r":{"@language":"en","t":"v"}}]}"#,
        r#""q":{"@list":[{"r":{"@set":[{"@value":null,"t":"v"}]}}]}"#,
    ] {
        let context = CONTEXTS[0].replace("TERMS", "");
        let document = format!(r#"{{"@context":{context},"@id":"urn:s",{members}}}"#);
        let reading = read_as_null(&document, BROKEN[0], options()).await;
        assert_eq!(reading.quads().len(), 3, "{document}");
    }
}

#[tokio::test]
async fn the_rest_of_the_context_counts() {
    for (context, node, predicates) in [
        // Later contexts can define the term.
        (r#"[{"t":DEF},{"t":"urn:t"}]"#, r#""t":1"#, &["urn:t"][..]),
        // In the context of a term.
        (
            r#"{"p":{"@id":"urn:p","@context":{"t":DEF}}}"#,
            r#""p":{"t":1}"#,
            &["urn:p"],
        ),
        // As a vocabulary.
        (r#"[{"t":DEF},{"@vocab":"t:"}]"#, r#""a":1"#, &["t:a"]),
        // The property of an index.
        (
            r#"[{"t":"urn:i"},{"p":{"@id":"urn:p","@container":"@index","@index":"t"}},{"t":DEF}]"#,
            r#""p":{"1":{"@id":"urn:o"}}"#,
            &["urn:p"],
        ),
        (r#"{"t":DEF}"#, r#""t:a":1"#, &["t:a"]),
        // The context of a type that is null does not apply.
        (
            r#"{"p":"urn:p","t":DEF}"#,
            r#""@type":"t","p":1"#,
            &["urn:p"],
        ),
    ] {
        for definition in INVALID {
            for processing_mode in [ProcessingMode::JsonLd1_1, ProcessingMode::JsonLd1_0] {
                let is_1_1 = processing_mode == ProcessingMode::JsonLd1_1;
                let options = ReadOptions {
                    processing_mode,
                    ..options()
                };
                let document = format!(r#"{{"@context":{context},"@id":"urn:s",{node}}}"#);
                if is_1_1 {
                    let reading = read_as_null(&document, definition, options).await;
                    assert_eq!(reading.predicates(), predicates, "{document}");
                } else if definition.starts_with('"') {
                    read_as_null(&document, definition, options).await;
                }
            }
        }
    }
}
