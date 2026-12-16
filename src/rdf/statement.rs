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
    fn generalized(self) -> GeneralizedTerm {
        match self {
            Self::Iri(iri) => GeneralizedTerm::Iri(iri),
            Self::Blank(id) => GeneralizedTerm::BlankNode(id),
        }
    }
}

impl Statement {
    /// Whether the predicate is a blank node (generalized RDF only).
    pub(crate) fn is_generalized(&self) -> bool {
        matches!(self.predicate, Node::Blank(_))
    }

    /// The standard RDF quad, or `None` for a blank-node predicate.
    pub(crate) fn into_quad(self) -> Option<Quad> {
        let Node::Iri(predicate) = self.predicate else {
            return None;
        };
        let subject = match self.subject {
            Node::Iri(iri) => Subject::Iri(iri),
            Node::Blank(id) => Subject::BlankNode(id),
        };
        let object = match self.object {
            ObjectTerm::Node(Node::Iri(iri)) => Term::Iri(iri),
            ObjectTerm::Node(Node::Blank(id)) => Term::BlankNode(id),
            ObjectTerm::Literal(literal) => Term::Literal(literal),
        };
        let graph = match self.graph {
            None => GraphName::Default,
            Some(Node::Iri(iri)) => GraphName::Iri(iri),
            Some(Node::Blank(id)) => GraphName::BlankNode(id),
        };
        Some(Quad::new(Triple::new(subject, predicate, object), graph))
    }

    pub(crate) fn into_generalized(self) -> GeneralizedQuad {
        let object = match self.object {
            ObjectTerm::Node(node) => node.generalized(),
            ObjectTerm::Literal(literal) => GeneralizedTerm::Literal(literal),
        };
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
