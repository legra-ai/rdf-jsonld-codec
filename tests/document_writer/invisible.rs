//! Characters that nobody sees are codes, and mean the same.

use iri_rfc3987::Iri;
use rdf_canonical_form::InvisibleCharacters;
use rdf_structural_model::{Literal, Subject, Term, Triple};

use super::round_trip::check;
use super::support::{Document, iri};

pub fn listed() -> impl Iterator<Item = char> {
    ('\0'..=char::MAX).filter(|character| InvisibleCharacters::contains(*character))
}

fn document(subject: &str, predicate: &str, object: Term) -> Document {
    Document {
        triples: vec![Triple::new(
            Subject::Iri(iri(subject)),
            iri(predicate),
            object,
        )],
        ..Document::default()
    }
}

fn assert_no_invisible_character(text: &str) {
    // The lines of the document itself end in a line feed.
    let hidden = text
        .chars()
        .find(|it| *it != '\n' && InvisibleCharacters::contains(*it));
    assert_eq!(hidden, None, "in {text:?}");
}

#[tokio::test]
async fn every_invisible_character_in_text_is_a_code() {
    for character in listed() {
        let value = format!("\"lo{character}an\\");
        let text = Term::Literal(Literal::string(value));
        let document = document("urn:a", "urn:p", text);
        let written = document.write().await;
        let code = match character {
            '\u{8}' => "\\b".to_owned(),
            '\t' => "\\t".to_owned(),
            '\n' => "\\n".to_owned(),
            '\u{C}' => "\\f".to_owned(),
            '\r' => "\\r".to_owned(),
            other => format!("\\u{:04X}", u32::from(other)),
        };
        assert!(
            written.contains(&format!("\"\\\"lo{code}an\\\\\"")),
            "{written}"
        );
        assert_no_invisible_character(&written);
        assert_eq!(Document::read(&written).await.triples, document.triples);
        check(&code, &document).await;
    }
}

/// An IRI cannot have a control, nor U+FFF9 to U+FFFB.
#[tokio::test]
async fn every_invisible_character_in_an_iri_or_key_is_a_code() {
    let mut in_iris = 0;
    for character in listed() {
        let name = format!("http://example.org/lo{character}an");
        if Iri::parse_owned(name.clone()).is_err() {
            continue;
        }
        in_iris += 1;
        let code = format!("lo\\u{:04X}an", u32::from(character));
        for prefix in [None, Some("http://example.org/")] {
            let mut document = document(&name, &name, Term::Iri(iri(&name)));
            if let Some(namespace) = prefix {
                document.declare("ex", namespace);
            }
            let written = document.write().await;
            // The subject, the key and the object.
            assert_eq!(written.matches(&code).count(), 3, "{written}");
            assert_no_invisible_character(&written);
            assert_eq!(Document::read(&written).await.triples, document.triples);
            check(&code, &document).await;
        }
    }
    // U+200B, U+2028 to U+202E, U+2060, U+2066 to U+2069 and U+FEFF.
    assert_eq!(in_iris, 1 + 7 + 1 + 4 + 1);
}

#[tokio::test]
async fn a_namespace_in_the_context_has_codes_too() {
    let mut document = document(
        "http://example.org/lo\u{200B}an/a",
        "http://example.org/lo\u{200B}an/p",
        Term::Literal(Literal::string("x")),
    );
    document.declare("ex", "http://example.org/lo\u{200B}an/");
    let written = document.write().await;
    assert!(
        written.contains(r#""ex": "http://example.org/lo\u200Ban/""#),
        "{written}"
    );
    assert_no_invisible_character(&written);
    check("a namespace", &document).await;
}

#[tokio::test]
async fn joined_emoji_and_other_text_stay_as_they_are() {
    // A family, a Persian word, a soft hyphen and direction marks.
    let text = "👩\u{200D}👩\u{200D}👧 می\u{200C}خواهم Schiff\u{AD}fahrt \u{200F}א\u{200E}\u{61C}";
    let document = document("urn:a", "urn:p", Term::Literal(Literal::string(text)));
    let written = document.write().await;
    assert!(written.contains(&format!("\"{text}\"")), "{written}");
    check("joined emoji", &document).await;
}

/// The JSON in an `rdf:JSON` literal is data: what is a character in it stays
/// one, and what is an escape stays an escape.
#[tokio::test]
async fn an_rdf_json_literal_keeps_its_text() {
    let datatype = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON");
    let json = "[\"lo\u{200B}an\",\"lo\\u200ban\"]";
    let literal = Literal::typed(json.to_owned(), datatype).unwrap();
    let document = document("urn:a", "urn:p", Term::Literal(literal));
    let written = document.write().await;
    assert!(
        written.contains(r#""[\"lo\u200Ban\",\"lo\\u200ban\"]""#),
        "{written}"
    );
    assert_eq!(Document::read(&written).await.triples, document.triples);
}

/// By value `z` comes before U+200B; its code would come before `z`.
#[tokio::test]
async fn a_code_does_not_change_the_order_of_names() {
    let mut document = Document::default();
    for name in ["urn:a\u{200B}", "urn:az", "urn:aB"] {
        let object = Term::Literal(Literal::string("x"));
        let subject = Subject::Iri(iri("urn:s"));
        document
            .triples
            .push(Triple::new(subject, iri(name), object));
    }
    let written = document.write().await;
    let places = ["urn:aB", "urn:az", "urn:a\\u200B"].map(|name| written.find(name).unwrap());
    assert!(places.is_sorted(), "{written}");
    check("three names", &document).await;
}
