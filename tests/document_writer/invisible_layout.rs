//! `JsonLayout` with codes for the characters that nobody sees.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{JsonLayout, JsonTokenReader, ReadLimits};

use super::invisible::listed;
use super::support::Document;

async fn laid_out(json: &str, mut layout: JsonLayout) -> String {
    let mut reader = JsonTokenReader::new(json.as_bytes(), ReadLimits::default());
    while let Some(placed) = reader.next_token().await.unwrap() {
        layout.put(placed.token);
    }
    layout.take()
}

async fn plain(json: &str) -> String {
    laid_out(json, JsonLayout::new()).await
}

async fn with_codes(json: &str) -> String {
    laid_out(json, JsonLayout::new().with_invisible_as_codes()).await
}

/// JSON has the controls below U+0020 as escapes alone.
fn raw() -> impl Iterator<Item = char> {
    listed().filter(|character| *character >= ' ')
}

#[tokio::test]
async fn each_character_becomes_its_code_in_strings_and_names() {
    let mut characters = 0;
    for character in raw() {
        let json = format!("{{\"a{character}\": [\"{character}{character}b\", 1.50]}}");
        let code = format!("\\u{:04X}", u32::from(character));
        let written = with_codes(&json).await;
        let expected = format!("{{\n  \"a{code}\": [\"{code}{code}b\", 1.50]\n}}");
        assert_eq!(written, expected);
        let value = |json: &str| serde_json::from_str::<serde_json::Value>(json).unwrap();
        assert_eq!(value(&written), value(&json));
        assert_eq!(with_codes(&written).await, written);
        // Off by default.
        assert!(plain(&json).await.contains(&format!("\"a{character}\"")));
        characters += 1;
    }
    assert_eq!(characters, 82 - 32);
}

#[tokio::test]
async fn all_else_stays_as_it_is_written() {
    // Escapes in any spelling, a joined emoji, and a number.
    let json = r#"["\u200b\u200B\u001f\t\/\u00e9é👩‍👧\ud83d\ude00", 1.50, -0, 1E+400]"#;
    assert_eq!(with_codes(json).await, plain(json).await);
    assert_eq!(with_codes(json).await, json);
}

#[tokio::test]
async fn an_escape_before_the_character_keeps_its_meaning() {
    for (json, expected) in [
        ("\"\\\\\u{200B}\"", r#""\\\u200B""#),
        ("\"\\\\\\\\\u{200B}\"", r#""\\\\\u200B""#),
        ("\"\\\"\u{200B}\\\"\"", r#""\"\u200B\"""#),
        ("\"\\u0041\u{200B}u200B\"", r#""\u0041\u200Bu200B""#),
    ] {
        let written = with_codes(json).await;
        assert_eq!(written, expected);
        let value = |json: &str| serde_json::from_str::<String>(json).unwrap();
        assert_eq!(value(&written), value(json));
    }
}

/// The document says the same: text, IRIs, terms of the context, and the JSON
/// of `rdf:JSON` literals, whose text is made from the values.
#[tokio::test]
async fn the_graph_is_the_same() {
    for character in raw() {
        // The reader refuses a term whose IRI has a control in it.
        let iri = format!("http://example.org/t{character}");
        let in_iri = Iri::parse_owned(iri).map_or_else(|_| String::new(), |_| character.into());
        let json = format!(
            r#"{{"@context": {{"t{in_iri}": "http://example.org/t{in_iri}",
                "j": {{"@id": "http://example.org/j", "@type": "@json"}}}},
              "@id": "http://example.org/a", "t{in_iri}": "\\{character}b",
              "http://example.org/p{in_iri}": {{"@id": "http://example.org/o{in_iri}"}},
              "j": {{"z{character}": "\\{character}", "a": ["{character}"]}}}}"#
        );
        let document = Document::read(&json).await;
        assert_eq!(document.triples.len(), 3);
        let written = with_codes(&json).await;
        assert!(!written.contains(character), "{written}");
        assert_eq!(Document::read(&written).await.triples, document.triples);
    }
}

/// The members stay in the order that they come in, and `id` is a keyword
/// whatever stands beside it.
#[tokio::test]
async fn the_order_and_the_lines_stay() {
    let json = "{\"z\": 1, \"a\u{200B}\": 2, \"az\": 3, \"x\": {\"id\": \"b\u{200B}\"}}";
    let expected =
        "{\n  \"z\": 1,\n  \"a\\u200B\": 2,\n  \"az\": 3,\n  \"x\": { \"id\": \"b\\u200B\" }\n}";
    assert_eq!(with_codes(json).await, expected);
    // A line has room for 120 characters as they are written.
    let long = format!(
        "{{\"id\": \"{}{}\"}}",
        "a".repeat(100),
        "\u{200B}".repeat(4)
    );
    let written = with_codes(&long).await;
    assert_eq!(written.lines().count(), 3, "{written}");
    assert_eq!(plain(&long).await.lines().count(), 1);
    assert_eq!(with_codes(&written).await, written);
}
