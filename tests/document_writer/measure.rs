//! How long the writer takes. Run with `cargo test --release --all-features
//! --test document_writer -- --ignored --nocapture measure`.

use std::hint::black_box;
use std::time::{Duration, Instant};

use rdf_jsonld_codec::DocumentPrefixes;
use rdf_structural_model::{Literal, Subject, Term, Triple};

use super::support::{Document, iri};

const SUBJECTS: usize = 5_000;

/// An ontology of `SUBJECTS` classes with this `comment`.
fn ontology(comment: &str) -> Document {
    let mut document = Document::default();
    document.declare("ex", "http://example.org/ontology/");
    for number in 0..SUBJECTS {
        let class = iri(&format!("http://example.org/ontology/Class{number}"));
        let mut state = |predicate: &str, object| {
            let subject = Subject::Iri(class.clone());
            document
                .triples
                .push(Triple::new(subject, iri(predicate), object));
        };
        let kind = iri("http://www.w3.org/2002/07/owl#Class");
        state(
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            Term::Iri(kind),
        );
        let parent = iri(&format!("http://example.org/ontology/Class{}", number / 2));
        state(
            "http://www.w3.org/2000/01/rdf-schema#subClassOf",
            Term::Iri(parent),
        );
        let label = Literal::string(format!("class {number}"));
        state(
            "http://www.w3.org/2000/01/rdf-schema#label",
            Term::Literal(label),
        );
        let comment = Literal::string(format!("{number}: {comment}"));
        state(
            "http://www.w3.org/2000/01/rdf-schema#comment",
            Term::Literal(comment),
        );
    }
    document
}

#[tokio::test]
#[ignore = "a measurement"]
async fn measure_ordinary_documents() {
    let english = "A contract is an agreement between two parties. ";
    for (name, comment) in [
        ("short English comments", english.to_owned()),
        ("long English comments", english.repeat(20)),
        ("comments of many lines", format!("{english}\n").repeat(20)),
        (
            "long French comments",
            "Le créancier exige le paiement de sa créance. ".repeat(20),
        ),
        (
            "long Chinese comments",
            "合同是双方当事人之间设立、变更、终止民事关系的协议。".repeat(20),
        ),
    ] {
        let document = ontology(&comment);
        let trees = document.trees().await;
        let prefixes = DocumentPrefixes::new(&document.used_prefixes());
        let mut best = Duration::MAX;
        let mut bytes = 0;
        for _ in 0..40 {
            let started = Instant::now();
            let text = Document::write_with(black_box(&trees), &prefixes).unwrap();
            best = best.min(started.elapsed());
            bytes = black_box(text).len();
        }
        println!(
            "MEASURED {name}: {bytes} bytes in {:.2} ms",
            best.as_secs_f64() * 1e3
        );
    }
}
