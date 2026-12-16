//! A pull walker that turns one expanded item into statements on demand.

use std::collections::VecDeque;
use std::sync::Arc;

use super::blank::BlankTableFull;
use super::identities::Identities;
use super::literal::{Converted, LiteralPolicy};
use super::{Node, ObjectTerm, Statement};
use crate::json::{JsonObject, JsonValue};

/// A graph position; `Invalid` suppresses every statement in that graph.
#[derive(Debug, Clone)]
enum Graph {
    Default,
    Named(Node),
    Invalid,
}

/// A reference that may fail to be a well-formed node.
type Reference = Option<Node>;

enum Task {
    /// A top-level or graph member node object.
    Member(JsonValue, Graph),
    /// The body of a node whose identity is already known.
    Body(JsonObject, Reference, Graph),
    /// Values of one forward or reverse property.
    Edges {
        subject: Reference,
        predicate: Reference,
        values: std::vec::IntoIter<JsonValue>,
        graph: Graph,
        reverse: bool,
    },
    /// The remaining items of a list, starting at the given cell.
    List(Node, std::vec::IntoIter<JsonValue>, Graph),
}

/// Walks one expanded item without materializing its statements.
pub(crate) struct RdfWalker {
    // bounded: the task stack holds parts of one bounded expanded item.
    tasks: Vec<Task>,
    // bounded: one task step emits at most three statements.
    ready: VecDeque<Statement>,
    policy: Arc<LiteralPolicy>,
}

impl RdfWalker {
    pub(crate) fn new(item: JsonValue, policy: Arc<LiteralPolicy>) -> Self {
        let tasks = item
            .into_array()
            .into_iter()
            .rev()
            .map(|member| Task::Member(member, Graph::Default))
            .collect();
        Self {
            tasks,
            ready: VecDeque::new(),
            policy,
        }
    }

    /// The next statement of this item, or `None` once it is exhausted.
    pub(crate) fn next(
        &mut self,
        ids: &mut Identities,
    ) -> Result<Option<Statement>, BlankTableFull> {
        loop {
            if let Some(statement) = self.ready.pop_front() {
                return Ok(Some(statement));
            }
            let Some(task) = self.tasks.pop() else {
                return Ok(None);
            };
            self.step(task, ids)?;
        }
    }

    fn step(&mut self, task: Task, ids: &mut Identities) -> Result<(), BlankTableFull> {
        match task {
            Task::Member(JsonValue::Object(mut object), graph) => {
                let subject = Self::identify(object.remove("@id"), ids)?;
                self.tasks.push(Task::Body(object, subject, graph));
            }
            Task::Member(..) => {}
            Task::Body(object, subject, graph) => self.body(object, subject, graph, ids)?,
            Task::Edges {
                subject,
                predicate,
                mut values,
                graph,
                reverse,
            } => {
                let Some(value) = values.next() else {
                    return Ok(());
                };
                // The last value takes the edge itself; earlier ones leave a
                // copy behind for the values that follow.
                let resume = (values.len() > 0).then(|| Task::Edges {
                    subject: subject.clone(),
                    predicate: predicate.clone(),
                    values,
                    graph: graph.clone(),
                    reverse,
                });
                if let Some(resume) = resume {
                    self.tasks.push(resume);
                }
                let object = self.object_term(value, &graph, ids)?;
                if reverse {
                    let source = match object {
                        Some(ObjectTerm::Node(node)) => Some(node),
                        _ => None,
                    };
                    self.emit(source, predicate, subject.map(ObjectTerm::Node), &graph);
                } else {
                    self.emit(subject, predicate, object, &graph);
                }
            }
            Task::List(cell, mut items, graph) => {
                if let Some(item) = items.next() {
                    let first = self.object_term(item, &graph, ids)?;
                    let rest = if items.len() > 0 {
                        Node::Blank(ids.blanks.fresh())
                    } else {
                        self.policy.vocabulary.nil.clone()
                    };
                    self.emit(
                        Some(cell.clone()),
                        Some(self.policy.vocabulary.first.clone()),
                        first,
                        &graph,
                    );
                    self.emit(
                        Some(cell),
                        Some(self.policy.vocabulary.rest.clone()),
                        Some(ObjectTerm::Node(rest.clone())),
                        &graph,
                    );
                    if items.len() > 0 {
                        self.tasks.push(Task::List(rest, items, graph));
                    }
                }
            }
        }
        Ok(())
    }
}

