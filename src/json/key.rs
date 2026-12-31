//! Object member names that are cheap to clone and free for keywords.

use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::num::NonZeroU64;
use std::ops::Deref;
use std::sync::Arc;

use rdf_structural_model::DocumentPosition;

use crate::expand::iri::KEYWORDS;
use crate::memory::ItemMemory;

/// An object member name. Expansion writes keyword members such as `@id`
/// and `@value` on every node and value object; those borrow a static name.
/// Other names share one allocation, so a repeated key or expanded IRI is
/// cloned by reference count.
///
/// A name can also tell where the document wrote it. The place is in the key,
/// so that it takes no more memory than a key without one. Only the first key
/// of a name takes an allocation for it.
#[derive(Clone)]
pub(crate) struct Key(Repr);

#[derive(Clone)]
enum Repr {
    Static(&'static str),
    Shared(Arc<str>),
    /// One of [`KEYWORDS`], written at a place.
    PlacedKeyword(&'static &'static str, Place),
    /// Another name, written at a place.
    Placed(ThinName, Place),
}

/// A shared name behind one pointer, where an `Arc<str>` has a length too.
pub(super) type ThinName = Arc<Arc<str>>;

/// A [`DocumentPosition`] in 15 bytes, which leaves one byte of a key to tell
/// its variants apart.
#[derive(Clone, Copy)]
struct Place {
    byte_offset: [u8; 8],
    line: [u8; 6],
    /// Whether the allocation of the name was made for this key.
    is_first: bool,
}

impl Place {
    /// `None` for a line from 2^48 on, which has no room here: a name then has
    /// no place, and never a wrong one. Any byte offset has room.
    fn new(position: DocumentPosition) -> Option<Self> {
        let [line @ .., 0, 0] = position.line().get().to_le_bytes() else {
            return None;
        };
        Some(Self {
            byte_offset: position.byte_offset().to_le_bytes(),
            line,
            is_first: false,
        })
    }

    const fn first(mut self) -> Self {
        self.is_first = true;
        self
    }

    fn position(self) -> DocumentPosition {
        let [a, b, c, d, e, f] = self.line;
        let line = u64::from_le_bytes([a, b, c, d, e, f, 0, 0]);
        DocumentPosition::new(
            u64::from_le_bytes(self.byte_offset),
            NonZeroU64::new(line).unwrap_or(NonZeroU64::MIN),
        )
    }
}

impl Key {
    /// A member name, borrowing the static name when it is a keyword.
    pub(crate) fn new(name: &str) -> Self {
        Self::keyword(name).unwrap_or_else(|| Self(Repr::Shared(Arc::from(name))))
    }

    /// The static key for a JSON-LD keyword.
    pub(crate) fn keyword(name: &str) -> Option<Self> {
        Self::find_keyword(name).map(|keyword| Self(Repr::Static(keyword)))
    }

    fn find_keyword(name: &str) -> Option<&'static &'static str> {
        if !name.starts_with('@') {
            return None;
        }
        KEYWORDS.iter().find(|keyword| **keyword == name)
    }

    /// The most that this name takes besides the key.
    pub(super) fn retained_bytes(&self) -> usize {
        match &self.0 {
            Repr::Static(_) | Repr::PlacedKeyword(..) => 0,
            Repr::Shared(name) => ItemMemory::shared(name.len()),
            Repr::Placed(name, _) => {
                ItemMemory::shared(name.len()) + ItemMemory::shared(size_of::<Arc<str>>())
            }
        }
    }

