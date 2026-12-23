//! A pull walker that turns one expanded item into statements on demand.

mod terms;
mod triple;

use std::collections::VecDeque;

use super::blank::BlankTableFull;
use super::identities::Identities;
use super::literal::{Constants, LiteralPolicy};
use super::{Node, NodeOrdinal, Statement};
use crate::budget::Retained;
use crate::jcs::JsonLiteralForm;
use crate::json::{JsonObject, JsonValue, Key, ObjectIntoIter};
use crate::loss::{DataLoss, LostData};
use crate::writer::RdfDirection;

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

/// Why a walk stopped.
#[derive(Debug)]
pub(crate) enum WalkHalt {
    BlankTableFull,
    /// A statement would be left out, which the caller refuses.
    Lost(LostData),
}

impl From<BlankTableFull> for WalkHalt {
    fn from(_: BlankTableFull) -> Self {
        Self::BlankTableFull
    }
}

/// The entries of a node object still to walk, in walking order: regular
/// properties from the last, then `@included`, `@graph`, `@reverse`
/// properties from the last, and `@type`.
pub(super) struct NodeFrame {
    pub(super) subject: Reference,
    /// Whether the subject is a blank node without an identifier.
    unlabelled: bool,
    graph: GraphRef,
    properties: ObjectIntoIter,
    /// The first regular property, read while looking past the keywords.
    first: Option<(Key, JsonValue)>,
    types: Option<JsonValue>,
    /// `@included`, `@graph` and `@reverse`, which few nodes have.
    rare: Option<Box<RareParts>>,
}

/// The keyword entries of a node object that few nodes have.
#[derive(Default)]
struct RareParts {
    included: Option<JsonValue>,
    members: Option<JsonValue>,
    reverse: Option<ObjectIntoIter>,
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

/// The allocations of a walker between two documents.
#[derive(Default)]
pub(crate) struct WalkerBuffers {
    tasks: Vec<Task>,
    frames: Vec<NodeFrame>,
    ready: VecDeque<Statement>,
    constants: Option<Constants>,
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
    pub(super) policy: LiteralPolicy,
    /// Whether expanded items may hold triple terms.
    pub(super) triple_terms: bool,
    data_loss: DataLoss,
    ordinal: NodeOrdinal,
    /// Node frames without an identifier and unfinished lists on the
    /// stacks: while there is one, implied blank nodes can still be
    /// mentioned.
    pub(super) unlabelled: usize,
}

impl RdfWalker {
    pub(crate) fn new(
        rdf_direction: Option<RdfDirection>,
        json: JsonLiteralForm,
        triple_terms: bool,
        data_loss: DataLoss,
        mut buffers: WalkerBuffers,
    ) -> Self {
        buffers.ready.reserve_exact(1);
        Self {
            tasks: buffers.tasks,
            frames: buffers.frames,
            ready: buffers.ready,
            policy: LiteralPolicy::new(rdf_direction, data_loss, json, buffers.constants),
            triple_terms,
            data_loss,
            ordinal: NodeOrdinal::default(),
            unlabelled: 0,
        }
    }

    /// The emptied buffers and the constant terms.
    pub(crate) fn into_buffers(mut self) -> WalkerBuffers {
        self.clear();
        self.tasks.shrink_to(Retained::SCRATCH);
        self.frames.shrink_to(Retained::SCRATCH);
        WalkerBuffers {
            tasks: self.tasks,
            frames: self.frames,
            ready: self.ready,
            constants: Some(self.policy.into_constants()),
        }
    }

    fn clear(&mut self) {
        self.tasks.clear();
        self.frames.clear();
        self.ready.clear();
        self.unlabelled = 0;
    }

    /// The ordinal of the last statement returned.
    pub(crate) const fn ordinal(&self) -> NodeOrdinal {
        self.ordinal
    }