impl RdfWalker {
    fn body(
        &mut self,
        mut object: JsonObject,
        subject: Reference,
        graph: Graph,
        ids: &mut Identities,
    ) -> Result<(), BlankTableFull> {
        if let Some(types) = object.remove("@type") {
            let predicate = Some(self.policy.vocabulary.kind.clone());
            self.edges(
                subject.clone(),
                predicate,
                types.into_array(),
                &graph,
                false,
            );
        }
        if let Some(JsonValue::Object(reverse)) = object.remove("@reverse") {
            for (key, values) in reverse {
                let predicate = ids.predicate(&key)?;
                self.edges(
                    subject.clone(),
                    predicate,
                    values.into_array(),
                    &graph,
                    true,
                );
            }
        }
        if let Some(members) = object.remove("@graph") {
            let named = match &subject {
                Some(node) => Graph::Named(node.clone()),
                None => Graph::Invalid,
            };
            for member in members.into_array().into_iter().rev() {
                self.tasks.push(Task::Member(member, named.clone()));
            }
        }
        if let Some(included) = object.remove("@included") {
            for member in included.into_array().into_iter().rev() {
                self.tasks.push(Task::Member(member, graph.clone()));
            }
        }
        for (key, values) in object {
            if key.starts_with('@') {
                continue;
            }
            let predicate = ids.predicate(&key)?;
            self.edges(
                subject.clone(),
                predicate,
                values.into_array(),
                &graph,
                false,
            );
        }
        Ok(())
    }

    fn edges(
        &mut self,
        subject: Reference,
        predicate: Reference,
        values: Vec<JsonValue>,
        graph: &Graph,
        reverse: bool,
    ) {
        self.tasks.push(Task::Edges {
            subject,
            predicate,
            values: values.into_iter(),
            graph: graph.clone(),
            reverse,
        });
    }

    fn object_term(
        &mut self,
        value: JsonValue,
        graph: &Graph,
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
                Converted::Skip => None,
                Converted::Compound {
                    lexical,
                    language,
                    direction,
                } => {
                    let node = Node::Blank(ids.blanks.fresh());
                    let string = |text: String| {
                        ObjectTerm::Literal(rdf_structural_model::Literal::string(text))
                    };
                    let subject = Some(node.clone());
                    self.emit(
                        subject.clone(),
                        Some(self.policy.vocabulary.value.clone()),
                        Some(string(lexical)),
                        graph,
                    );
                    if let Some(language) = language {
                        self.emit(
                            subject.clone(),
                            Some(self.policy.vocabulary.language.clone()),
                            Some(string(language)),
                            graph,
                        );
                    }
                    self.emit(
                        subject,
                        Some(self.policy.vocabulary.direction.clone()),
                        Some(string(direction)),
                        graph,
                    );
                    Some(ObjectTerm::Node(node))
                }
            });
        }
        if let Some(list) = object.remove("@list") {
            let items = list.into_array();
            if items.is_empty() {
                return Ok(Some(ObjectTerm::Node(self.policy.vocabulary.nil.clone())));
            }
            let head = Node::Blank(ids.blanks.fresh());
            self.tasks
                .push(Task::List(head.clone(), items.into_iter(), graph.clone()));
            return Ok(Some(ObjectTerm::Node(head)));
        }
        let subject = Self::identify(object.remove("@id"), ids)?;
        self.tasks
            .push(Task::Body(object, subject.clone(), graph.clone()));
        Ok(subject.map(ObjectTerm::Node))
    }

    fn identify(id: Option<JsonValue>, ids: &mut Identities) -> Result<Reference, BlankTableFull> {
        match id {
            Some(JsonValue::String(text)) => ids.owned_node(text),
            Some(_) => Ok(None),
            None => Ok(Some(Node::Blank(ids.blanks.fresh()))),
        }
    }

    fn emit(
        &mut self,
        subject: Reference,
        predicate: Reference,
        object: Option<ObjectTerm>,
        graph: &Graph,
    ) {
        let graph = match graph {
            Graph::Default => None,
            Graph::Named(node) => Some(node.clone()),
            Graph::Invalid => return,
        };
        if let (Some(subject), Some(predicate), Some(object)) = (subject, predicate, object) {
            self.ready.push_back(Statement {
                subject,
                predicate,
                object,
                graph,
            });
        }
    }
}
