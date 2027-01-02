//! JSON objects: a sorted vector while small, a B-tree once large.

use std::collections::BTreeMap;
use std::collections::btree_map;
use std::sync::Arc;

use super::release::Release;
use super::{JsonValue, Key};
use crate::expand::iri::TRIPLE;

/// Most members kept in the sorted vector; a larger object moves to a
/// B-tree so that inserts stay logarithmic.
pub(super) const SMALL: usize = 32;

/// Most members searched by a linear scan.
pub(super) const LINEAR: usize = 8;

/// A member of an object.
pub(super) type Member = (Key, JsonValue);

/// A JSON object with members in UTF-8 key order; a repeated key keeps its
/// last value.
///
/// JSON-LD node and value objects have a handful of members. A sorted
/// vector holds them in one exact allocation, where a B-tree node costs a
/// fixed several hundred bytes even for a one-member value object.
///
/// An object can be shared: copying it then takes a reference count, however
/// deep it nests. The first change to a copy gives it members of its own.
#[derive(Clone, Default)]
pub(crate) struct JsonObject(Repr);

#[derive(Clone)]
enum Repr {
    Own(Members),
    Shared(Arc<Members>),
}

impl Default for Repr {
    fn default() -> Self {
        Self::Own(Members::default())
    }
}

#[derive(Clone)]
pub(super) enum Members {
    // bounded: at most SMALL members.
    Small(Vec<Member>),
    // bounded: by the item byte limit of the tree it belongs to.
    Large(BTreeMap<Key, JsonValue>),
}

impl Default for Members {
    fn default() -> Self {
        Self::Small(Vec::new())
    }
}

impl JsonObject {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    const fn own(members: Members) -> Self {
        Self(Repr::Own(members))
    }

