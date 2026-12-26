//! Walks over nested values that need no stack for each level.

use super::object::Iter;
use super::{JsonValue, Key};

/// Levels that a walk has room for from the start. Most values have fewer.
pub(super) const LEVELS: usize = 8;

/// The children of one container in order, with their member names.
pub(super) enum Children<'a> {
    Items(std::slice::Iter<'a, JsonValue>),
    Members(Iter<'a>),
}

impl<'a> Iterator for Children<'a> {
    type Item = (Option<&'a Key>, &'a JsonValue);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Items(items) => items.next().map(|item| (None, item)),
            Self::Members(members) => members.next().map(|(key, value)| (Some(key), value)),
        }
    }
}

/// A value and all that nests in it, each container before its children.
pub(crate) struct Descendants<'a> {
    root: Option<&'a JsonValue>,
    // bounded: by the depth limit of the lexer.
    open: Vec<Children<'a>>,
}

impl<'a> Iterator for Descendants<'a> {
    type Item = (Option<&'a Key>, &'a JsonValue);

    fn next(&mut self) -> Option<Self::Item> {
        let found = match self.root.take() {
            Some(root) => (None, root),
            None => loop {
                match self.open.last_mut()?.next() {
                    Some(child) => break child,
                    None => self.open.pop(),
                };
            },
        };
        self.open.extend(found.1.children());
        Some(found)
    }
}

impl JsonValue {
    /// The children of a container; `None` for any other value.
    pub(super) fn children(&self) -> Option<Children<'_>> {
        match self {
            Self::Array(items) => Some(Children::Items(items.iter())),
            Self::Object(members) => Some(Children::Members(members.iter())),
            _ => None,
        }
    }

    pub(crate) fn descendants(&self) -> Descendants<'_> {
        Descendants {
            root: Some(self),
            open: Vec::with_capacity(LEVELS),
        }
    }

    /// Whether both are equal, or `None` for two containers whose children
    /// have to be compared.
    #[inline]
    fn same_shallow(&self, other: &Self) -> Option<bool> {
        match (self, other) {
            (Self::Null, Self::Null) => Some(true),
            (Self::Boolean(left), Self::Boolean(right)) => Some(left == right),
            (Self::Number(left), Self::Number(right)) => Some(left == right),
            (Self::Integer(left), Self::Integer(right))
            | (Self::String(left), Self::String(right)) => Some(left == right),
            (Self::String(_) | Self::Shared(_), Self::String(_) | Self::Shared(_)) => {
                Some(self.as_str() == other.as_str())
            }
            (Self::Array(left), Self::Array(right)) => (left.len() != right.len()).then_some(false),
            (Self::Object(left), Self::Object(right)) if left.is_same(right) => Some(true),
            (Self::Object(left), Self::Object(right)) => {
                (left.len() != right.len()).then_some(false)
            }
            _ => Some(false),
        }
    }

    /// Whether the children of two containers of the same kind are equal.
    fn same_children(&self, other: &Self) -> bool {
        // bounded: by the depth limit of the lexer.
        let mut open = Vec::with_capacity(LEVELS);
        open.extend(self.children().zip(other.children()));
        while let Some((left, right)) = open.last_mut() {
            match (left.next(), right.next()) {
                (None, None) => {
                    open.pop();
                }
                (Some((left_key, left)), Some((right_key, right))) if left_key == right_key => {
                    match left.same_shallow(right) {
                        Some(true) => {}
                        Some(false) => return false,
                        None => open.extend(left.children().zip(right.children())),
                    }
                }
                _ => return false,
            }
        }
        true
    }
}

impl PartialEq for JsonValue {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.same_shallow(other)
            .unwrap_or_else(|| self.same_children(other))
    }
}
