//! Which IRIs of a statement the document has as names.

use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, LiteralFacets, Subject, Term, Triple};

use super::{DocumentWriter, terms::TermWriter};

/// Where a name stands in a statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NameRole {
    /// The subject.
    Subject,
    /// The property.
    Property,
    /// The object.
    Object,
    /// The datatype of a literal.
    Datatype,
}

impl DocumentWriter {
    /// Call `see` with every IRI of `triple` that the document shows. Their
    /// namespaces are the ones to declare.
    ///
    /// The document does not show `rdf:type` where it is `@type`, nor
    /// `rdf:nil` as a value, nor the datatype of a literal that needs none.
    /// The IRIs of an RDF list are reported, although `@list` does not show
    /// them: a single statement does not tell whether it is part of one. A
    /// triple term has no names, because it cannot be written.
    pub fn names<'t>(triple: &'t Triple, see: &mut dyn FnMut(NameRole, &'t Iri<String>)) {
        if let Subject::Iri(iri) = triple.subject() {
            see(NameRole::Subject, iri);
        }
        let is_type = triple.predicate().as_str() == TermWriter::RDF_TYPE;
        let is_resource = matches!(triple.object(), Term::Iri(_) | Term::BlankNode(_));
        if !(is_type && is_resource) {
            see(NameRole::Property, triple.predicate());
        }
        match triple.object() {
            Term::Iri(iri) if !is_type && iri.as_str() == TermWriter::RDF_NIL => {}
            Term::Iri(iri) => see(NameRole::Object, iri),
            Term::Literal(literal) => {
                if Self::shows_datatype(literal) {
                    see(NameRole::Datatype, literal.metadata().datatype());
                }
            }
            Term::BlankNode(_) | Term::Triple(_) => {}
            Term::Extension(never) => match *never {},
        }
    }

    fn shows_datatype(literal: &Literal<String>) -> bool {
        matches!(literal.metadata().facets(), LiteralFacets::None)
            && literal.metadata().datatype().as_str() != TermWriter::XSD_STRING
            && !TermWriter::is_native(literal)
    }
}
