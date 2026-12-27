//! A literal is a JSON value of its own only if it reads back the same.

use rdf_jsonld_codec::{IntegerForm, JsonLdReader, ReadOptions};
use rdf_structural_model::{Literal, Term, Triple};

use super::support::{Document, iri};

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";

/// Small numbers from a seed, so that a failure can be repeated.
struct Random(u64);

impl Random {
    /// A number below `limit`, by xorshift.
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % limit as u64).unwrap()
    }

    fn pick<'t>(&mut self, from: &[&'t str]) -> &'t str {
        from[self.below(from.len())]
    }

    /// The text of a number or Boolean, often not the canonical one.
    fn text(&mut self) -> String {
        if self.below(8) == 0 {
            let words = ["true", "false", "TRUE", "INF", "NaN", "", "null", " 1", "x"];
            return self.pick(&words).to_owned();
        }
        let mut text = self.pick(&["", "", "", "-", "+"]).to_owned();
        for _ in 0..=self.below(19) {
            text += self.pick(&["0", "0", "1", "2", "5", "9"]);
        }
        if self.below(3) == 0 {
            text += self.pick(&[".", ".0", ".50", ".125"]);
        }
        if self.below(4) == 0 {
            text += self.pick(&["e0", "E0", "E1", "e+3", "E-7", "E400"]);
        }
        text
    }
}

#[tokio::test]
async fn every_literal_reads_back_with_its_text_and_type() {
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut document = Document::read(r#"{"@id":"urn:a","urn:p":1}"#).await;
    let (subject, predicate, _) = document.triples.remove(0).into_parts();
    let mut texts: Vec<String> = (0..4000).map(|_| random.text()).collect();
    texts.extend(
        [
            "40.50",
            "01",
            "1",
            "0",
            "-0",
            "+1",
            "1.0",
            "1.0E0",
            "4.05E1",
            "9007199254740991",
            "9007199254740992",
            "-9007199254740991",
            "-9007199254740992",
            "9007199254740993",
            "12345678901234567890",
        ]
        .map(str::to_owned),
    );
    for text in texts {
        for datatype in [
            "integer", "decimal", "double", "float", "boolean", "string", "int", "long",
        ] {
            let datatype = iri(&format!("{XSD}{datatype}"));
            let literal = Literal::typed(text.clone(), datatype).unwrap();
            let object = Term::Literal(literal);
            let triple = Triple::new(subject.clone(), predicate.clone(), object);
            document.triples.push(triple);
        }
    }
    let written = document.write().await;
    let expected: std::collections::HashSet<_> = document.triples.iter().cloned().collect();
    assert!(expected.len() > 20_000, "{}", expected.len());
    // Whatever a reader does with large integers.
    for integers in [IntegerForm::Digits, IntegerForm::Double] {
        let options = ReadOptions {
            integers,
            ..ReadOptions::new(iri("urn:document"))
        };
        let mut reader = JsonLdReader::new(written.as_bytes(), options).unwrap();
        let mut read = std::collections::HashSet::new();
        while let Some(quad) = reader.next_quad().await.unwrap() {
            read.insert(quad.triple().clone());
        }
        assert!(
            read == expected,
            "{:?}",
            read.symmetric_difference(&expected).next()
        );
    }
}
