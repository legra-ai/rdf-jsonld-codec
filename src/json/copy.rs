//! Copying values that nest deeper than the stack is long.

use super::children::LEVELS;
use super::object::Iter;
use super::{JsonObject, JsonValue, Key};
use crate::stack::Stack;

/// A container being copied: what is left of the original, and the copy.
enum Copying<'a> {
    Array(std::slice::Iter<'a, JsonValue>, Vec<JsonValue>),
    Object(Iter<'a>, Vec<(Key, JsonValue)>),
}

/// The next step of a copy.
enum Next<'a> {
    Child(&'a JsonValue),
    Done(JsonValue),
}

impl<'a> Copying<'a> {
    /// Begin the copy of a container that has to be copied child by child.
    fn begin(original: &'a JsonValue) -> Option<Self> {
        match original {
            JsonValue::Array(items) => {
                Some(Self::Array(items.iter(), Vec::with_capacity(items.len())))
            }
            JsonValue::Object(members) if !members.is_shared() => Some(Self::Object(
                members.iter(),
                Vec::with_capacity(members.len()),
            )),
            _ => None,
        }
    }

    #[inline]
    fn next(&mut self) -> Next<'a> {
        match self {
            Self::Array(items, copies) => match items.next() {
                Some(item) => Next::Child(item),
                None => Next::Done(JsonValue::array(std::mem::take(copies))),
            },
            Self::Object(members, copies) => match members.next() {
                Some((key, value)) => {
                    copies.push((key.clone(), JsonValue::Null));
                    Next::Child(value)
                }
                None => {
                    let copies = std::mem::take(copies);
                    Next::Done(JsonValue::Object(JsonObject::from_sorted(copies)))
                }
            },
        }
    }

    /// Put the copy of the last child in its place.
    #[inline]
    fn put(&mut self, copy: JsonValue) {
        match self {
            Self::Array(_, copies) => copies.push(copy),
            Self::Object(_, copies) => {
                if let Some((_, slot)) = copies.last_mut() {
                    *slot = copy;
                }
            }
        }
    }
}

impl JsonValue {
    /// Copy a value that is not a container, or a shared one.
    #[inline]
    fn copy_shallow(&self) -> Option<Self> {
        Some(match self {
            Self::Null => Self::Null,
            Self::Boolean(value) => Self::Boolean(*value),
            Self::Number(value) => Self::Number(*value),
            Self::Integer(digits) => Self::Integer(digits.clone()),
            Self::String(text) => Self::String(text.clone()),
            Self::Shared(text) => Self::Shared(text.clone()),
            Self::Object(members) if members.is_shared() => Self::Object(members.clone()),
            Self::Array(_) | Self::Object(_) => return None,
        })
    }

    fn copy_children(&self) -> Self {
        // bounded: by the depth limit of the lexer.
        let mut open = Vec::with_capacity(LEVELS);
        open.extend(Copying::begin(self));
        while let Some(parent) = open.last_mut() {
            match parent.next() {
                Next::Child(child) => match child.copy_shallow() {
                    Some(copy) => parent.put(copy),
                    None => open.extend(Copying::begin(child)),
                },
                Next::Done(copy) => {
                    open.pop();
                    match open.last_mut() {
                        Some(parent) => parent.put(copy),
                        None => return copy,
                    }
                }
            }
        }
        Self::Null
    }
}

impl Clone for JsonValue {
    #[inline]
    fn clone(&self) -> Self {
        match self {
            // Quicker, while there is stack for the levels below.
            Self::Array(items) if !Stack::is_low() => Self::Array(items.clone()),
            Self::Object(members) if !Stack::is_low() => Self::Object(members.clone()),
            _ => self.copy_shallow().unwrap_or_else(|| self.copy_children()),
        }
    }
}
