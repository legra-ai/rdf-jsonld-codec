//! What the members of an object take of memory, before they take it.

use std::collections::btree_map::Entry;

use super::object::{LINEAR, Member, Members, SMALL};
use super::{JsonObject, JsonValue, Key};
use crate::jcs::JsonLiteralForm;
use crate::memory::ItemMemory;
use crate::reader::ResourceLimit;

/// A node of a B-tree in the standard library: eleven members, a parent and two
/// lengths.
const LEAF: usize = 11 * size_of::<Member>() + 2 * size_of::<usize>();

/// An inner node has twelve children too.
const INNER: usize = LEAF + 12 * size_of::<usize>();

/// The most that one member of a B-tree takes. A node other than the root has at
/// least five, and leaves one to an inner node.
const TREE_MEMBER: usize = LEAF.div_ceil(6) + INNER.div_ceil(36);

/// The most elements that a stable sort takes a second place for. It is half
/// of a longer list.
const SORTED_WHOLE: usize = 8_000_000 / size_of::<Member>();

/// The most elements that are sorted in place.
const SORTED_IN_PLACE: usize = 20;

impl JsonObject {
    /// What an object takes besides its members when it is shared.
    pub(super) const SHARED_BYTES: usize = size_of::<[usize; 2]>() + size_of::<Members>();

    /// The members of an object that has `count` of them.
    pub(crate) const fn list_bytes(count: usize) -> usize {
        count * size_of::<Member>()
    }

    /// What a B-tree of `count` members in order takes: its nodes are full.
    const fn tree_bytes(count: usize) -> usize {
        let leaves = count / 12 + 2;
        leaves * LEAF + (leaves / 6 + 1) * INNER
    }

    /// What a B-tree of `count` members in any order takes.
    const fn grown_tree_bytes(count: usize) -> usize {
        count * TREE_MEMBER + LEAF + INNER
    }

    /// What the places of the members take, or a little less.
    pub(crate) fn place_bytes(&mut self) -> usize {
        match self.members_mut() {
            Members::Small(members) => Self::list_bytes(members.capacity()),
            Members::Large(members) => Self::tree_bytes(members.len()),
        }
    }

    /// What the places of the members take, also of shared ones.
    fn retained_bytes(&self) -> usize {
        let places = if self.len() > SMALL {
            Self::tree_bytes(self.len())
        } else {
            Self::list_bytes(self.len())
        };
        places + usize::from(self.is_shared()) * Self::SHARED_BYTES
    }

    /// Hold the members of an object that [`Self::from_members`] will make of a
    /// list with `count` of them, which is held already.
    pub(crate) fn hold_members(count: usize, memory: &ItemMemory) -> Result<(), ResourceLimit> {
        if count > SORTED_IN_PLACE {
            let sorting = Self::list_bytes(count.min(SORTED_WHOLE).max(count.div_ceil(2)));
            memory.hold(sorting)?;
            memory.release(sorting);
        }
        if count > SMALL {
            memory.hold(Self::tree_bytes(count))?;
            memory.release(Self::list_bytes(count));
        }
        Ok(())
    }

    /// An empty object with room for `count` members, or for as many as it keeps
    /// in a list.
    pub(crate) fn with_room(count: usize, memory: &ItemMemory) -> Result<Self, ResourceLimit> {
        let count = count.min(SMALL);
        memory.hold(Self::list_bytes(count))?;
        Ok(Self::with_capacity(count))
    }

    /// An object of a few members.
    pub(crate) fn of<const N: usize>(
        members: [Member; N],
        memory: &ItemMemory,
    ) -> Result<Self, ResourceLimit> {
        const { assert!(N <= LINEAR) };
        memory.hold(Self::list_bytes(N))?;
        Ok(Self::from(members))
    }

    /// The value of `key`. If there is none its place is held, and `default` makes
    /// one.
    pub(crate) fn held_slot(
        &mut self,
        key: Key,
        memory: &ItemMemory,
        default: impl FnOnce() -> Result<JsonValue, ResourceLimit>,
    ) -> Result<&mut JsonValue, ResourceLimit> {
        let members = self.members_mut();
        if let Members::Small(list) = members
            && list.len() == SMALL
            && Self::find(list, &key).is_err()
        {
            memory.hold(Self::grown_tree_bytes(SMALL))?;
            memory.release(Self::list_bytes(list.capacity()));
            *members = Members::Large(std::mem::take(list).into_iter().collect());
        }
        match members {
            Members::Small(list) => {
                let at = match Self::find(list, &key) {
                    Ok(at) => at,
                    Err(at) => {
                        memory.grow(list, 1)?;
                        list.insert(at, (key, default()?));
                        at
                    }
                };
                Ok(&mut list[at].1)
            }
            Members::Large(tree) => match tree.entry(key) {
                Entry::Occupied(entry) => Ok(entry.into_mut()),
                Entry::Vacant(entry) => {
                    memory.hold(TREE_MEMBER)?;
                    Ok(entry.insert(default()?))
                }
            },
        }
    }

