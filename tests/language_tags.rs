//! A language tag keeps its spelling, wherever the document has it.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{JsonLdReader, RdfDirection, ReadOptions};
use rdf_structural_model::{LiteralFacets, Term};

/// The language tags and the datatypes of the objects of `document`.
async fn read(document: &str, direction: Option<RdfDirection>) -> Vec<String> {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.rdf_direction = direction;
    let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
    let mut seen = Vec::new();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        let Term::Literal(literal) = quad.triple().object() else {
            continue;
        };
        let metadata = literal.metadata();
        seen.push(match metadata.facets() {
            LiteralFacets::Language(language) => language.as_str().to_owned(),
            _ => metadata.datatype().as_str().to_owned(),
        });
    }
    seen
}

/// Documents that give one value the language `en-US`, each in another way.
const DOCUMENTS: [&str; 5] = [
    r#"{"urn:p": {"@value": "a", "@language": "en-US"}}"#,
    r#"{"@context": {"@language": "en-US"}, "urn:p": "a"}"#,
    r#"{"@context": {"p": {"@id": "urn:p", "@language": "en-US"}}, "p": "a"}"#,
    r#"{"@context": {"p": {"@id": "urn:p", "@container": "@language"}}, "p": {"en-US": "a"}}"#,
    r#"{"@context": [{"@language": "en-us"}, {"@language": "en-US"}], "urn:p": "a"}"#,
];

#[tokio::test]
async fn a_language_tag_is_spelled_as_in_the_document() {
    for document in DOCUMENTS {
        assert_eq!(read(document, None).await, ["en-US"], "{document}");
    }
}

/// <https://www.w3.org/TR/json-ld11/#the-i18n-namespace>
#[tokio::test]
async fn an_i18n_datatype_has_the_tag_in_lower_case() {
    let i18n = Some(RdfDirection::I18nDatatype);
    for document in [
        r#"{"@context": {"@language": "en-US", "@direction": "rtl"}, "urn:p": "a"}"#,
        r#"{"urn:p": {"@value": "a", "@language": "en-US", "@direction": "rtl"}}"#,
    ] {
        let expected = ["https://www.w3.org/ns/i18n#en-us_rtl"];
        assert_eq!(read(document, i18n).await, expected, "{document}");
    }
}
