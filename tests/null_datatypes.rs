//! Datatypes that the context maps to null.

mod common;

use common::Dataset;
use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DecodeError, JsonLdErrorCode, JsonLdReader, ReadOptions};

async fn read(document: &str, options: ReadOptions) -> Result<Dataset, DecodeError> {
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut statements = Dataset::default();
    while let Some(quad) = reader.next_quad().await? {
        statements.insert_quad(&quad);
    }
    Ok(statements)
}

fn options(ignore_null_datatypes: bool) -> ReadOptions {
    ReadOptions {
        ignore_null_datatypes,
        ignore_invalid_terms: true,
        ..ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    }
}

fn is_error(result: &Result<Dataset, DecodeError>) -> bool {
    matches!(result, Err(DecodeError::Syntax(error))
        if error.code() == JsonLdErrorCode::InvalidTypedValue)
}

#[tokio::test]
async fn an_explicit_null_can_count_as_no_datatype() {
    for definition in ["null", r#"{"@id":null}"#] {
        for (value, expected) in [
            (r#"{"@value":"v","@type":"t"}"#, r#""v""#),
            (
                r#"{"@value":1,"@type":"t"}"#,
                r#""1"^^<http://www.w3.org/2001/XMLSchema#integer>"#,
            ),
            (r#"{"@set":[{"@value":"v","@type":"t"}]}"#, r#""v""#),
        ] {
            let document = format!(
                r#"{{"@context":{{"@vocab":"urn:v:","t":{definition}}},"@id":"urn:s","q":{value}}}"#
            );
            assert!(
                is_error(&read(&document, options(false)).await),
                "{document}"
            );
            let expected = format!("<urn:s> <urn:v:q> {expected} .\n");
            let found = read(&document, options(true)).await.unwrap();
            assert_eq!(
                found,
                Dataset::parse_nquads(expected.as_bytes()),
                "{document}"
            );
        }
    }
}

/// The option is for a null that the document has, not for another mistake.
#[tokio::test]
async fn other_datatypes_stay_errors() {
    for (definition, kind) in [
        (r#""http://e.org/a b""#, r#""t""#),
        (r#""http://e.org/{x}#""#, r#""t""#),
        ("null", r#"["t"]"#),
        ("null", r#""@foo""#),
    ] {
        let document = format!(
            r#"{{"@context":{{"t":{definition}}},"@id":"urn:s",
                "urn:q":{{"@value":"v","@type":{kind}}}}}"#
        );
        for option in [false, true] {
            assert!(
                is_error(&read(&document, options(option)).await),
                "{document}"
            );
        }
    }
}
