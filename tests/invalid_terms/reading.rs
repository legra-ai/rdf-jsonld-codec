//! Documents and what a reader finds in them.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::{
    DecodeError, JsonLdErrorCode, JsonLdReader, LossKind, LostData, ReadOptions,
};
use rdf_structural_model::Quad;

use crate::common::Dataset;

pub(crate) fn options() -> ReadOptions {
    ReadOptions {
        ignore_invalid_terms: true,
        ..ReadOptions::new(Iri::parse_owned("urn:scope".to_owned()).unwrap())
    }
}

pub(crate) struct Reading {
    pub(crate) result: Result<Vec<Quad>, DecodeError>,
    pub(crate) losses: Vec<LostData>,
}

impl Reading {
    pub(crate) async fn of(document: &str, options: ReadOptions) -> Self {
        let mut reader = JsonLdReader::new(document.as_bytes(), options).unwrap();
        let mut quads = Vec::new();
        let result = loop {
            match reader.next_quad().await {
                Ok(Some(quad)) => quads.push(quad),
                Ok(None) => break Ok(quads),
                Err(error) => break Err(error),
            }
        };
        let losses = std::iter::from_fn(|| reader.next_loss()).collect();
        Self { result, losses }
    }

    pub(crate) fn quads(&self) -> &[Quad] {
        self.result.as_ref().unwrap()
    }

    pub(crate) fn code(&self) -> Option<JsonLdErrorCode> {
        match &self.result {
            Err(DecodeError::Syntax(error)) => Some(error.code()),
            _ => None,
        }
    }

    pub(crate) fn predicates(&self) -> Vec<&str> {
        let quads = self.quads().iter();
        quads
            .map(|quad| quad.triple().predicate().as_str())
            .collect()
    }

    pub(crate) fn dataset(&self) -> Dataset {
        let mut dataset = Dataset::default();
        for quad in self.quads() {
            dataset.insert_quad(quad);
        }
        dataset
    }

    /// The terms told as ignored, each at its name in `document`.
    pub(crate) fn ignored(&self, document: &str) -> Vec<&str> {
        let of_terms = |lost: &&LostData| lost.kind() == LossKind::InvalidTerm;
        let terms = self.losses.iter().filter(of_terms);
        terms
            .map(|lost| {
                let place = lost.position().unwrap().byte_offset();
                let rest = &document[usize::try_from(place).unwrap()..];
                assert!(
                    rest.starts_with(&format!(r#""{}":"#, lost.text())),
                    "{rest}"
                );
                lost.text()
            })
            .collect()
    }
}

/// Definitions of `t` that have a relative or invalid IRI.
pub(crate) const INVALID: [&str; 11] = [
    r#""x""#,
    r#""""#,
    r#""../x""#,
    r#""http://e.org/a b""#,
    r#""http://e.org/%zz""#,
    r#"{"@id":"x"}"#,
    r#"{"@id":"x","@type":"@id","@container":"@set"}"#,
    r#"{"@type":"@id"}"#,
    r#"{"@id":"http://e.org/a b"}"#,
    r#"{"@id":"http://e.org/a b/","@prefix":false}"#,
    r#"{"@id":"x","@context":{"@vocab":"urn:w:"}}"#,
];
