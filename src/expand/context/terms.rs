//! [`Terms`] — the term definitions of an active context, in label order.

use std::sync::Arc;

use super::term::TermDefinition;
use super::term_name::{Sought, TermName};
use super::tree::{Iter, Node};

/// A term with its definition. A copy shares both.
#[derive(Debug, Clone)]
pub(super) struct Term {
    pub(super) name: TermName,
    pub(super) definition: Arc<TermDefinition>,
}

/// The definitions by term.
///
/// A context inside another one changes a few terms of many. So a copy takes
/// no more than a pointer, and a change to a copy leaves everything shared
/// but the nodes of the tree on the way to the term.
#[derive(Debug, Clone, Default)]
pub(crate) struct Terms {
    root: Option<Arc<Node>>,
    len: usize,
    protected: usize,
}

impl Terms {
    /// About what an entry takes in the nodes of a tree.
    pub(super) const ENTRY: usize = 2 * size_of::<Term>();

    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether a definition is protected.
    pub(crate) const fn has_protected(&self) -> bool {
        self.protected > 0
    }

    /// Whether both are the same tree, or empty.
    pub(super) fn is_same(&self, other: &Self) -> bool {
        match (&self.root, &other.root) {
            (Some(left), Some(right)) => Arc::ptr_eq(left, right),
            (left, right) => left.is_none() && right.is_none(),
        }
    }

    /// Where the tree is, or 0 if it is empty.
    pub(super) fn address(&self) -> usize {
        self.root
            .as_ref()
            .map_or(0, |root| Arc::as_ptr(root).addr())
    }

    pub(crate) fn get(&self, name: &str) -> Option<&TermDefinition> {
        let term = self.root.as_ref()?.get(Sought::new(name))?;
        Some(&term.definition)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &TermDefinition)> {
        Iter::new(self.root.as_deref()).map(|term| (term.name.as_str(), &*term.definition))
    }

    /// Add `term`, whose name must not be there.
    pub(super) fn insert(&mut self, term: Term) {
        self.len += 1;
        self.protected += usize::from(term.definition.protected);
        match &mut self.root {
            Some(root) => Node::insert_at_root(root, term),
            None => self.root = Some(Arc::new(Node::of(term))),
        }
    }

    pub(super) fn remove(&mut self, name: &str) -> Option<Term> {
        // Looking first keeps the tree shared if there is nothing to remove.
        let name = Sought::new(name);
        let root = self.root.as_mut()?;
        root.get(name)?;
        let term = Arc::make_mut(root).remove(name)?;
        if root.is_empty() {
            self.root = None;
        }
        self.len -= 1;
        self.protected -= usize::from(term.definition.protected);
        Some(term)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn term(name: &str, protected: bool) -> Term {
        Term {
            name: TermName::new(name),
            definition: Arc::new(TermDefinition {
                protected,
                iri: Some(name.to_owned().into()),
                ..TermDefinition::default()
            }),
        }
    }

    fn assert_same(terms: &Terms, model: &BTreeMap<String, bool>) {
        assert_eq!(terms.len(), model.len());
        assert_eq!(terms.is_empty(), model.is_empty());
        assert_eq!(terms.has_protected(), model.values().any(|is| *is));
        let listed = terms.iter().map(|(name, term)| (name, term.protected));
        assert!(listed.eq(model.iter().map(|(name, is)| (name.as_str(), *is))));
        for name in model.keys() {
            assert_eq!(terms.get(name).unwrap().iri.as_deref(), Some(&**name));
        }
    }

    /// Changes in any order give what a map gives, and leave copies alone.
    #[test]
    fn changes_as_a_map_does() {
        let mut state = 7_u64;
        let mut random = |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) % below
        };
        for names in [5, 60, 1000] {
            let (mut terms, mut model) = (Terms::default(), BTreeMap::new());
            let mut copies = Vec::new();
            for step in 0..4500 {
                let name = format!("t{}", random(names));
                let protected = random(50) == 0;
                // Grow first, then shrink.
                let adds = if step < 3000 { 3 } else { 1 };
                let found = terms.remove(&name);
                assert_eq!(found.is_some(), model.remove(&name).is_some());
                if random(4) < adds {
                    terms.insert(term(&name, protected));
                    model.insert(name, protected);
                }
                if step % 750 == 0 {
                    copies.push((terms.clone(), model.clone()));
                }
            }
            assert_same(&terms, &model);
            for (terms, model) in &copies {
                assert_same(terms, model);
            }
            for name in model.keys() {
                assert!(terms.remove(name).is_some());
            }
            assert!(terms.is_empty() && terms.root.is_none());
        }
    }

    #[test]
    fn sorted_terms_fill_the_nodes() {
        let mut terms = Terms::default();
        for index in 0..4096 {
            terms.insert(term(&format!("{index:04}"), false));
        }
        let (nodes, _) = terms.root.as_ref().unwrap().sizes();
        assert!(nodes <= 4096 / Node::MOST * 5 / 4, "{nodes}");
    }

    /// A copy with one more term owns the way to it, and the second half of
    /// each full node there.
    #[test]
    fn a_changed_copy_shares_the_rest() {
        let mut terms = Terms::default();
        for index in 0..20_000 {
            terms.insert(term(&format!("{index:05}"), false));
        }
        let mut copy = terms.clone();
        assert!(copy.is_same(&terms));
        assert!(copy.remove("none").is_none());
        assert!(copy.is_same(&terms));
        copy.insert(term("10000a", false));
        assert!(!copy.is_same(&terms));
        let (nodes, owned) = copy.root.as_ref().unwrap().sizes();
        assert!(nodes > 500 && owned <= 8, "{owned} of {nodes}");
    }
}
