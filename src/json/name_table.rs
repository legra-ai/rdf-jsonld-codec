//! A bounded table of what is known about the names of a document.

use super::Key;
use crate::budget::Retained;

/// Remembers a value for each of the names a document repeats.
///
/// A name is looked for in at most [`Self::MAX_PROBE`] places, starting at
/// one that its hash selects. The hash has no secret, so a document can
/// choose names that share their places: a name without a free place is not
/// remembered, and costs what a new name costs each time.
#[derive(Debug)]
pub(crate) struct NameTable<V> {
    /// The hash of the entry at each place, or [`FREE`].
    // bounded: at most 2 * MAX_NAMES places, a power of two.
    hashes: Vec<u16>,
    // bounded: as `hashes`.
    entries: Vec<Option<(Key, V)>>,
    len: usize,
    /// Bytes of text the entries hold, as told by the callers.
    text: usize,
}

/// The hash of a place without an entry.
const FREE: u16 = 0;

impl<V> Default for NameTable<V> {
    fn default() -> Self {
        Self {
            hashes: Vec::new(),
            entries: Vec::new(),
            len: 0,
            text: 0,
        }
    }
}

impl<V> NameTable<V> {
    /// Most names; beyond it the table restarts empty.
    const MAX_NAMES: usize = 1024;

    /// Most text; beyond it the table restarts empty, so that it holds no more
    /// than this and the text of one entry. Names of ordinary length do not
    /// reach it.
    const MAX_TEXT: usize = 1024 * 1024;

    /// The most places a name is looked for in. In a table at most half
    /// full, names that were not chosen to collide practically always find
    /// a free place within them.
    const MAX_PROBE: usize = 16;

    /// The fewest places a table with names has.
    const MIN_PLACES: usize = 4;

    /// The FxHash function, whose result is folded so that its low
    /// bits depend on every byte: fast on short names, not collision
    /// resistant. Sixteen bits select a place and tell most names apart.
    fn hash(name: &str) -> u16 {
        const SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;
        let mut hash = 0_u64;
        let mut add = |word: u64| {
            hash = (hash.rotate_left(5) ^ word).wrapping_mul(SEED);
        };
        let (words, rest) = name.as_bytes().as_chunks::<8>();
        for word in words {
            add(u64::from_le_bytes(*word));
        }
        for &byte in rest {
            add(u64::from(byte));
        }
        let folded = u128::from(hash) * u128::from(SEED);
        ((folded >> 64) as u16 ^ folded as u16).max(FREE + 1)
    }

    /// The places for `hash`, in the order they are filled. Smaller tables
    /// than `MAX_PROBE` have a free place, where a search ends.
    fn probe(&self, hash: u16) -> impl Iterator<Item = usize> + use<V> {
        let mask = self.hashes.len().wrapping_sub(1);
        let steps = if self.hashes.is_empty() {
            0
        } else {
            Self::MAX_PROBE
        };
        (0..steps).map(move |step| (hash as usize + step) & mask)
    }

    /// The place of the entry with `hash` whose name `is` the wanted one.
    fn find(&self, hash: u16, mut is: impl FnMut(&Key) -> bool) -> Option<usize> {
        for place in self.probe(hash) {
            let found = self.hashes[place];
            if found == FREE {
                return None;
            }
            if found == hash
                && self.entries[place]
                    .as_ref()
                    .is_some_and(|(name, _)| is(name))
            {
                return Some(place);
            }
        }
        None
    }

    /// The name as remembered and its value.
    pub(crate) fn get(&self, name: &str) -> Option<&(Key, V)> {
        let place = self.find(Self::hash(name), |known| known.as_str() == name)?;
        self.entries[place].as_ref()
    }

    /// The name as remembered, and its value to change.
    pub(crate) fn get_mut(&mut self, name: &str) -> Option<(&Key, &mut V)> {
        let place = self.find(Self::hash(name), |known| known.as_str() == name)?;
        self.entries[place]
            .as_mut()
            .map(|(name, value)| (&*name, value))
    }

    /// The table with `change` applied to each value.
    pub(crate) fn with_values(mut self, change: impl Fn(&mut V)) -> Self {
        for (_, value) in self.entries.iter_mut().flatten() {
            change(value);
        }
        self
    }

    /// Remember `value` for `name`, in place of an earlier value; the entry
    /// holds `text` bytes of text.
    pub(crate) fn insert(&mut self, name: Key, value: V, text: usize) {
        if self.text.saturating_add(text) > Self::MAX_TEXT {
            self.clear();
        }
        let hash = Self::hash(&name);
        if let Some(place) = self.find(hash, |known| *known == name) {
            self.entries[place] = Some((name.unplaced(), value));
            self.text += text;
            return;
        }
        if self.len == Self::MAX_NAMES {
            self.clear();
        }
        if self.len == self.capacity() {
            self.grow();
        }
        let mut place = self.free(hash);
        if place.is_none() && self.len > self.hashes.len() / 2 {
            self.grow();
            place = self.free(hash);
        }
        if let Some(place) = place {
            self.hashes[place] = hash;
            self.entries[place] = Some((name.unplaced(), value));
            self.len += 1;
            self.text += text;
        }
    }

    /// The first free place for `hash`.
    fn free(&self, hash: u16) -> Option<usize> {
        self.probe(hash).find(|&place| self.hashes[place] == FREE)
    }

    /// How many names fit before the table grows: three quarters of its
    /// places.
    fn capacity(&self) -> usize {
        self.hashes.len() / 4 * 3
    }

    #[cold]
    fn grow(&mut self) {
        let places = (2 * self.hashes.len()).max(Self::MIN_PLACES);
        let hashes = std::mem::replace(&mut self.hashes, vec![FREE; places]);
        let entries = std::mem::take(&mut self.entries);
        self.entries.resize_with(places, || None);
        self.len = 0;
        for (hash, entry) in hashes.into_iter().zip(entries) {
            // Names that shared few places may share more in another order.
            if hash != FREE
                && let Some(place) = self.free(hash)
            {
                self.hashes[place] = hash;
                self.entries[place] = entry;
                self.len += 1;
            }
        }
    }

    fn clear(&mut self) {
        self.hashes.fill(FREE);
        self.entries.fill_with(|| None);
        self.len = 0;
        self.text = 0;
    }

    /// The table for another document, or none when it is too large.
    pub(crate) fn recycled(self) -> Self {
        if Retained::allows(self.capacity(), self.text) {
            self
        } else {
            Self::default()
        }
    }
}

#[cfg(test)]
mod tests;
