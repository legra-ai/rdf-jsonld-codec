//! Object member names that are cheap to clone and free for keywords.

use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::Arc;

use rdf_structural_model::DocumentPosition;

use crate::expand::iri::KEYWORDS;

/// An object member name. Expansion writes keyword members such as `@id`
/// and `@value` on every node and value object; those borrow a static name.
/// Other names share one allocation, so a repeated key or expanded IRI is
/// cloned by reference count.
///
/// A name can also tell where the document wrote it. That takes an
/// allocation for each name, so it is for a reader that reports members.
#[derive(Clone)]
pub(crate) struct Key(Repr);

#[derive(Clone)]
enum Repr {
    Static(&'static str),
    Shared(Arc<str>),
    Placed(Arc<Placed>),
}

/// A name and where it is in the document.
struct Placed {
    /// Not itself placed.
    name: Key,
    place: DocumentPosition,
}

impl Key {
    /// A member name, borrowing the static name when it is a keyword.
    pub(crate) fn new(name: &str) -> Self {
        Self::keyword(name).unwrap_or_else(|| Self(Repr::Shared(Arc::from(name))))
    }

    /// The static key for a JSON-LD keyword.
    pub(crate) fn keyword(name: &str) -> Option<Self> {
        if !name.starts_with('@') {
            return None;
        }
        KEYWORDS
            .iter()
            .find(|keyword| **keyword == name)
            .map(|keyword| Self(Repr::Static(keyword)))
    }

    /// This name, written at `place`.
    pub(crate) fn placed(self, place: DocumentPosition) -> Self {
        Self(Repr::Placed(Arc::new(Placed {
            name: self.unplaced(),
            place,
        })))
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
            Repr::Placed(placed) => placed.name.clone(),
            _ => self,
        }
    }

    /// Where the document wrote this name, if the reader keeps that.
    pub(crate) fn place(&self) -> Option<DocumentPosition> {
        match &self.0 {
            Repr::Placed(placed) => Some(placed.place),
            Repr::Static(_) | Repr::Shared(_) => None,
        }
    }

    /// The allocation of a name that has one to itself.
    pub(crate) fn shared(&self) -> Option<&Arc<str>> {
        match &self.0 {
            Repr::Shared(name) => Some(name),
            Repr::Static(_) | Repr::Placed(_) => None,
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        match &self.0 {
            Repr::Static(name) => name,
            Repr::Shared(name) => name,
            Repr::Placed(placed) => placed.name.as_str(),
        }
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
