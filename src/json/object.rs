//! JSON objects: a sorted vector while small, a B-tree once large.

use std::collections::BTreeMap;
use std::collections::btree_map;
use std::fmt;

use super::{JsonValue, Key};
use crate::expand::iri::TRIPLE;

/// Most members kept in the sorted vector; a larger object moves to a
/// B-tree so that inserts stay logarithmic.
const SMALL: usize = 32;

/// Most members searched by a linear scan.
const LINEAR: usize = 8;

/// A JSON object with members in UTF-8 key order; a repeated key keeps its
/// last value.
///
/// JSON-LD node and value objects have a handful of members. A sorted
/// vector holds them in one exact allocation, where a B-tree node costs a
/// fixed several hundred bytes even for a one-member value object.
#[derive(Clone, Default)]
pub(crate) struct JsonObject(Repr);

#[derive(Clone)]
enum Repr {
    // bounded: at most SMALL members.
    Small(Vec<(Key, JsonValue)>),
    // bounded: by the item byte limit of the tree it belongs to.
    Large(BTreeMap<Key, JsonValue>),
}

impl Default for Repr {
    fn default() -> Self {
        Self::Small(Vec::new())
    }
}

impl JsonObject {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// An empty object with room for `capacity` members.
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self(Repr::Small(Vec::with_capacity(capacity.min(SMALL))))
    }

    /// An object from members in document order; the last of repeated keys
    /// wins.
    pub(crate) fn from_members(mut members: Vec<(Key, JsonValue)>) -> Self {
        if members.len() > SMALL {
            return Self(Repr::Large(members.into_iter().collect()));
        }
        // A stable sort keeps repeated keys in document order; keep the last.
        members.sort_by(|(left, _), (right, _)| left.cmp(right));
        let mut index = 1;
        while index < members.len() {
            if members[index - 1].0 == members[index].0 {
                members.remove(index - 1);
            } else {
                index += 1;
            }
        }
        Self(Repr::Small(members))
    }

    /// The first name that `members`, in document order, repeat.
    pub(crate) fn repeated(members: &[(Key, JsonValue)]) -> Option<&Key> {
        // bounded: the names of one bounded object.
        let mut names: Vec<&Key> = members.iter().map(|(name, _)| name).collect();
        names.sort_unstable();
        names
            .windows(2)
            .find(|pair| pair[0] == pair[1])
            .map(|pair| pair[0])
    }

    /// The insertion position of `key` among sorted `members`.
    fn find(members: &[(Key, JsonValue)], key: &str) -> Result<usize, usize> {
        members.binary_search_by(|(name, _)| name.as_str().cmp(key))
    }

    /// The position of `key`. Up to a few members, comparing lengths
    /// first skips most byte comparisons that a binary search would make.
    fn position(members: &[(Key, JsonValue)], key: &str) -> Option<usize> {
        if members.len() <= LINEAR {
            members.iter().position(|(name, _)| name.as_str() == key)
        } else {
            Self::find(members, key).ok()
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&JsonValue> {
        match &self.0 {
            Repr::Small(members) => Self::position(members, key).map(|at| &members[at].1),
            Repr::Large(map) => map.get(key),
        }
    }

    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut JsonValue> {
        match &mut self.0 {
            Repr::Small(members) => Self::position(members, key).map(|at| &mut members[at].1),
            Repr::Large(map) => map.get_mut(key),
        }
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Whether this is an expanded value, list or triple term object, which
    /// can be the object of a triple and not its subject.
    pub(crate) fn is_only_object(&self) -> bool {
        ["@value", "@list", TRIPLE]
            .iter()
            .any(|keyword| self.contains_key(keyword))
    }

    pub(crate) fn len(&self) -> usize {
        match &self.0 {
            Repr::Small(members) => members.len(),
            Repr::Large(map) => map.len(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn insert(&mut self, key: Key, value: JsonValue) -> Option<JsonValue> {
        if let Some(slot) = self.get_mut(&key) {
            return Some(std::mem::replace(slot, value));
        }
        self.slot(key, || value);
        None
    }

    pub(crate) fn remove(&mut self, key: &str) -> Option<JsonValue> {
        match &mut self.0 {
            Repr::Small(members) => Self::position(members, key).map(|at| members.remove(at).1),
            Repr::Large(map) => map.remove(key),
        }
    }

    /// The value of `key`, inserting `default()` when absent.
    pub(crate) fn slot(&mut self, key: Key, default: impl FnOnce() -> JsonValue) -> &mut JsonValue {
        if let Repr::Small(members) = &mut self.0
            && members.len() == SMALL
            && Self::find(members, &key).is_err()
        {
            let map = std::mem::take(members).into_iter().collect();
            self.0 = Repr::Large(map);
        }
        match &mut self.0 {
            Repr::Small(members) => {
                let at = match Self::find(members, &key) {
                    Ok(at) => at,
                    Err(at) => {
                        members.insert(at, (key, default()));
                        at
                    }
                };
                &mut members[at].1
            }
            Repr::Large(map) => map.entry(key).or_insert_with(default),
        }
    }

    pub(crate) fn iter(&self) -> Iter<'_> {
        match &self.0 {
            Repr::Small(members) => Iter::Small(members.iter()),
            Repr::Large(map) => Iter::Large(map.iter()),
        }
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &Key> {
        self.iter().map(|(key, _)| key)
    }
}

/// Borrowed members in key order.
pub(crate) enum Iter<'a> {
    Small(std::slice::Iter<'a, (Key, JsonValue)>),
    Large(btree_map::Iter<'a, Key, JsonValue>),
}

impl<'a> Iterator for Iter<'a> {
    type Item = (&'a Key, &'a JsonValue);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Small(members) => members.next().map(|(key, value)| (key, value)),
            Self::Large(members) => members.next(),
        }
    }
}

/// Owned members in key order.
pub(crate) enum IntoIter {
    Small(std::vec::IntoIter<(Key, JsonValue)>),
    Large(btree_map::IntoIter<Key, JsonValue>),
}

impl Iterator for IntoIter {
    type Item = (Key, JsonValue);

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Small(members) => members.next(),
            Self::Large(members) => members.next(),
        }
    }
}

impl DoubleEndedIterator for IntoIter {
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            Self::Small(members) => members.next_back(),
            Self::Large(members) => members.next_back(),
        }
    }
}

impl IntoIterator for JsonObject {
    type Item = (Key, JsonValue);
    type IntoIter = IntoIter;

    fn into_iter(self) -> IntoIter {
        match self.0 {
            Repr::Small(members) => IntoIter::Small(members.into_iter()),
            Repr::Large(map) => IntoIter::Large(map.into_iter()),
        }
    }
}

impl<'a> IntoIterator for &'a JsonObject {
    type Item = (&'a Key, &'a JsonValue);
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Iter<'a> {
        self.iter()
    }
}

impl<const N: usize> From<[(Key, JsonValue); N]> for JsonObject {
    fn from(members: [(Key, JsonValue); N]) -> Self {
        Self::from_members(Vec::from(members))
    }
}

impl PartialEq for JsonObject {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl fmt::Debug for JsonObject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_map().entries(self.iter()).finish()
    }
}
