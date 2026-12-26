//! [`Node`] — a B+ tree of terms whose copies share their nodes.

use std::slice;
use std::sync::Arc;

use super::term_name::{Sought, TermName};
use super::terms::Term;

/// A part of the tree. Terms are in the leaves, which all have the same
/// depth. A node that loses entries is not joined with another one, only
/// left out once it is empty.
#[derive(Debug)]
pub(super) enum Node {
    // bounded: both by `MOST`.
    Leaf(Vec<Term>),
    Inner(Vec<Child>),
}

#[derive(Debug, Clone)]
pub(super) struct Child {
    /// No name in `node` is before it, and no name of the children before
    /// this one is after it or the same. It says nothing in the first child.
    from: TermName,
    node: Arc<Node>,
}

impl Clone for Node {
    /// A node is copied to be changed, so there is room for more.
    fn clone(&self) -> Self {
        match self {
            Self::Leaf(terms) => Self::Leaf(Self::copy(terms)),
            Self::Inner(children) => Self::Inner(Self::copy(children)),
        }
    }
}

impl Node {
    /// The most entries of a node.
    pub(super) const MOST: usize = 16;

    pub(super) fn of(term: Term) -> Self {
        Self::Leaf(vec![term])
    }

    fn copy<T: Clone>(entries: &[T]) -> Vec<T> {
        let mut copy = Vec::with_capacity((entries.len() + 2).min(Self::MOST + 1));
        copy.extend_from_slice(entries);
        copy
    }

    pub(super) fn is_empty(&self) -> bool {
        match self {
            Self::Leaf(terms) => terms.is_empty(),
            Self::Inner(children) => children.is_empty(),
        }
    }

    pub(super) fn get(&self, name: Sought<'_>) -> Option<&Term> {
        let mut node = self;
        loop {
            match node {
                Self::Leaf(terms) => {
                    let place = terms.binary_search_by(|term| term.name.cmp(name));
                    return place.ok().map(|place| &terms[place]);
                }
                Self::Inner(children) => node = &children[Self::child(children, name)].node,
            }
        }
    }

    /// The place of the only child that can have `name`.
    fn child(children: &[Child], name: Sought<'_>) -> usize {
        children[1..].partition_point(|child| child.from.cmp(name).is_le())
    }

    /// Add `term` below `root`, which gets one more level if it is full.
    pub(super) fn insert_at_root(root: &mut Arc<Self>, term: Term) {
        if let Some(next) = Arc::make_mut(root).insert(term) {
            let first = Child {
                from: next.from.clone(),
                node: Arc::clone(root),
            };
            *root = Arc::new(Self::Inner(vec![first, next]));
        }
    }

    /// Add `term`. A node that is full gives its last entries to a new one,
    /// which belongs behind it.
    fn insert(&mut self, term: Term) -> Option<Child> {
        match self {
            Self::Leaf(terms) => {
                let place =
                    terms.partition_point(|other| other.name.cmp(term.name.sought()).is_lt());
                terms.insert(place, term);
                let rest = Self::split(terms, place)?;
                Some(Child {
                    from: rest[0].name.clone(),
                    node: Arc::new(Self::Leaf(rest)),
                })
            }
            Self::Inner(children) => {
                let place = Self::child(children, term.name.sought());
                let next = Arc::make_mut(&mut children[place].node).insert(term)?;
                children.insert(place + 1, next);
                let rest = Self::split(children, place + 1)?;
                Some(Child {
                    from: rest[0].from.clone(),
                    node: Arc::new(Self::Inner(rest)),
                })
            }
        }
    }

    /// The entries beyond what fits, after one was added at `place`.
    fn split<T>(entries: &mut Vec<T>, place: usize) -> Option<Vec<T>> {
        if entries.len() <= Self::MOST {
            return None;
        }
        // Terms mostly come sorted. Then more follow behind the last one, and
        // nothing comes between those before it.
        let is_last = place == Self::MOST;
        Some(entries.split_off(if is_last { place } else { Self::MOST / 2 }))
    }

    pub(super) fn remove(&mut self, name: Sought<'_>) -> Option<Term> {
        match self {
            Self::Leaf(terms) => {
                let place = terms.binary_search_by(|term| term.name.cmp(name));
                place.ok().map(|place| terms.remove(place))
            }
            Self::Inner(children) => {
                let place = Self::child(children, name);
                let node = Arc::make_mut(&mut children[place].node);
                let term = node.remove(name);
                if node.is_empty() {
                    children.remove(place);
                }
                term
            }
        }
    }

    /// How many nodes there are, and how many of them no other tree shares.
    #[cfg(test)]
    pub(super) fn sizes(self: &Arc<Self>) -> (usize, usize) {
        let own = usize::from(Arc::strong_count(self) == 1);
        let Self::Inner(children) = &**self else {
            return (1, own);
        };
        children.iter().fold((1, own), |(nodes, owned), child| {
            let (more, mine) = child.node.sizes();
            // What is in a shared node is shared too.
            (nodes + more, owned + mine * own)
        })
    }
}

/// The terms of a tree in order.
pub(super) struct Iter<'a> {
    // bounded: one for each level.
    above: Vec<slice::Iter<'a, Child>>,
    leaf: slice::Iter<'a, Term>,
}

impl<'a> Iter<'a> {
    pub(super) fn new(root: Option<&'a Node>) -> Self {
        let mut iter = Self {
            above: Vec::new(),
            leaf: [].iter(),
        };
        if let Some(root) = root {
            iter.enter(root);
        }
        iter
    }

    fn enter(&mut self, node: &'a Node) {
        match node {
            Node::Leaf(terms) => self.leaf = terms.iter(),
            Node::Inner(children) => self.above.push(children.iter()),
        }
    }
}

impl<'a> Iterator for Iter<'a> {
    type Item = &'a Term;

    fn next(&mut self) -> Option<&'a Term> {
        loop {
            if let Some(term) = self.leaf.next() {
                return Some(term);
            }
            match self.above.last_mut()?.next() {
                Some(child) => self.enter(&child.node),
                None => {
                    self.above.pop();
                }
            }
        }
    }
}