    /// Insert `value`, with its place held.
    pub(crate) fn put(
        &mut self,
        key: Key,
        value: JsonValue,
        memory: &ItemMemory,
    ) -> Result<(), ResourceLimit> {
        let mut value = Some(value);
        let slot = self.held_slot(key, memory, || Ok(value.take().unwrap_or(JsonValue::Null)))?;
        if let Some(value) = value {
            *slot = value;
        }
        Ok(())
    }
}

impl JsonValue {
    /// What a copy of this value takes besides itself. It shares the names and
    /// the text that this one shares.
    pub(crate) fn copy_bytes(&self) -> usize {
        self.descendants()
            .map(|(_, value)| match value {
                Self::String(text) | Self::Integer(text) => text.len(),
                Self::Array(items) => items.len() * size_of::<Self>(),
                Self::Object(members) if members.is_shared() => 0,
                Self::Object(members) if members.len() > SMALL => {
                    JsonObject::grown_tree_bytes(members.len())
                }
                Self::Object(members) => JsonObject::list_bytes(members.len()),
                Self::Null | Self::Boolean(_) | Self::Number(_) | Self::Shared(_) => 0,
            })
            .sum()
    }

    /// What this value takes besides itself, with what it shares. A name that
    /// repeats counts each time.
    pub(crate) fn retained_bytes(&self) -> usize {
        self.descendants()
            .map(|(name, value)| {
                name.map_or(0, Key::retained_bytes)
                    + match value {
                        Self::String(text) | Self::Integer(text) => text.len(),
                        Self::Shared(text) => text.retained_bytes(),
                        Self::Array(items) => items.len() * size_of::<Self>(),
                        Self::Object(members) => members.retained_bytes(),
                        Self::Null | Self::Boolean(_) | Self::Number(_) => 0,
                    }
            })
            .sum()
    }

    /// A copy of this value, held.
    pub(crate) fn held_copy(&self, memory: &ItemMemory) -> Result<Self, ResourceLimit> {
        let bytes = match self {
            // Nearly all are.
            Self::String(text) => text.len(),
            Self::Array(_) | Self::Object(_) | Self::Integer(_) => self.copy_bytes(),
            _ => 0,
        };
        memory.hold(bytes)?;
        Ok(self.clone())
    }

    /// An array of one, held.
    pub(crate) fn single(item: Self, memory: &ItemMemory) -> Result<Self, ResourceLimit> {
        memory.hold(size_of::<Self>())?;
        Ok(Self::array(vec![item]))
    }

    /// [`Self::into_shared_text`], held.
    pub(crate) fn into_held_text(self, memory: &ItemMemory) -> Result<Self, ResourceLimit> {
        if let Self::String(text) = &self {
            memory.hold_shared(text.len())?;
        }
        Ok(self.into_shared_text())
    }

    /// The most that writing this value as a JSON literal takes.
    pub(crate) fn literal_bytes(&self, form: JsonLiteralForm) -> usize {
        // The longest double, and what is around a value and its name.
        const NUMBER: usize = 25;
        const AROUND: usize = 6;
        let mut text = 0;
        let mut places = 0;
        for (name, value) in self.descendants() {
            places += match name {
                Some(_) => JsonLiteralForm::MEMBER_PLACES,
                None => JsonLiteralForm::ITEM_PLACES,
            };
            text += AROUND
                + name.map_or(0, |name| Self::escaped_bytes(name))
                + match value {
                    Self::Integer(digits) => digits.len().max(NUMBER),
                    Self::Array(_) | Self::Object(_) => 0,
                    other => other.as_str().map_or(NUMBER, Self::escaped_bytes),
                };
        }
        match form {
            // While a text moves to a place of twice the size it has both.
            JsonLiteralForm::Engine => 3 * text,
            JsonLiteralForm::Jcs => JsonLiteralForm::TEXTS * text + places,
        }
    }

    fn escaped_bytes(text: &str) -> usize {
        text.bytes()
            .map(|byte| match byte {
                0..=0x1f => 6,
                b'"' | b'\\' => 2,
                _ => 1,
            })
            .sum()
    }

    /// [`Self::into_array`], held.
    pub(crate) fn into_items(self, memory: &ItemMemory) -> Result<Vec<Self>, ResourceLimit> {
        if !matches!(self, Self::Array(_)) {
            memory.hold(size_of::<Self>())?;
        }
        Ok(self.into_array())
    }
}
