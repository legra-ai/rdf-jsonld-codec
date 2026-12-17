//! Shared construction helpers for the writer tests.

use iri_rfc3987::Iri;
use rdf_jsonld_codec::WriteOptions;
use rdf_structural_model::{GraphName, Literal, Quad, Subject, Term, Triple};

pub fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

/// Default writer options with the given item byte limit.
pub fn options(max_item_bytes: usize) -> WriteOptions {
    WriteOptions {
        scope: iri("urn:private:scope"),
        max_item_bytes,
        use_rdf_type: false,
        use_native_types: false,
        rdf_direction: None,
    }
}

/// A triple from `urn:s` through `urn:p` to `object`.
pub fn triple(object: Term) -> Triple {
    Triple::new(Subject::Iri(iri("urn:s")), iri("urn:p"), object)
}

/// A default-graph quad with an `rdf:JSON` literal object.
pub fn json_quad(lexical: &str) -> Quad {
    let datatype = iri("http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON");
    let literal = Literal::typed(lexical, datatype).unwrap();
    Quad::new(triple(Term::Literal(literal)), GraphName::Default)
}
