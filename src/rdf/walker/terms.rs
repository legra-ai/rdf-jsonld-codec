//! Statements of edges and list cells, and object terms of values.

use super::draft::{Draft, NodeDraft, ObjectDraft};
use super::{GraphRef, NodeFrame, Predicate, RdfWalker, Reference, Task};
use crate::expand::iri::TRIPLE;
use crate::json::JsonValue;
use crate::rdf::Node;
use crate::rdf::identities::Identities;
use crate::rdf::literal::{Converted, LiteralDraft, Word};

impl RdfWalker {
    /// The node frame at `index`.
    fn frame(&self, index: usize) -> &NodeFrame {
        &self.frames[index]
    }

    /// One value of the edges task at `index`.
    pub(super) fn edge(&mut self, index: usize, value: JsonValue, ids: &mut Identities) {
        let Task::Edges {
            owner,
            predicate,
            reverse,
            ..
        } = &self.tasks[index]
        else {
            unreachable!("the task is an edges task");
        };
        let predicate = match predicate {
            Some(Predicate::Shared(_)) => Some(NodeDraft::Predicate(index)),
            Some(Predicate::Blank(label)) => ids.node(label).map(NodeDraft::Own),
            Some(Predicate::Type) => Some(NodeDraft::Word(Word::Type)),
            None => None,
        };
        let (owner, reverse) = (*owner, *reverse);
        let graph = self.frame(owner).graph();
        let object = self.object_term(value, graph, ids);
        let subject = self.subject_of(owner);
        if reverse {
            let source = match object {
                Some(ObjectDraft::Node(node)) => Some(node),
                _ => None,
            };
            self.emit(source, predicate, subject.map(ObjectDraft::Node), graph);
        } else {
            self.emit(subject, predicate, object, graph);
        }
    }

    /// The subject of the node frame at `index`, if it is well formed.
    fn subject_of(&self, index: usize) -> Option<NodeDraft> {
        let subject = self.frame(index).subject.as_ref();
        subject.map(|_| NodeDraft::Subject(index))
    }

    /// The first item of the list task on top; the rest follows in a new
    /// cell, walked before anything the item itself started.
    pub(super) fn list_item(&mut self, item: JsonValue, ids: &mut Identities) {
        let Some(Task::List(cell, items, graph)) = self.tasks.pop() else {
            unreachable!("the top task is a list");
        };
        self.unlabelled -= 1;
        let first = self.object_term(item, graph, ids);
        let more = items.len() > 0;
        let next = more.then(|| Node::Blank(ids.blanks.fresh()));
        if first.is_some() {
            let cell = Some(NodeDraft::Own(cell.clone()));
            self.emit(cell, Some(NodeDraft::Word(Word::First)), first, graph);
        }
        let rest = match &next {
            Some(next) => NodeDraft::Own(next.clone()),
            None => NodeDraft::Word(Word::Nil),
        };
        self.emit(
            Some(NodeDraft::Own(cell)),
            Some(NodeDraft::Word(Word::Rest)),
            Some(ObjectDraft::Node(rest)),
            graph,
        );
        if let Some(next) = next {
            self.push_list(next, items, graph);
        }
    }

    fn push_list(&mut self, cell: Node, items: std::vec::IntoIter<JsonValue>, graph: GraphRef) {
        self.unlabelled += 1;
        self.tasks.push(Task::List(cell, items, graph));
    }

    fn object_term(
        &mut self,
        value: JsonValue,
        graph: GraphRef,
        ids: &mut Identities,
    ) -> Option<ObjectDraft> {
        let mut object = match value {
            JsonValue::Object(object) => object,
            // A type value: an IRI or blank node reference.
            text => {
                return text
                    .into_text()
                    .and_then(|text| ids.owned_node(text))
                    .map(|node| ObjectDraft::Node(NodeDraft::Own(node)));
            }
        };
        if object.contains_key("@value") {
            return match self.policy.convert(object, &mut ids.losses) {
                Converted::Literal(literal) => Some(ObjectDraft::Literal(literal)),
                Converted::Lost(lost) => {
                    ids.losses.push(lost);
                    None
                }
                Converted::Compound {
                    lexical,
                    language,
                    direction,
                } => Some(self.compound(lexical, language, direction, graph, ids)),
            };
        }
        if let Some(list) = object.remove("@list") {
            let items = list.into_array();
            if items.is_empty() {
                return Some(ObjectDraft::Node(NodeDraft::Word(Word::Nil)));
            }
            let head = Node::Blank(ids.blanks.fresh());
            self.push_list(head.clone(), items.into_iter(), graph);
            return Some(ObjectDraft::Node(NodeDraft::Own(head)));
        }
        if self.triple_terms
            && let Some(node) = object.remove(TRIPLE)
        {
            return self.triple_term(node, ids).map(ObjectDraft::Triple);
        }
        if object.is_reference()
            && let Some(id) = object.remove("@id")
        {
            // A reference has nothing to walk.
            return Self::identify(Some(id), ids)
                .map(|node| ObjectDraft::Node(NodeDraft::Own(node)));
        }
        let frame = NodeFrame::new(object, graph, ids);
        self.open(frame);
        self.subject_of(self.frames.len() - 1)
            .map(ObjectDraft::Node)
    }

    /// A compound literal node: its value, language and direction.
    fn compound(
        &mut self,
        lexical: String,
        language: Option<String>,
        direction: String,
        graph: GraphRef,
        ids: &mut Identities,
    ) -> ObjectDraft {
        let node = Node::Blank(ids.blanks.fresh());
        let parts = [
            (Word::Value, Some(lexical)),
            (Word::Language, language),
            (Word::Direction, Some(direction)),
        ];
        for (word, text) in parts {
            self.emit(
                Some(NodeDraft::Own(node.clone())),
                Some(NodeDraft::Word(word)),
                text.map(|text| ObjectDraft::Literal(LiteralDraft::string(text))),
                graph,
            );
        }
        ObjectDraft::Node(NodeDraft::Own(node))
    }

    pub(super) fn identify(id: Option<JsonValue>, ids: &mut Identities) -> Reference {
        let Some(id) = id else {
            return Some(Node::Blank(ids.blanks.fresh()));
        };
        // Expansion makes text without a meaning null, and tells that.
        id.into_text().and_then(|text| ids.owned_node(text))
    }

    fn emit(
        &mut self,
        subject: Option<NodeDraft>,
        predicate: Option<NodeDraft>,
        object: Option<ObjectDraft>,
        graph: GraphRef,
    ) {
        let (Some(subject), Some(predicate), Some(object)) = (subject, predicate, object) else {
            return;
        };
        if matches!(graph, GraphRef::Invalid) {
            return;
        }
        if let GraphRef::Frame(index) = graph {
            self.frames[index].has_statements = true;
        }
        self.ready.push_back(Draft {
            subject,
            predicate,
            object,
            graph,
        });
    }
}
