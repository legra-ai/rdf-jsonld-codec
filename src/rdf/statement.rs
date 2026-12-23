//! Statements produced by ToRDF before they reach the shared model.

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, GeneralizedGraphName, GeneralizedQuad, GeneralizedTerm, GeneralizedTriple,
    GraphName, Literal, Quad, Subject, Term, Triple,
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
    Literal(Literal),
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
    fn is_generalized(&self) -> bool {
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
    fn is_generalized(&self) -> bool {
        matches!(self, Self::Triple(triple) if triple.is_generalized())
    }

    fn into_term(self) -> Option<Term> {
        Some(match self {
            Self::Node(Node::Iri(iri)) => Term::Iri(iri),
            Self::Node(Node::Blank(id)) => Term::BlankNode(id),
            Self::Literal(literal) => Term::Literal(literal),
            Self::Triple(triple) => Term::Triple(Box::new(triple.into_triple()?)),
        })
    }

    fn into_generalized(self) -> GeneralizedTerm {
        match self {
            Self::Node(node) => node.generalized(),
            Self::Literal(literal) => GeneralizedTerm::Literal(literal),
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

impl Node {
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
    /// Whether a predicate, the statement's or that of a triple term in it,
    /// is a blank node (generalized RDF only).
    pub(crate) fn is_generalized(&self) -> bool {
        matches!(self.predicate, Node::Blank(_)) || self.object.is_generalized()
    }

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