    /// Start walking `item`; the walker keeps its buffers between items.
    pub(crate) fn walk(&mut self, item: JsonValue) {
        self.clear();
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
    pub(crate) fn next(&mut self, ids: &mut Identities) -> Result<Option<Statement>, WalkHalt> {
        loop {
            if let Some(statement) = self.ready.pop_front() {
                return Ok(Some(statement));
            }
            if self.tasks.is_empty() {
                return Ok(None);
            }
            self.step(ids)?;
            if self.data_loss == DataLoss::Refuse
                && let Some(lost) = ids.take_lost()
            {
                return Err(WalkHalt::Lost(lost));
            }
        }
    }

    fn step(&mut self, ids: &mut Identities) -> Result<(), BlankTableFull> {
        let top = self.tasks.len() - 1;
        match &mut self.tasks[top] {
            Task::Member(..) => {
                let Some(Task::Member(member, graph)) = self.tasks.pop() else {
                    unreachable!("the top task is a member");
                };
                if self.unlabelled == 0 {
                    self.ordinal.advance();
                }
                if let JsonValue::Object(object) = member {
                    let frame = NodeFrame::new(object, graph, ids)?;
                    self.open(frame);
                }
            }
            Task::Node => {
                let index = self.frames.len() - 1;
                match self.frames[index].next_part(index) {
                    Some(part) => self.part(part, index, ids)?,
                    None => {
                        self.tasks.pop();
                        if self.frames.pop().is_some_and(|frame| frame.unlabelled) {
                            self.unlabelled -= 1;
                        }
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
        // Frames are few and large: grow one at a time, kept across items.
        self.unlabelled += usize::from(frame.unlabelled);
        self.frames.reserve_exact(1);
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
                let predicate = Some(self.policy.constants.vocabulary.kind.clone());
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
    /// The frame of a node object, identified by its `@id` or a fresh
    /// blank node. Keywords sort before IRIs and blank node identifiers,
    /// so they are read from the front without searching.
    pub(super) fn new(
        object: JsonObject,
        graph: GraphRef,
        ids: &mut Identities,
    ) -> Result<Self, BlankTableFull> {
        let mut properties = object.into_iter();
        let (mut id, mut types, mut rare, mut first) = (None, None, None::<Box<RareParts>>, None);
        for (key, value) in properties.by_ref() {
            if !key.starts_with('@') {
                first = Some((key, value));
                break;
            }
            match key.as_str() {
                "@id" => id = Some(value),
                "@type" => types = Some(value),
                "@included" => rare.get_or_insert_default().included = Some(value),
                "@graph" => rare.get_or_insert_default().members = Some(value),
                "@reverse" => {
                    if let JsonValue::Object(reverse) = value {
                        rare.get_or_insert_default().reverse = Some(reverse.into_iter());
                    }
                }
                _ => {}
            }
        }
        Ok(Self {
            unlabelled: id.is_none(),
            subject: RdfWalker::identify(id, ids)?,
            graph,
            properties,
            first,
            types,
            rare,
        })
    }

    /// The next part of this frame, which sits at `index` among the frames.
    fn next_part(&mut self, index: usize) -> Option<Part> {
        if let Some((key, values)) = self.properties.next_back().or_else(|| self.first.take()) {
            return Some(Part::Edges(key, values, false));
        }
        if let Some(rare) = &mut self.rare {
            if let Some(included) = rare.included.take() {
                return Some(Part::Members(included, self.graph));
            }
            if let Some(members) = rare.members.take() {
                let named = match self.subject {
                    Some(_) => GraphRef::Frame(index),
                    None => GraphRef::Invalid,
                };
                return Some(Part::Members(members, named));
            }
            if let Some(reverse) = &mut rare.reverse
                && let Some((key, values)) = reverse.next_back()
            {
                return Some(Part::Edges(key, values, true));
            }
        }
        self.types.take().map(Part::Types)
    }

    pub(super) fn graph(&self) -> GraphRef {
        self.graph
    }
}
