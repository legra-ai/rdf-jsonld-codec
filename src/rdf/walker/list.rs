//! Lists, whose cells all come before what their items say.

use super::draft::{NodeDraft, ObjectDraft};
use super::{GraphRef, NodeFrame, RdfWalker, Reference, Task, Waiting};
use crate::json::{JsonObject, JsonValue};
use crate::rdf::Node;
use crate::rdf::identities::Identities;
use crate::rdf::literal::Word;

/// A list whose cells are being written, and then its items that wait, the last
/// one first.
pub(in crate::rdf) struct List {
    /// The next cell, if there is one.
    cell: Option<Node>,
    items: std::vec::IntoIter<JsonValue>,
    graph: GraphRef,
    /// The nodes and lists among the items before `cell`.
    // bounded: by the items of the list, which are held.
    waiting: Vec<Waiter>,
    /// The identity of each [`Waiter::Node`], `None` if it is not a well-formed one.
    // bounded: one for each of these.
    nodes: Vec<Reference>,
}

/// A node or list that is an item of a list, until its turn comes. A list can
/// have many, so this is small.
pub(super) enum Waiter {
    /// A node with its identity in [`List::nodes`]: one from the document, or one
    /// of the last few.
    Node {
        unlabelled: bool,
        object: JsonObject,
    },
    /// A blank node without an identifier, as its number.
    Numbered(u64, JsonObject),
    /// A list whose first cell has a number.
    List(u64, std::vec::IntoIter<JsonValue>),
}

impl List {
    /// So many items get a place each, without a look at what they are, and keep
    /// their identities.
    pub(super) const FEW: usize = 8;

    fn new(head: Node, items: std::vec::IntoIter<JsonValue>, graph: GraphRef) -> Self {
        Self {
            cell: Some(head),
            items,
            graph,
            waiting: Vec::new(),
            nodes: Vec::new(),
        }
    }

    /// This place, for another list.
    fn again(
        mut self: Box<Self>,
        head: Node,
        items: std::vec::IntoIter<JsonValue>,
        graph: GraphRef,
    ) -> Box<Self> {
        self.cell = Some(head);
        self.items = items;
        self.graph = graph;
        self
    }

    /// Whether this holds little, now that nothing waits.
    fn is_small(&self) -> bool {
        self.waiting.capacity().max(self.nodes.capacity()) <= 1 + Self::FEW
    }

    pub(super) const fn cell(&self) -> Option<&Node> {
        self.cell.as_ref()
    }

    /// The node that waits last.
    pub(super) fn last_waiting(&self) -> Option<&Node> {
        self.nodes.last()?.as_ref()
    }

    fn wait(&mut self, waiter: Waiter) {
        if self.waiting.is_empty() {
            // In exact places.
            let (waiting, nodes) = match self.items.as_slice() {
                few if few.len() <= Self::FEW => (few.len(), few.len()),
                items => {
                    let (waiting, labelled) = Waiting::count(items);
                    (waiting, labelled + Self::FEW)
                }
            };
            self.waiting.reserve_exact(1 + waiting);
            self.nodes.reserve_exact(1 + nodes);
        }
        self.waiting.push(waiter);
    }
}

impl RdfWalker {
    /// Write the next cell of the list on top. Without one, walk the last item that
    /// waits.
    pub(super) fn list_step(&mut self, ids: &mut Identities) {
        let list = self.list_on_top();
        if let Some(item) = list.items.next() {
            return self.list_item(item, ids);
        }
        let (waiter, graph) = (list.waiting.pop(), list.graph);
        let node = match waiter {
            Some(Waiter::Node { .. }) => list.nodes.pop().flatten(),
            _ => None,
        };
        if list.waiting.is_empty()
            && let Some(Task::List(list)) = self.tasks.pop()
            && list.is_small()
        {
            self.spare_list = Some(list);
        }
        if let Some(waiter) = waiter {
            self.waiter(waiter, node, graph, ids);
        }
    }