    /// This name, written at `place`. A name that is neither a keyword nor
    /// placed before takes an allocation; [`Self::thin_at`] takes none.
    pub(crate) fn placed(self, place: DocumentPosition) -> Self {
        let Some(place) = Place::new(place) else {
            return self.unplaced();
        };
        Self(match self.0 {
            Repr::Static(name) => match Self::find_keyword(name) {
                Some(keyword) => Repr::PlacedKeyword(keyword, place),
                None => Repr::Placed(Arc::new(Arc::from(name)), place.first()),
            },
            Repr::Shared(name) => Repr::Placed(Arc::new(name), place.first()),
            Repr::PlacedKeyword(keyword, _) => Repr::PlacedKeyword(keyword, place),
            Repr::Placed(name, _) => Repr::Placed(name, place),
        })
    }

    /// `name`, which is not a keyword, written at `place`.
    pub(super) fn thin_at(name: &ThinName, place: DocumentPosition) -> Self {
        Self(match Place::new(place) {
            Some(place) => Repr::Placed(Arc::clone(name), place),
            None => Repr::Shared(Arc::clone(name)),
        })
    }

    /// What keys of this name at other places can share.
    pub(super) fn thin(&self) -> Option<&ThinName> {
        match &self.0 {
            Repr::Placed(name, _) => Some(name),
            Repr::Static(_) | Repr::Shared(_) | Repr::PlacedKeyword(..) => None,
        }
    }

    /// What this key takes of memory for its place besides itself.
    pub(crate) fn place_bytes(&self) -> usize {
        match &self.0 {
            // The two counts of an `Arc`, and what it holds.
            Repr::Placed(_, place) if place.is_first => {
                size_of::<[usize; 2]>() + size_of::<Arc<str>>()
            }
            _ => 0,
        }
    }

    /// This name in the place of `other`, if that has one.
    pub(crate) fn in_place_of(self, other: &Self) -> Self {
        match other.place() {
            Some(place) => self.placed(place),
            None => self,
        }
    }

    /// The name alone.
    pub(crate) fn unplaced(self) -> Self {
        match self.0 {
            Repr::PlacedKeyword(keyword, _) => Self(Repr::Static(keyword)),
            Repr::Placed(name, _) => Self(Repr::Shared(Arc::unwrap_or_clone(name))),
            Repr::Static(_) | Repr::Shared(_) => self,
        }
    }

    /// Where the document wrote this name, if it was kept.
    pub(crate) fn place(&self) -> Option<DocumentPosition> {
        match &self.0 {
            Repr::PlacedKeyword(_, place) | Repr::Placed(_, place) => Some(place.position()),
            Repr::Static(_) | Repr::Shared(_) => None,
        }
    }

    /// The allocation of a name that has one to itself.
    pub(crate) fn shared(&self) -> Option<&Arc<str>> {
        match &self.0 {
            Repr::Shared(name) => Some(name),
            Repr::Placed(name, _) => Some(name),
            Repr::Static(_) | Repr::PlacedKeyword(..) => None,
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        match &self.0 {
            Repr::Static(name) => name,
            Repr::Shared(name) => name,
            Repr::PlacedKeyword(name, _) => name,
            Repr::Placed(name, _) => Self::text_of(name),
        }
    }

    /// Apart, so that [`Self::as_str`] stays small enough for its many callers.
    #[inline(never)]
    fn text_of(name: &ThinName) -> &str {
        name
    }
}

impl Deref for Key {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for Key {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Key {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl From<&'static str> for Key {
    fn from(name: &'static str) -> Self {
        Self(Repr::Static(name))
    }
}

impl From<String> for Key {
    fn from(name: String) -> Self {
        Self::keyword(&name).unwrap_or_else(|| Self(Repr::Shared(Arc::from(name))))
    }
}

impl From<Arc<str>> for Key {
    fn from(name: Arc<str>) -> Self {
        Self(Repr::Shared(name))
    }
}

impl From<Key> for String {
    fn from(key: Key) -> Self {
        key.as_str().to_owned()
    }
}

impl From<&Key> for String {
    fn from(key: &Key) -> Self {
        key.as_str().to_owned()
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Key {}

impl PartialOrd for Key {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Key {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl PartialEq<str> for Key {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Key {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), formatter)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests;
