//! Statements of edges and list cells, and object terms of values.

use super::{GraphRef, NodeFrame, RdfWalker, Reference, Task};
use crate::expand::iri::TRIPLE;
use crate::json::JsonValue;
use crate::loss::{LossKind, LostData};
use crate::rdf::blank::BlankTableFull;
use crate::rdf::identities::Identities;
use crate::rdf::literal::Converted;
use crate::rdf::{Node, ObjectTerm, Statement};

impl RdfWalker {
    /// The node frame at `index`.
    fn frame(&self, index: usize) -> &NodeFrame {
        &self.frames[index]
    }

    /// One value of the edges task at `index`.
    pub(super) fn edge(
        &mut self,
        index: usize,
        value: JsonValue,
        ids: &mut Identities,
    ) -> Result<(), BlankTableFull> {
        let Task::Edges {
            owner,
            predicate,
            values,
            reverse,
        } = &mut self.tasks[index]
        else {
            unreachable!("the task is an edges task");
        };
        // The last value takes the predicate; earlier ones copy it.
        let predicate = match values.len() {
            0 => predicate.take(),
            _ => predicate.clone(),
        };
        let (owner, reverse) = (*owner, *reverse);
        let graph = self.frame(owner).graph();
        let object = self.object_term(value, graph, ids)?;
        let subject = self.frame(owner).subject.clone();
        if reverse {
            let source = match object {
                Some(ObjectTerm::Node(node)) => Some(node),
                _ => None,
            };
            self.emit(source, predicate, subject.map(ObjectTerm::Node), graph);
        } else {
            self.emit(subject, predicate, object, graph);
        }
        Ok(())
    }

    /// The first item of the list task on top; the rest follows in a new
    /// cell, walked before anything the item itself started.
    pub(super) fn list_item(
        &mut self,
        item: JsonValue,
        ids: &mut Identities,
    ) -> Result<(), BlankTableFull> {
        let Some(Task::List(cell, items, graph)) = self.tasks.pop() else {
            unreachable!("the top task is a list");
        };
        self.unlabelled -= 1;
        let first = self.object_term(item, graph, ids)?;
        let more = items.len() > 0;
        let rest = if more {
            Node::Blank(ids.blanks.fresh())
        } else {
            self.policy.constants.vocabulary.nil.clone()
        };
        let vocabulary = &self.policy.constants.vocabulary;
        let (first_predicate, rest_predicate) = (vocabulary.first.clone(), vocabulary.rest.clone());
        self.emit(Some(cell.clone()), Some(first_predicate), first, graph);
        self.emit(
            Some(cell),
            Some(rest_predicate),
            Some(ObjectTerm::Node(rest.clone())),
            graph,
        );
        if more {
            self.push_list(rest, items, graph);
        }
        Ok(())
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
    ) -> Result<Option<ObjectTerm>, BlankTableFull> {
        let mut object = match value {
            JsonValue::Object(object) => object,
            // A type value: an IRI or blank node reference.
            JsonValue::String(text) => {
                return Ok(ids.owned_node(text)?.map(ObjectTerm::Node));
            }
            _ => return Ok(None),
        };
        if object.contains_key("@value") {
            return Ok(match self.policy.convert(object) {
                Converted::Literal(literal) => Some(ObjectTerm::Literal(literal)),
                Converted::Lost(lost) => {
                    ids.lose(lost);
                    None
                }
                Converted::Compound {
                    lexical,
                    language,
                    direction,
                } => Some(self.compound(lexical, language, direction, graph, ids)),
            });
        }
        if let Some(list) = object.remove("@list") {
            let items = list.into_array();
            if items.is_empty() {
                return Ok(Some(ObjectTerm::Node(
                    self.policy.constants.vocabulary.nil.clone(),
                )));
            }
            let head = Node::Blank(ids.blanks.fresh());
            self.push_list(head.clone(), items.into_iter(), graph);
            return Ok(Some(ObjectTerm::Node(head)));
        }
        if self.triple_terms
            && let Some(node) = object.remove(TRIPLE)
        {
            return self.triple_term(node, ids);
        }
        let frame = NodeFrame::new(object, graph, ids)?;
        let term = frame.subject.clone().map(ObjectTerm::Node);
        self.open(frame);
        Ok(term)
    }

    /// A compound literal node: its value, language and direction.
    fn compound(
        &mut self,
        lexical: String,
        language: Option<String>,
        direction: String,
        graph: GraphRef,
        ids: &mut Identities,
    ) -> ObjectTerm {
        let node = Node::Blank(ids.blanks.fresh());
        let string =
            |text: String| ObjectTerm::Literal(rdf_structural_model::Literal::string(text));
        let vocabulary = &self.policy.constants.vocabulary;
        let (value, language_predicate, direction_predicate) = (
            vocabulary.value.clone(),
            vocabulary.language.clone(),
            vocabulary.direction.clone(),
        );
        let subject = Some(node.clone());
        self.emit(subject.clone(), Some(value), Some(string(lexical)), graph);
        if let Some(language) = language {
            self.emit(
                subject.clone(),
                Some(language_predicate),
                Some(string(language)),
                graph,
            );
        }
        self.emit(
            subject,
            Some(direction_predicate),
            Some(string(direction)),
            graph,
        );
        ObjectTerm::Node(node)
    }

    pub(super) fn identify(
        id: Option<JsonValue>,
        ids: &mut Identities,
    ) -> Result<Reference, BlankTableFull> {
        match id {
            Some(JsonValue::String(text)) => ids.owned_node(text),
            // Expansion made it null: its text had the form of a keyword.
            Some(_) => {
                ids.lose(LostData::new(LossKind::Keyword, "@id"));
                Ok(None)
            }
            None => Ok(Some(Node::Blank(ids.blanks.fresh()))),
        }
    }

    fn emit(
        &mut self,
        subject: Reference,
        predicate: Reference,
        object: Option<ObjectTerm>,
        graph: GraphRef,
    ) {
        let (Some(subject), Some(predicate), Some(object)) = (subject, predicate, object) else {
            return;
        };
        let graph = match graph {
            GraphRef::Default => None,
            GraphRef::Frame(index) => self.frame(index).subject.clone(),
            GraphRef::Invalid => return,
        };
        self.ready.push_back(Statement {
            subject,
            predicate,
            object,
            graph,
        });
    }
}