    /// Write the cells of a list of `items` next, of which `head` is the first.
    pub(super) fn push_list(
        &mut self,
        head: Node,
        items: std::vec::IntoIter<JsonValue>,
        graph: GraphRef,
    ) {
        let list = match self.spare_list.take() {
            Some(spare) => spare.again(head, items, graph),
            None => Box::new(List::new(head, items, graph)),
        };
        self.tasks.push(Task::List(list));
    }

    /// Write the cell of `item`.
    fn list_item(&mut self, item: JsonValue, ids: &mut Identities) {
        let graph = self.list_on_top().graph;
        let first = self.object_term(item, graph, true, ids);
        let list = self.list_on_top();
        let is_last = list.items.len() == 0;
        let (next, rest) = if is_last {
            // Only what waits is still needed.
            list.items = Vec::new().into_iter();
            (None, NodeDraft::Word(Word::Nil))
        } else {
            (Some(Node::Blank(ids.blanks.fresh())), NodeDraft::Cell)
        };
        let cell = std::mem::replace(&mut list.cell, next);
        self.unlabelled -= usize::from(is_last);
        if first.is_some() {
            self.emit(
                Some(NodeDraft::OfNext),
                Some(NodeDraft::Word(Word::First)),
                first,
                graph,
            );
        }
        self.emit(
            cell.map(NodeDraft::Own),
            Some(NodeDraft::Word(Word::Rest)),
            Some(ObjectDraft::Node(rest)),
            graph,
        );
    }

    pub(super) const fn own_node(node: Node) -> ObjectDraft {
        ObjectDraft::Node(NodeDraft::Own(node))
    }

    /// The list on top.
    fn list_on_top(&mut self) -> &mut List {
        match self.tasks.last_mut() {
            Some(Task::List(list)) => list,
            _ => unreachable!("the top task is a list"),
        }
    }

    /// The term of a list that is an item of the one on top, where it waits.
    pub(super) fn waiting_list(
        &mut self,
        items: Vec<JsonValue>,
        ids: &mut Identities,
    ) -> ObjectDraft {
        self.unlabelled += 1;
        let number = ids.blanks.next_number();
        self.list_on_top()
            .wait(Waiter::List(number, items.into_iter()));
        Self::own_node(Node::Blank(ids.blanks.numbered(number)))
    }

    /// The term of a node that is an item of the list on top, where it waits.
    pub(super) fn waiting_node(
        &mut self,
        mut object: JsonObject,
        ids: &mut Identities,
    ) -> Option<ObjectDraft> {
        let id = object.take("@id");
        let unlabelled = id.is_none();
        self.unlabelled += usize::from(unlabelled);
        let list = self.list_on_top();
        if unlabelled && list.items.len() >= List::FEW {
            let number = ids.blanks.next_number();
            list.wait(Waiter::Numbered(number, object));
            let node = Node::Blank(ids.blanks.numbered(number));
            return Some(Self::own_node(node));
        }
        let node = Self::identify(id, ids);
        let draft = node
            .is_some()
            .then_some(ObjectDraft::Node(NodeDraft::Waiting));
        let list = self.list_on_top();
        list.wait(Waiter::Node { unlabelled, object });
        list.nodes.push(node);
        draft
    }

    /// Walk `waiter` next: its turn has come. `node` is its identity, if it kept
    /// that.
    fn waiter(&mut self, waiter: Waiter, node: Reference, graph: GraphRef, ids: &mut Identities) {
        let (node, unlabelled, object) = match waiter {
            Waiter::Node { unlabelled, object } => (node, unlabelled, object),
            Waiter::Numbered(number, object) => {
                let node = Node::Blank(ids.blanks.numbered(number));
                (Some(node), true, object)
            }
            Waiter::List(number, items) => {
                let head = Node::Blank(ids.blanks.numbered(number));
                return self.push_list(head, items, graph);
            }
        };
        // Opening the frame counts it again.
        self.unlabelled -= usize::from(unlabelled);
        self.open(NodeFrame::known(node, unlabelled, object, graph));
    }
}
