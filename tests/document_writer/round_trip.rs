//! What is written says the same as what was read, and formats to itself.

use std::path::Path;

use rdf_structural_model::{Literal, Term, Triple};

use super::formatter;
use super::support::Document;

pub async fn check(name: &str, document: &Document) {
    let text = document.write().await;
    let again = Document::read(&text).await;
    assert_eq!(
        again.fingerprint(),
        document.fingerprint(),
        "{name} says something else:\n{text}"
    );
    assert_eq!(again.write().await, text, "{name} is not stable");
    let mut reversed = document.clone();
    reversed.triples.reverse();
    assert_eq!(reversed.write().await, text, "{name} depends on order");
    assert_eq!(formatter::format(&text), text, "{name} has another layout");
}

/// The documents of the W3C suite that need no other document. Those that the
/// reader refuses, as they mean to test, are left out.
#[tokio::test]
async fn w3c_documents() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c/toRdf");
    let mut names: Vec<_> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.to_string_lossy().ends_with("-in.jsonld"))
        .collect();
    names.sort();
    let mut documents = 0;
    for path in names {
        let source = std::fs::read_to_string(&path).unwrap();
        let Ok(document) = Document::try_read(&source, false).await else {
            continue;
        };
        check(&path.to_string_lossy(), &document).await;
        documents += usize::from(!document.triples.is_empty());
    }
    assert_eq!(documents, 343);
}

#[tokio::test]
async fn every_character_of_a_string_survives() {
    let all: String = (0..0x3000_u32)
        .chain(0xFE00..0x1_0100)
        .filter_map(char::from_u32)
        .collect();
    let mut document = Document::read(r#"{"@id":"urn:a","urn:p":""}"#).await;
    let (subject, predicate, _) = document.triples.remove(0).into_parts();
    let literal = Term::Literal(Literal::string(all));
    document
        .triples
        .push(Triple::new(subject, predicate, literal));
    let written = document.write().await;
    assert_eq!(Document::read(&written).await.triples, document.triples);
}

/// Labels and cycles, and lists that `@list` cannot say.
#[tokio::test]
async fn unusual_graphs() {
    const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
    for source in [
        r#"{"@id":"_:a","urn:p":{"@id":"_:b","urn:p":{"@id":"_:a"}}}"#.to_owned(),
        r#"{"@id":"_:a","urn:p":{"@id":"_:a"}}"#.to_owned(),
        r#"{"@id":"_:a","@type":"_:t"}"#.to_owned(),
        format!(
            r#"{{"@id":"urn:a","urn:p":{{"{RDF}first":[1,2],"{RDF}rest":{{"@id":"{RDF}nil"}}}}}}"#
        ),
        format!(r#"{{"{RDF}first":1,"{RDF}rest":{{"@list":[2]}}}}"#),
        format!(r#"{{"@id":"{RDF}nil","@type":"{RDF}nil","{RDF}nil":{{"@id":"{RDF}nil"}}}}"#),
        r#"{"@id":"urn:a","urn:p":[{"@list":[{"@list":[]},{},{"@id":"_:x"}]},{"@id":"_:x"}]}"#
            .to_owned(),
        r#"{"@id":"http://e.example/a%20b","http://e.example/#":[{"@id":"mailto:a@b.example"}]}"#
            .to_owned(),
    ] {
        check(&source, &Document::read(&source).await).await;
    }
}
