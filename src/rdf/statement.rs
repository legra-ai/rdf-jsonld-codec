//! Statements produced by ToRDF before they reach the shared model.

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, DatatypeOrigin, GeneralizedGraphName, GeneralizedQuad, GeneralizedTerm,
    GeneralizedTriple, GraphName, Literal, Quad, Subject, Term, Triple,
};

/// An IRI or scoped blank node in a subject, predicate or graph position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Node {
    Iri(Iri<String>),
    Blank(BlankNodeId),
}

/// An RDF object: a node or a literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ObjectTerm {
    Node(Node),
    /// A literal, and whether the document gave its datatype.
    Literal(Literal, DatatypeOrigin),
    Triple(Box<TripleTerm>),
}

/// The triple of a triple term, which is not a statement of the document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TripleTerm {
    pub(crate) subject: Node,
    pub(crate) predicate: Node,
    pub(crate) object: ObjectTerm,
}

impl TripleTerm {
    pub(super) fn is_generalized(&self) -> bool {
        matches!(self.predicate, Node::Blank(_)) || self.object.is_generalized()
    }

    fn into_triple(self) -> Option<Triple> {
        let Node::Iri(predicate) = self.predicate else {
            return None;
        };
        Some(Triple::new(
            self.subject.into_subject(),
            predicate,
            self.object.into_term()?,
        ))
    }

    fn into_generalized(self) -> GeneralizedTriple {
        GeneralizedTriple::new(
            self.subject.generalized(),
            self.predicate.generalized(),
            self.object.into_generalized(),
        )
    }
}

impl ObjectTerm {
    /// How the literal, this one or the innermost object of the triple term,
    /// got its datatype.
    ///
    /// Recursion is bounded: expansion limits how deep triple terms nest.
    pub(super) fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        match self {
            Self::Node(_) => None,
            Self::Literal(_, origin) => Some(*origin),
            Self::Triple(triple) => triple.object.datatype_origin(),
        }
    }

    fn is_generalized(&self) -> bool {
        matches!(self, Self::Triple(triple) if triple.is_generalized())
    }

    fn into_term(self) -> Option<Term> {
        Some(match self {
            Self::Node(Node::Iri(iri)) => Term::Iri(iri),
            Self::Node(Node::Blank(id)) => Term::BlankNode(id),
            Self::Literal(literal, _) => Term::Literal(literal),
            Self::Triple(triple) => Term::Triple(Box::new(triple.into_triple()?)),
        })
    }

    fn into_generalized(self) -> GeneralizedTerm {
        match self {
            Self::Node(node) => node.generalized(),
            Self::Literal(literal, _) => GeneralizedTerm::Literal(literal),
            Self::Triple(triple) => GeneralizedTerm::Triple(Box::new(triple.into_generalized())),
        }
    }
}

/// One converted statement; its predicate may be a blank node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Statement {
    pub(crate) subject: Node,
    pub(crate) predicate: Node,
    pub(crate) object: ObjectTerm,
    pub(crate) graph: Option<Node>,
}

impl TripleTerm {
    /// This triple term, which is not generalized, in its own text. It takes
    /// one allocation per triple.
    pub(super) fn lent_term(&self) -> Term<&str> {
        let Node::Iri(predicate) = &self.predicate else {
            unreachable!("a generalized triple term is not lent");
        };
        let object = match &self.object {
            ObjectTerm::Node(node) => node.lent_term(),
            ObjectTerm::Literal(literal, _) => Term::Literal(literal.as_ref()),
            ObjectTerm::Triple(triple) => triple.lent_term(),
        };
        let triple = Triple::new(self.subject.lent_subject(), predicate.borrow(), object);
        Term::Triple(Box::new(triple))
    }
}

impl Node {
    pub(super) fn lent_subject(&self) -> Subject<&str> {
        match self {
            Self::Iri(iri) => Subject::Iri(iri.borrow()),
            Self::Blank(id) => Subject::BlankNode(id.as_ref()),
        }
    }

    pub(super) fn lent_term(&self) -> Term<&str> {
        match self {
            Self::Iri(iri) => Term::Iri(iri.borrow()),
            Self::Blank(id) => Term::BlankNode(id.as_ref()),
        }
    }

    pub(super) fn lent_graph(&self) -> GraphName<&str> {
        match self {
            Self::Iri(iri) => GraphName::Iri(iri.borrow()),
            Self::Blank(id) => GraphName::BlankNode(id.as_ref()),
        }
    }

    fn into_subject(self) -> Subject {
        match self {
            Self::Iri(iri) => Subject::Iri(iri),
            Self::Blank(id) => Subject::BlankNode(id),
        }
    }

    fn generalized(self) -> GeneralizedTerm {
        match self {
            Self::Iri(iri) => GeneralizedTerm::Iri(iri),
            Self::Blank(id) => GeneralizedTerm::BlankNode(id),
        }
    }
}

impl Statement {
    /// The standard RDF quad, or `None` for a blank-node predicate.
    pub(crate) fn into_quad(self) -> Option<Quad> {
        let Node::Iri(predicate) = self.predicate else {
            return None;
        };
        let subject = self.subject.into_subject();
        let object = self.object.into_term()?;
        let graph = match self.graph {
            None => GraphName::Default,
            Some(Node::Iri(iri)) => GraphName::Iri(iri),
            Some(Node::Blank(id)) => GraphName::BlankNode(id),
        };
        Some(Quad::new(Triple::new(subject, predicate, object), graph))
    }

    pub(crate) fn into_generalized(self) -> GeneralizedQuad {
        let object = self.object.into_generalized();
        let graph = match self.graph {
            None => GeneralizedGraphName::Default,
            Some(node) => GeneralizedGraphName::Term(node.generalized()),
        };
        GeneralizedQuad::new(
            GeneralizedTriple::new(
                self.subject.generalized(),
                self.predicate.generalized(),
                object,
            ),
            graph,
        )
    }
}