    /// An empty object with room for `capacity` members.
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self::own(Members::Small(Vec::with_capacity(capacity.min(SMALL))))
    }

    /// An object from members in document order; the last of repeated keys
    /// wins.
    pub(crate) fn from_members(members: Vec<(Key, JsonValue)>) -> Self {
        Self::from_members_telling(members, |_| {})
    }

    /// As [`Self::from_members`]; `lost` gets the name of each member that a
    /// later one takes the place of. Nobody pays for that in an object without
    /// repeats: the members are sorted and compared anyway.
    pub(crate) fn from_members_telling(
        mut members: Vec<(Key, JsonValue)>,
        mut lost: impl FnMut(&Key),
    ) -> Self {
        // A stable sort keeps repeated keys in document order; keep the last.
        members.sort_by(|(left, _), (right, _)| left.cmp(right));
        members.dedup_by(|later, kept| {
            let repeats = later.0 == kept.0;
            if repeats {
                lost(&kept.0);
                std::mem::swap(later, kept);
            }
            repeats
        });
        Self::from_sorted(members)
    }

    /// An object from members that are in key order and have no repeats.
    pub(super) fn from_sorted(members: Vec<(Key, JsonValue)>) -> Self {
        Self::own(if members.len() > SMALL {
            Members::Large(members.into_iter().collect())
        } else {
            Members::Small(members)
        })
    }

    /// This object, made cheap to copy.
    pub(super) fn into_shared(mut self) -> Self {
        Self(match std::mem::take(&mut self.0) {
            Repr::Own(members) => Repr::Shared(Arc::new(members)),
            shared => shared,
        })
    }

    pub(super) fn is_shared(&self) -> bool {
        matches!(self.0, Repr::Shared(_))
    }

    /// Whether both share their members.
    pub(super) fn is_same(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::Shared(left), Repr::Shared(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }

    /// Move what nests in this object to `release`, and drop the rest.
    pub(super) fn detach(&mut self, release: &mut Release) {
        let members = match std::mem::take(&mut self.0) {
            Repr::Own(members) => members,
            // Another object that shares them drops them.
            Repr::Shared(members) => match Arc::into_inner(members) {
                Some(members) => members,
                None => return,
            },
        };
        match members {
            Members::Small(mut list) => release.detach(list.iter_mut().map(|(_, value)| value)),
            Members::Large(mut map) => release.detach(map.values_mut()),
        }
    }

    #[inline]
    fn members(&self) -> &Members {
        match &self.0 {
            Repr::Own(members) => members,
            Repr::Shared(members) => members,
        }
    }

    /// The members, which this object then no longer shares.
    #[inline]
    pub(super) fn members_mut(&mut self) -> &mut Members {
        if let Repr::Shared(members) = &mut self.0 {
            let own = std::mem::take(Arc::make_mut(members));
            self.0 = Repr::Own(own);
        }
        match &mut self.0 {
            Repr::Own(members) => members,
            Repr::Shared(_) => unreachable!("the members were just made its own"),
        }
    }

    /// The insertion position of `key` among sorted `members`.
    pub(super) fn find(members: &[(Key, JsonValue)], key: &str) -> Result<usize, usize> {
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
        match self.members() {
            Members::Small(members) => Self::position(members, key).map(|at| &members[at].1),
            Members::Large(map) => map.get(key),
        }
    }

    /// `key` as this object has it, with its place in the document.
    pub(crate) fn name(&self, key: &str) -> Option<&Key> {
        match self.members() {
            Members::Small(members) => Self::position(members, key).map(|at| &members[at].0),
            Members::Large(map) => map.get_key_value(key).map(|(name, _)| name),
        }
    }

    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut JsonValue> {
        match self.members_mut() {
            Members::Small(members) => Self::position(members, key).map(|at| &mut members[at].1),
            Members::Large(map) => map.get_mut(key),
        }
    }

    /// Take the value of `key`, which leaves null in its place.
    pub(crate) fn take(&mut self, key: &str) -> Option<JsonValue> {
        let value = self.get_mut(key)?;
        Some(std::mem::replace(value, JsonValue::Null))
    }

    /// The last name in the order of names.
    #[inline]
    pub(crate) fn last_name(&self) -> Option<&str> {
        match self.members() {
            Members::Small(members) => members.last().map(|(name, _)| name.as_str()),
            Members::Large(map) => map.last_key_value().map(|(name, _)| name.as_str()),
        }
    }

    pub(crate) fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// Whether this is an expanded node object with only an identifier.
    pub(crate) fn is_reference(&self) -> bool {
        self.len() == 1 && self.contains_key("@id")
    }

    /// Whether this is an expanded value, list or triple term object, which
    /// can be the object of a triple and not its subject.
    pub(super) fn is_only_object(&self) -> bool {
        ["@value", "@list", TRIPLE]
            .iter()
            .any(|keyword| self.contains_key(keyword))
    }

    #[inline]
    pub(crate) fn len(&self) -> usize {
        match self.members() {
            Members::Small(members) => members.len(),
            Members::Large(map) => map.len(),
        }
    }

    #[inline]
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
        match self.members_mut() {
            Members::Small(members) => Self::position(members, key).map(|at| members.remove(at).1),
            Members::Large(map) => map.remove(key),
        }
    }

    /// The value of `key`, inserting `default()` when absent.
    pub(crate) fn slot(&mut self, key: Key, default: impl FnOnce() -> JsonValue) -> &mut JsonValue {
        if let Members::Small(members) = self.members_mut()
            && members.len() == SMALL
            && Self::find(members, &key).is_err()
        {
            let map = std::mem::take(members).into_iter().collect();
            self.0 = Repr::Own(Members::Large(map));
        }
        match self.members_mut() {
            Members::Small(members) => {
                let at = match Self::find(members, &key) {
                    Ok(at) => at,
                    Err(at) => {
                        members.insert(at, (key, default()));
                        at
                    }
                };
                &mut members[at].1
            }
            Members::Large(map) => map.entry(key).or_insert_with(default),
        }
    }

    #[inline]
    pub(crate) fn iter(&self) -> Iter<'_> {
        match self.members() {
            Members::Small(members) => Iter::Small(members.iter()),
            Members::Large(map) => Iter::Large(map.iter()),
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

    fn into_iter(mut self) -> IntoIter {
        let members = match std::mem::take(&mut self.0) {
            Repr::Own(members) => members,
            Repr::Shared(members) => Arc::unwrap_or_clone(members),
        };
        match members {
            Members::Small(members) => IntoIter::Small(members.into_iter()),
            Members::Large(map) => IntoIter::Large(map.into_iter()),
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

impl Drop for JsonObject {
    #[inline]
    fn drop(&mut self) {
        if self.iter().any(|(_, value)| value.is_container()) {
            Release::if_due(|release| self.detach(release));
        }
    }
}
