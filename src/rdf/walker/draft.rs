//! Statements whose parts are still in the walker.

use rdf_structural_model::{DatatypeOrigin, GraphName, Quad, Triple};

use super::{GraphRef, List, Predicate, RdfWalker, Task};
use crate::rdf::literal::{LiteralDraft, Word};
use crate::rdf::{Node, ObjectTerm, Statement, TripleTerm};

/// A node of a waiting statement. The walker does not step while a statement
/// waits, so the places that these refer to stay as they are.
pub(super) enum NodeDraft {
    Own(Node),
    /// The well-formed subject of the node frame at an index.
    Subject(usize),
    /// The shared predicate of the edges task at an index.
    Predicate(usize),
    Word(Word),
    /// The next cell of the list on top.
    Cell,
    /// The item that waits last in the list on top.
    Waiting,
    /// The subject of the statement that waits after this one.
    OfNext,
}

/// The object of a waiting statement.
pub(super) enum ObjectDraft {
    Node(NodeDraft),
    Literal(LiteralDraft),
    Triple(Box<TripleTerm>),
}

/// A statement that waits to be taken or lent.
pub(super) struct Draft {
    pub(super) subject: NodeDraft,
    pub(super) predicate: NodeDraft,
    pub(super) object: ObjectDraft,
    /// Not [`GraphRef::Invalid`].
    pub(super) graph: GraphRef,
}

impl RdfWalker {
    /// Take the waiting statement that [`Self::advance`] found.
    pub(crate) fn take(&mut self) -> Statement {
        let draft = self.ready.pop_front().expect("a waiting statement");
        let subject = self.own(draft.subject);
        let predicate = self.own(draft.predicate);
        let object = match draft.object {
            ObjectDraft::Node(node) => ObjectTerm::Node(self.own(node)),
            ObjectDraft::Literal(literal) => {
                let origin = literal.datatype_origin();
                ObjectTerm::Literal(self.policy.own(literal), origin)
            }
            ObjectDraft::Triple(triple) => ObjectTerm::Triple(triple),
        };
        self.taken = object.datatype_origin();
        let graph = match draft.graph {
            GraphRef::Frame(index) => Some(self.subject(index).clone()),
            GraphRef::Default | GraphRef::Invalid => None,
        };
        Statement {
            subject,
            predicate,
            object,
            graph,
        }
    }

    /// Drop the waiting statement.
    pub(crate) fn skip(&mut self) {
        self.ready.pop_front();
    }

    /// Keep the waiting statement until the next pull has to
    /// [`Self::release`] it.
    pub(crate) const fn hold(&mut self) {
        self.lent = true;
    }

    /// How the literal of the statement taken or lent last got its datatype.
    pub(crate) fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        if !self.lent {
            return self.taken;
        }
        match &self.waiting().object {
            ObjectDraft::Node(_) => None,
            ObjectDraft::Literal(literal) => Some(literal.datatype_origin()),
            ObjectDraft::Triple(triple) => triple.object.datatype_origin(),
        }
    }

    /// Forget the last statement, and drop it if it was lent.
    pub(crate) fn release(&mut self) {
        self.taken = None;
        if std::mem::take(&mut self.lent) {
            self.skip();
        }
    }

    /// Whether a predicate of the waiting statement, its own or that of a
    /// triple term in it, is a blank node (generalized RDF only).
    pub(crate) fn is_generalized(&self) -> bool {
        let draft = self.waiting();
        matches!(self.node(&draft.predicate), Node::Blank(_))
            || matches!(&draft.object, ObjectDraft::Triple(triple) if triple.is_generalized())
    }

    /// The waiting statement, which is not generalized, in the text that the
    /// walker holds.
    pub(crate) fn lent(&self) -> Quad<&str> {
        let draft = self.waiting();
        let Node::Iri(predicate) = self.node(&draft.predicate) else {
            unreachable!("a generalized statement is not lent");
        };
        let object = match &draft.object {
            ObjectDraft::Node(node) => self.node(node).lent_term(),
            ObjectDraft::Literal(literal) => {
                rdf_structural_model::Term::Literal(self.policy.lent(literal))
            }
            ObjectDraft::Triple(triple) => triple.lent_term(),
        };
        let graph = match draft.graph {
            GraphRef::Frame(index) => self.subject(index).lent_graph(),
            GraphRef::Default | GraphRef::Invalid => GraphName::Default,
        };
        let subject = self.node(&draft.subject).lent_subject();
        Quad::new(Triple::new(subject, predicate.borrow(), object), graph)
    }

    fn waiting(&self) -> &Draft {
        self.ready.front().expect("a waiting statement")
    }

    fn subject(&self, index: usize) -> &Node {
        let subject = self.frames[index].subject.as_ref();
        subject.expect("a well-formed subject")
    }

    fn node<'a>(&'a self, draft: &'a NodeDraft) -> &'a Node {
        match draft {
            NodeDraft::Own(node) => node,
            NodeDraft::Subject(index) => self.subject(*index),
            NodeDraft::Predicate(index) => match &self.tasks[*index] {
                Task::Edges {
                    predicate: Some(Predicate::Shared(predicate)),
                    ..
                } => predicate,
                _ => unreachable!("the task has a shared predicate"),
            },
            NodeDraft::Word(word) => self.policy.constants.vocabulary.node(*word),
            NodeDraft::Cell => self.list().and_then(List::cell).expect("a next cell"),
            NodeDraft::Waiting => {
                let node = self.list().and_then(List::last_waiting);
                node.expect("a well-formed node that waits")
            }
            NodeDraft::OfNext => self.node(&self.ready[1].subject),
        }
    }

    /// The list on top.
    fn list(&self) -> Option<&List> {
        match self.tasks.last() {
            Some(Task::List(list)) => Some(list),
            _ => None,
        }
    }

    fn own(&self, draft: NodeDraft) -> Node {
        match draft {
            NodeDraft::Own(node) => node,
            // This one was taken off the front already.
            NodeDraft::OfNext => self.node(&self.waiting().subject).clone(),
            other => self.node(&other).clone(),
        }
    }
}
