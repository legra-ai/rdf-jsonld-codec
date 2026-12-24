//! Whether a document gave a literal's datatype.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{DatatypeOrigin, JsonLdReader, RdfDirection, ReadOptions};
use rdf_structural_model::Term;

const WRITTEN: Option<DatatypeOrigin> = Some(DatatypeOrigin::Written);
const IMPLIED: Option<DatatypeOrigin> = Some(DatatypeOrigin::Implied);

fn options() -> ReadOptions {
    let mut options = ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap());
    options.triple_terms = true;
    options
}

/// The answer for the innermost object of each quad, by its text, on which
/// every pull agrees.
async fn origins(document: &str, options: &ReadOptions) -> Vec<(String, Option<DatatypeOrigin>)> {
    let reader = || JsonLdReader::new(document.as_bytes(), options.clone()).unwrap();
    let mut owning = reader();
    let mut owned = Vec::new();
    assert_eq!(owning.datatype_origin(), None);
    while let Some(quad) = owning.next_quad().await.unwrap() {
        let mut object = quad.triple().object();
        while let Term::Triple(triple) = object {
            object = triple.object();
        }
        let text = match object {
            Term::Literal(literal) => literal.lexical().to_owned(),
            _ => String::new(),
        };
        let origin = owning.datatype_origin();
        assert_eq!(origin.is_some(), matches!(object, Term::Literal(_)));
        owned.push((text, origin));
    }
    assert_eq!(owning.datatype_origin(), None);

    let mut lending = reader();
    let mut lent = Vec::new();
    while let Some(quad) = lending.lend_quad().await.unwrap() {
        let origin = quad.datatype_origin();
        assert_eq!(lending.datatype_origin(), origin);
        lent.push(origin);
    }
    assert_eq!(lending.datatype_origin(), None);
    assert!(owned.iter().map(|(_, origin)| *origin).eq(lent));

    let mut generalized = reader();
    let mut origins = Vec::new();
    while generalized.next_generalized_quad().await.unwrap().is_some() {
        origins.push(generalized.datatype_origin());
    }
    assert!(owned.iter().map(|(_, origin)| *origin).eq(origins));
    owned
}

fn expected(quads: &[(&str, Option<DatatypeOrigin>)]) -> Vec<(String, Option<DatatypeOrigin>)> {
    quads
        .iter()
        .map(|(text, origin)| ((*text).to_owned(), *origin))
        .collect()
}

#[tokio::test]
async fn a_type_in_the_value_or_the_context_is_written() {
    let document = r#"{
        "@context": {
            "xsd": "http://www.w3.org/2001/XMLSchema#",
            "p": "urn:p",
            "text": {"@id": "urn:text", "@type": "xsd:string"},
            "data": {"@id": "urn:data", "@type": "@json"},
            "none": {"@id": "urn:none", "@type": "@none"}
        },
        "@id": "urn:s",
        "p": ["a", {"@value": "a", "@type": "xsd:string"}, 1, true, 1.5,
              {"@value": 2, "@type": "xsd:integer"},
              {"@value": "b", "@language": "en"},
              {"@id": "urn:o"}]
    }"#;
    assert_eq!(
        origins(document, &options()).await,
        expected(&[
            ("a", IMPLIED),
            ("a", WRITTEN),
            ("1", IMPLIED),
            ("true", IMPLIED),
            ("1.5E0", IMPLIED),
            ("2", WRITTEN),
            ("b", IMPLIED),
            ("", None),
        ])
    );
    let by_context = |entry: &str| {
        let end = document.find("\"p\": [").unwrap();
        format!("{}{entry}}}", &document[..end])
    };
    for (entry, text, origin) in [
        (r#""text": "c""#, "c", WRITTEN),
        (r#""data": {"k": 1}"#, r#"{"k":1}"#, WRITTEN),
        (r#""none": "d""#, "d", IMPLIED),
    ] {
        assert_eq!(
            origins(&by_context(entry), &options()).await,
            expected(&[(text, origin)])
        );
    }
}

#[tokio::test]
async fn lists_and_triple_terms_keep_the_answer() {
    let list = r#"{"@id": "urn:s", "urn:p": {"@list": ["a", {"@value": "b", "@type": "urn:d"}]}}"#;
    let mut literals = origins(list, &options()).await;
    literals.retain(|(_, origin)| origin.is_some());
    assert_eq!(literals, expected(&[("a", IMPLIED), ("b", WRITTEN)]));

    let nested = r#"{"@id": "urn:s", "urn:p": {"@triple": {"@id": "urn:a", "urn:q":
        {"@triple": {"@id": "urn:b", "urn:q": VALUE}}}}}"#;
    for (value, text, origin) in [
        (r#""a""#, "a", IMPLIED),
        (r#"{"@value": "b", "@type": "urn:d"}"#, "b", WRITTEN),
        (r#"{"@id": "urn:o"}"#, "", None),
    ] {
        assert_eq!(
            origins(&nested.replace("VALUE", value), &options()).await,
            expected(&[(text, origin)])
        );
    }
}

#[tokio::test]
async fn a_base_direction_implies_the_datatype() {
    let document = r#"{"@id": "urn:s", "urn:p":
        {"@value": "a", "@language": "en", "@direction": "rtl"}}"#;
    for (direction, literals) in [
        (RdfDirection::I18nDatatype, 1),
        (RdfDirection::DirLangString, 1),
        (RdfDirection::CompoundLiteral, 3),
    ] {
        let mut options = options();
        options.rdf_direction = Some(direction);
        let found = origins(document, &options).await;
        let implied = found
            .iter()
            .filter(|(_, origin)| *origin == IMPLIED)
            .count();
        assert_eq!(implied, literals, "{found:?}");
        assert!(found.iter().all(|(_, origin)| *origin != WRITTEN));
    }
}
