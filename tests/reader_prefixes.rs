//! The prefixes of a document's top-level context, as the reader reports them.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{InputForm, JsonLdReader, ReadOptions};

fn reader(text: &str, form: InputForm) -> JsonLdReader<&[u8]> {
    let scope = Iri::parse_owned("urn:scope".to_owned()).unwrap();
    JsonLdReader::new(
        text.as_bytes(),
        ReadOptions {
            form,
            ..ReadOptions::new(scope)
        },
    )
    .unwrap()
}

fn declared(reader: &JsonLdReader<&[u8]>) -> Vec<(String, String)> {
    reader
        .prefixes()
        .map(|(label, namespace)| (label.to_owned(), namespace.to_owned()))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(label, namespace)| ((*label).to_owned(), (*namespace).to_owned()))
        .collect()
}

#[tokio::test]
async fn prefixes_are_the_terms_that_may_form_compact_iris() {
    let context = r#"{
        "ex": "http://example.org/",
        "name": "ex:name",
        "flag": {"@id": "http://example.org/flag", "@prefix": true},
        "off": {"@id": "http://example.org/off#", "@prefix": false},
        "knows": {"@type": "@id", "@id": "http://example.org/knows#"},
        "blank": "_:b",
        "none": null
    }"#;
    let expected = pairs(&[
        ("ex", "http://example.org/"),
        ("flag", "http://example.org/flag"),
    ]);
    let node = format!(r#"{{"@context": {context}, "@id": "ex:s", "name": "n"}}"#);
    let graph = format!(r#"{{"@context": {context}, "@graph": [{{"@id": "ex:s", "name": "n"}}]}}"#);
    for (text, form) in [
        (&node, InputForm::General),
        (&graph, InputForm::General),
        (&node, InputForm::Streaming),
        (&graph, InputForm::Streaming),
    ] {
        let mut reader = reader(text, form);
        assert!(declared(&reader).is_empty());
        let mut quads = 0;
        while reader.next_quad().await.unwrap().is_some() {
            quads += 1;
        }
        assert_eq!(quads, 1, "{form:?}: {text}");
        assert_eq!(declared(&reader), expected, "{form:?}: {text}");
    }
}

#[tokio::test]
async fn an_embedded_context_does_not_count() {
    let text = r#"{
        "@context": {"a": "urn:a:"},
        "@id": "a:s",
        "a:p": {"@context": {"b": "urn:b:"}, "@id": "b:o"}
    }"#;
    let mut reader = reader(text, InputForm::General);
    while reader.next_quad().await.unwrap().is_some() {}
    assert_eq!(declared(&reader), pairs(&[("a", "urn:a:")]));
}

#[tokio::test]
async fn prefixes_before_an_expansion_error_stay_available() {
    let text = r#"{"@context": {"a": "urn:a:"}, "@id": 5}"#;
    let mut reader = reader(text, InputForm::General);
    assert!(reader.next_quad().await.is_err());
    assert_eq!(declared(&reader), pairs(&[("a", "urn:a:")]));
}
