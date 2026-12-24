//! Lent quads are the quads that `next_quad` gives.

use std::path::{Path, PathBuf};

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    BlankNodeOrigin, DataLoss, DecodeError, JsonLdReader, RdfDirection, ReadOptions,
};
use rdf_structural_model::{GraphName, Quad, Subject, Term, Triple};

fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

fn options() -> ReadOptions {
    let mut options = ReadOptions::new(iri("urn:scope"));
    options.base = Some(iri("https://example.org/a/"));
    options.triple_terms = true;
    options
}

fn borrowed(triple: &Triple) -> Triple<&str> {
    let subject = match triple.subject() {
        Subject::Iri(iri) => Subject::Iri(iri.borrow()),
        Subject::BlankNode(blank) => Subject::BlankNode(blank.as_ref()),
        Subject::Extension(never) => match *never {},
    };
    let object = match triple.object() {
        Term::Iri(iri) => Term::Iri(iri.borrow()),
        Term::BlankNode(blank) => Term::BlankNode(blank.as_ref()),
        Term::Literal(literal) => Term::Literal(literal.as_ref()),
        Term::Triple(triple) => Term::Triple(Box::new(borrowed(triple))),
        Term::Extension(never) => match *never {},
    };
    Triple::new(subject, triple.predicate().borrow(), object)
}

fn borrowed_quad(quad: &Quad) -> Quad<&str> {
    let graph = match quad.graph() {
        GraphName::Default => GraphName::Default,
        GraphName::Iri(iri) => GraphName::Iri(iri.borrow()),
        GraphName::BlankNode(blank) => GraphName::BlankNode(blank.as_ref()),
        GraphName::Extension(never) => match *never {},
    };
    Quad::new(borrowed(quad.triple()), graph)
}

/// How a read ended: its error and where that was.
type End = Option<(String, String)>;

fn end(error: &DecodeError, reader: &JsonLdReader<&[u8]>) -> End {
    Some((error.to_string(), format!("{:?}", reader.error_position())))
}

async fn owned(document: &[u8], options: &ReadOptions) -> (Vec<Quad>, End) {
    let mut reader = JsonLdReader::new(document, options.clone()).unwrap();
    let mut quads = Vec::new();
    loop {
        match reader.next_quad().await {
            Ok(Some(quad)) => quads.push(quad),
            Ok(None) => return (quads, None),
            Err(error) => return (quads, end(&error, &reader)),
        }
    }
}

/// Read again, lending the quads at which `lends` says so. Gives how many
/// quads there are.
async fn check(
    name: &str,
    document: &[u8],
    options: &ReadOptions,
    lends: fn(usize) -> bool,
) -> usize {
    let (expected, expected_end) = owned(document, options).await;
    let mut reader = JsonLdReader::new(document, options.clone()).unwrap();
    for (index, quad) in expected.iter().enumerate() {
        if lends(index) {
            let lent = reader.lend_quad().await.unwrap().expect(name);
            assert_eq!(lent.quad(), borrowed_quad(quad), "{name}: {index}");
            // Reading the handle takes nothing.
            assert_eq!(lent.quad(), borrowed_quad(quad), "{name}: {index}");
        } else {
            let taken = reader.next_quad().await.unwrap();
            assert_eq!(taken.as_ref(), Some(quad), "{name}: {index}");
        }
    }
    let last = match reader.lend_quad().await {
        Ok(lent) => {
            assert!(lent.is_none(), "{name}");
            None
        }
        Err(error) => Some(error),
    };
    let last = last.and_then(|error| end(&error, &reader));
    assert_eq!(last, expected_end, "{name}");
    expected.len()
}

async fn check_all(name: &str, document: &[u8]) -> usize {
    let mut quads = 0;
    for direction in [
        None,
        Some(RdfDirection::I18nDatatype),
        Some(RdfDirection::CompoundLiteral),
        Some(RdfDirection::DirLangString),
    ] {
        for (generalized, data_loss) in [
            (false, DataLoss::Allow),
            (false, DataLoss::Refuse),
            (true, DataLoss::Allow),
        ] {
            let mut options = options();
            options.rdf_direction = direction;
            options.produce_generalized_rdf = generalized;
            options.data_loss = data_loss;
            for lends in [|_| true, |index| index % 2 == 0, |index| index % 3 == 1] {
                quads += check(name, document, &options, lends).await;
            }
        }
    }
    quads
}

fn documents(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            documents(&path, found);
        } else if path
            .extension()
            .is_some_and(|extension| extension == "jsonld")
        {
            found.push(path);
        }
    }
}

#[tokio::test]
async fn the_w3c_documents_lend_what_they_give() {
    let mut paths = Vec::new();
    documents(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/w3c"),
        &mut paths,
    );
    assert!(paths.len() > 400, "{}", paths.len());
    let mut quads = 0;
    for path in paths {
        let document = std::fs::read(&path).unwrap();
        quads += check_all(&path.display().to_string(), &document).await;
    }
    assert!(quads > 10_000, "{quads}");
}

#[tokio::test]
async fn every_shape_of_a_value_is_lent() {
    let document = r#"{
      "@context": {"@vocab": "urn:e:", "r": {"@reverse": "urn:e:rev"}},
      "@id": "_:s", "@type": ["T", "_:t"],
      "p": ["text", 1, 2.5, 1e300, true, {"@value": "x", "@type": "urn:d"},
            {"@value": "x", "@language": "en"}, {"@value": "y", "@language": "en"},
            {"@value": "x", "@language": "ar", "@direction": "rtl"},
            {"@value": "x", "@direction": "ltr"},
            {"@value": {"b": 1, "a": [2]}, "@type": "@json"},
            {"@value": "x", "@type": "http://www.w3.org/1999/02/22-rdf-syntax-ns#langString"},
            {"@id": "o"}, {"@id": "_:é"}, {"q": {"q": "deep"}},
            {"@list": []}, {"@list": [1, {"p": "in list"}, {"@list": ["nested", "x"]}]}],
      "_:p": "generalized",
      "r": [{"@id": "back", "p": 1}, {"p": 2}],
      "@included": [{"@id": "i", "p": 3}],
      "@graph": [{"@id": "g", "p": {"@id": "h", "p": {"p": 4}}}]
    }"#;
    assert!(check_all("shapes", document.as_bytes()).await > 100);
}

#[tokio::test]
async fn a_lent_quad_knows_the_labels_and_origin_of_its_nodes() {
    let document = r#"{"p:p": {"@id": "_:x"}}"#;
    let mut reader = JsonLdReader::new(document.as_bytes(), options()).unwrap();
    let lent = reader.lend_quad().await.unwrap().unwrap();
    let quad = lent.quad();
    let (Subject::BlankNode(subject), Term::BlankNode(object)) =
        (quad.triple().subject(), quad.triple().object())
    else {
        panic!("blank nodes");
    };
    assert_eq!(lent.blank_node_origin(subject), BlankNodeOrigin::Anonymous);
    assert_eq!(lent.document_label(subject), None);
    assert_eq!(lent.blank_node_origin(object), BlankNodeOrigin::Labelled);
    assert_eq!(lent.document_label(object).as_deref(), Some("x"));
    let ordinal = lent.node_ordinal();
    assert_eq!(ordinal, reader.node_ordinal());
}
