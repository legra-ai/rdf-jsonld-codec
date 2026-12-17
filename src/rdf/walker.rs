//! A pull walker that turns one expanded item into statements on demand.

mod terms;

use std::collections::VecDeque;
use std::sync::Arc;

use super::blank::BlankTableFull;
use super::identities::Identities;
use super::literal::LiteralPolicy;
use super::{Node, Statement};
use crate::json::{JsonObject, JsonValue, Key, ObjectIntoIter};

/// The graph of a statement: the default graph, the subject of the node
/// frame at an index, or `Invalid`, which suppresses every statement.
#[derive(Debug, Clone, Copy)]
pub(super) enum GraphRef {
    Default,
    Frame(usize),
    Invalid,
}

/// A reference that may fail to be a well-formed node.
pub(super) type Reference = Option<Node>;

/// The entries of a node object still to walk, in walking order: regular
/// properties from the last, then `@included`, `@graph`, `@reverse`
/// properties from the last, and `@type`.
pub(super) struct NodeFrame {
    pub(super) subject: Reference,
    graph: GraphRef,
    properties: ObjectIntoIter,
    included: Option<JsonValue>,
    members: Option<JsonValue>,
    reverse: Option<ObjectIntoIter>,
    types: Option<JsonValue>,
}

pub(super) enum Task {
    /// A top-level, graph or included member object, not yet identified.
    Member(JsonValue, GraphRef),
    /// The top node frame, whose identity is known. The task stays below
    /// the tasks of the node's values, which read its subject and graph.
    Node,
    /// Values of one forward or reverse property of the node frame at
    /// `owner`.
    Edges {
        owner: usize,
        predicate: Reference,
        values: std::vec::IntoIter<JsonValue>,
        reverse: bool,
    },
    /// The remaining items of a list, starting at the given cell.
    List(Node, std::vec::IntoIter<JsonValue>, GraphRef),
}

/// Walks one expanded item without materializing its statements.
pub(crate) struct RdfWalker {
    // bounded: the task stack holds parts of one bounded expanded item.
    pub(super) tasks: Vec<Task>,
    // bounded: one frame per node object being walked, nested by depth.
    pub(super) frames: Vec<NodeFrame>,
    // bounded: one task step queues at most four statements: a value and
    // the three of a compound literal.
    pub(super) ready: VecDeque<Statement>,
    pub(super) policy: Arc<LiteralPolicy>,
}

impl RdfWalker {
    pub(crate) fn new(policy: Arc<LiteralPolicy>) -> Self {
        Self {
            tasks: Vec::new(),
            frames: Vec::new(),
            ready: VecDeque::with_capacity(1),
            policy,
        }
    }

    /// Start walking `item`; the walker keeps its buffers between items.
    pub(crate) fn walk(&mut self, item: JsonValue) {
        self.tasks.clear();
        self.frames.clear();
        self.ready.clear();
        match item {
            JsonValue::Array(members) => self.tasks.extend(
                members
                    .into_iter()
                    .rev()
                    .map(|member| Task::Member(member, GraphRef::Default)),
            ),
            member => self.tasks.push(Task::Member(member, GraphRef::Default)),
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
            if self.tasks.is_empty() {
                return Ok(None);
            }
            self.step(ids)?;
        }
    }

    fn step(&mut self, ids: &mut Identities) -> Result<(), BlankTableFull> {
        let top = self.tasks.len() - 1;
        match &mut self.tasks[top] {
            Task::Member(..) => {
                let Some(Task::Member(member, graph)) = self.tasks.pop() else {
                    unreachable!("the top task is a member");
                };
                if let JsonValue::Object(mut object) = member {
                    let subject = Self::identify(object.remove("@id"), ids)?;
                    self.open(NodeFrame::new(object, subject, graph));
                }
            }
            Task::Node => {
                let index = self.frames.len() - 1;
                match self.frames[index].next_part(index) {
                    Some(part) => self.part(part, index, ids)?,
                    None => {
                        self.tasks.pop();
                        self.frames.pop();
                    }
                }
            }
            Task::Edges { values, .. } => match values.next() {
                Some(value) => self.edge(top, value, ids)?,
                None => {
                    self.tasks.pop();
                }
            },
            Task::List(_, items, _) => match items.next() {
                Some(item) => self.list_item(item, ids)?,
                None => {
                    self.tasks.pop();
                }
            },
        }
        Ok(())
    }

    /// Walk the node of `frame` next.
    pub(super) fn open(&mut self, frame: NodeFrame) {
        self.frames.push(frame);
        self.tasks.push(Task::Node);
    }

    /// Act on one part of the node frame at `owner`.
    fn part(
        &mut self,
        part: Part,
        owner: usize,
        ids: &mut Identities,
    ) -> Result<(), BlankTableFull> {
        match part {
            Part::Members(members, graph) => self.tasks.extend(
                members
                    .into_array()
                    .into_iter()
                    .rev()
                    .map(|member| Task::Member(member, graph)),
            ),
            Part::Edges(key, values, reverse) => {
                let predicate = ids.predicate(&key)?;
                self.edges(owner, predicate, values, reverse);
            }
            Part::Types(types) => {
                let predicate = Some(self.policy.vocabulary.kind.clone());
                self.edges(owner, predicate, types, false);
            }
        }
        Ok(())
    }

    fn edges(&mut self, owner: usize, predicate: Reference, values: JsonValue, reverse: bool) {
        self.tasks.push(Task::Edges {
            owner,
            predicate,
            values: values.into_array().into_iter(),
            reverse,
        });
    }
}

/// One piece of work a node frame hands out.
pub(super) enum Part {
    Members(JsonValue, GraphRef),
    Edges(Key, JsonValue, bool),
    Types(JsonValue),
}

impl NodeFrame {
    pub(super) fn new(mut object: JsonObject, subject: Reference, graph: GraphRef) -> Self {
        let types = object.remove("@type");
        let reverse = match object.remove("@reverse") {
            Some(JsonValue::Object(reverse)) => Some(reverse.into_iter()),
            _ => None,
        };
        let members = object.remove("@graph");
        let included = object.remove("@included");
        Self {
            subject,
            graph,
            properties: object.into_iter(),
            included,
            members,
            reverse,
            types,
        }
    }

    /// The next part of this frame, which sits at `index` among the frames.
    fn next_part(&mut self, index: usize) -> Option<Part> {
        for (key, values) in self.properties.by_ref().rev() {
            if !key.starts_with('@') {
                return Some(Part::Edges(key, values, false));
            }
        }
        if let Some(included) = self.included.take() {
            return Some(Part::Members(included, self.graph));
        }
        if let Some(members) = self.members.take() {
            let named = match self.subject {
                Some(_) => GraphRef::Frame(index),
                None => GraphRef::Invalid,
            };
            return Some(Part::Members(members, named));
        }
        if let Some(reverse) = &mut self.reverse
            && let Some((key, values)) = reverse.next_back()
        {
            return Some(Part::Edges(key, values, true));
        }
        self.types.take().map(Part::Types)
    }

    pub(super) fn graph(&self) -> GraphRef {
        self.graph
    }
}
