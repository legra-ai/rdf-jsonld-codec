//! A pull walker that turns one expanded item into statements on demand.

mod draft;
mod predicate;
mod terms;
mod triple;

use std::borrow::Cow;
use std::collections::VecDeque;

use rdf_structural_model::{BlankNodeLabel, DatatypeOrigin};

use self::draft::Draft;
use self::predicate::Predicate;
use super::identities::Identities;
use super::literal::{Constants, LiteralPolicy};
use super::{Node, NodeOrdinal};
use crate::budget::Retained;
use crate::jcs::JsonLiteralForm;
use crate::json::{JsonObject, JsonValue, Key, ObjectIntoIter};
use crate::loss::{DataLoss, LossKind, LostData};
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

/// The entries of a node object still to walk, in walking order: regular
/// properties from the last, then `@included`, `@graph`, `@reverse`
/// properties from the last, and `@type`.
pub(super) struct NodeFrame {
    pub(super) subject: Reference,
    /// Whether the subject is a blank node without an identifier.
    unlabelled: bool,
    graph: GraphRef,
    /// Whether a statement of the graph that this node names was found.
    pub(super) has_statements: bool,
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
    /// The name of the member that holds `members`.
    named: Option<Key>,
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
        predicate: Option<Predicate>,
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
    ready: VecDeque<Draft>,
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
    ready: VecDeque<Draft>,
    /// Whether the first waiting statement was lent.
    lent: bool,
    /// The datatype origin of the statement taken last.
    taken: Option<DatatypeOrigin>,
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
    /// How deep nodes nest in most documents.
    const FEW_FRAMES: usize = 8;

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
            lent: false,
            taken: None,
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
        self.lent = false;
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

    /// Walk on until a statement of this item waits, to be taken, lent or
    /// skipped; `false` once the item is exhausted.
    pub(crate) fn advance(&mut self, ids: &mut Identities) -> Result<bool, LostData> {
        loop {
            if !self.ready.is_empty() {
                return Ok(true);
            }
            if self.tasks.is_empty() {
                return Ok(false);
            }
            self.step(ids);
            if self.data_loss.may_refuse()
                && let Some(lost) = ids.losses.take_refused()
            {
                return Err(lost);
            }
        }
    }

    fn step(&mut self, ids: &mut Identities) {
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
                    let frame = NodeFrame::new(object, graph, ids);
                    self.open(frame);
                }
            }
            Task::Node => {
                let index = self.frames.len() - 1;
                match self.frames[index].next_part(index) {
                    Some(part) => self.part(part, index, ids),
                    None => {
                        self.tasks.pop();
                        let frame = self.frames.pop().expect("the frame of the task");
                        self.unlabelled -= usize::from(frame.unlabelled);
                        if self.data_loss.refuses(LossKind::EmptyGraph) {
                            frame.note_graph(ids);
                        }
                    }
                }
            }
            Task::Edges { values, .. } => match values.next() {
                Some(value) => self.edge(top, value, ids),
                None => {
                    self.tasks.pop();
                }
            },
            Task::List(_, items, _) => match items.next() {
                Some(item) => self.list_item(item, ids),
                None => {
                    self.tasks.pop();
                }
            },
        }
    }

    /// Walk the node of `frame` next.
    pub(super) fn open(&mut self, frame: NodeFrame) {
        self.unlabelled += usize::from(frame.unlabelled);
        if self.frames.len() < Self::FEW_FRAMES {
            // Frames are large: grow one at a time, kept across items.
            self.frames.reserve_exact(1);
        }
        self.frames.push(frame);
        self.tasks.push(Task::Node);
    }

    /// Act on one part of the node frame at `owner`.
    fn part(&mut self, part: Part, owner: usize, ids: &mut Identities) {
        match part {
            Part::Members(members, graph) => self.tasks.extend(
                members
                    .into_array()
                    .into_iter()
                    .rev()
                    .map(|member| Task::Member(member, graph)),
            ),
            Part::Edges(key, values, reverse) => {
                let predicate = Predicate::of(key, ids);
                self.edges(owner, predicate, values, reverse);
            }
            Part::Types(types) => {
                self.edges(owner, Some(Predicate::Type), types, false);
            }
        }
    }

    fn edges(
        &mut self,
        owner: usize,
        predicate: Option<Predicate>,
        values: JsonValue,
        reverse: bool,
    ) {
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
    pub(super) fn new(object: JsonObject, graph: GraphRef, ids: &mut Identities) -> Self {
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
                "@graph" => {
                    let rare = rare.get_or_insert_default();
                    rare.members = Some(value);
                    rare.named = Some(key);
                }
                "@reverse" => {
                    if let JsonValue::Object(reverse) = value {
                        rare.get_or_insert_default().reverse = Some(reverse.into_iter());
                    }
                }
                _ => {}
            }
        }
        Self {
            unlabelled: id.is_none(),
            subject: RdfWalker::identify(id, ids),
            graph,
            has_statements: false,
            properties,
            first,
            types,
            rare,
        }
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

    /// Note whether the graph that this node names, if any, has statements.
    fn note_graph(&self, ids: &mut Identities) {
        let member = self.rare.as_ref().and_then(|rare| rare.named.as_ref());
        let (Some(member), Some(name)) = (member, &self.subject) else {
            return;
        };
        if self.has_statements {
            // No other node object can mention an unlabelled graph.
            if !self.unlabelled {
                ids.graphs.fill(name);
            }
            return;
        }
        let text = match name {
            Node::Iri(name) => Cow::Borrowed(name.as_str()),
            Node::Blank(name) => BlankNodeLabel::document_label(name.label())
                .map_or(Cow::Borrowed("@graph"), |label| format!("_:{label}").into()),
        };
        let lost = LostData::new(LossKind::EmptyGraph, text).of_member(member);
        let lost = if self.unlabelled {
            Some(lost)
        } else {
            ids.graphs.leave_empty(name, lost)
        };
        if let Some(lost) = lost {
            ids.losses.push(lost);
        }
    }

    pub(super) fn graph(&self) -> GraphRef {
        self.graph
    }
}
