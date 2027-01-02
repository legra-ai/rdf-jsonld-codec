//! A pull walker that turns one expanded item into statements on demand.

mod buffers;
mod draft;
mod frame;
mod list;
mod nesting;
mod predicate;
mod terms;
mod triple;
mod waiting;

use std::collections::VecDeque;

use rdf_structural_model::DatatypeOrigin;

pub(crate) use self::buffers::WalkerBuffers;
use self::draft::Draft;
use self::frame::{NodeFrame, Part};
use self::list::List;
pub(crate) use self::nesting::Nesting;
use self::predicate::Predicate;
pub(crate) use self::waiting::Waiting;
use super::identities::Identities;
use super::literal::LiteralPolicy;
use super::{Node, NodeOrdinal};
use crate::jcs::JsonLiteralForm;
use crate::json::JsonValue;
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

pub(super) enum Task {
    /// A top-level, graph or included member object, not yet identified.
    Member(JsonValue, GraphRef),
    /// Such objects, one after another.
    Members(std::vec::IntoIter<JsonValue>, GraphRef),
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
    /// In a place of its own, which keeps the other tasks small.
    List(Box<List>),
}

/// Walks one expanded item without materializing its statements.
pub(crate) struct RdfWalker {
    // bounded: the task stack holds parts of one bounded expanded item.
    pub(super) tasks: Vec<Task>,
    // bounded: one frame per node object being walked, nested by depth.
    pub(super) frames: Vec<NodeFrame>,
    /// The place of a list that is done, for the next one.
    spare_list: Option<Box<List>>,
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
    /// Nodes without an identifier and unfinished lists, walked or waiting:
    /// while there is one, implied blank nodes can still be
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
            spare_list: None,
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
            JsonValue::Array(members) => {
                self.tasks
                    .push(Task::Members(members.into_iter(), GraphRef::Default));
            }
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
                self.member(member, graph, ids);
            }
            Task::Members(members, graph) => {
                let graph = *graph;
                match members.next() {
                    Some(member) => self.member(member, graph, ids),
                    None => {
                        self.tasks.pop();
                    }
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
            Task::List(_) => self.list_step(ids),
        }
    }

    /// Walk `member` next, if it is a node.
    fn member(&mut self, member: JsonValue, graph: GraphRef, ids: &mut Identities) {
        if self.unlabelled == 0 {
            self.ordinal.advance();
        }
        if let JsonValue::Object(object) = member {
            let frame = NodeFrame::new(object, graph, ids);
            self.open(frame);
        } else {
            // A value in a graph takes a number, as one that is written out does.
            ids.blanks.next_number();
        }
    }

    /// Walk the node of `frame` next.
    fn open(&mut self, frame: NodeFrame) {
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
            Part::Members(members, graph) => {
                let members = members.into_array().into_iter();
                self.tasks.push(Task::Members(members, graph));
            }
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
