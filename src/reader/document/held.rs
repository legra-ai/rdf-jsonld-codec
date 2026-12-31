//! What the item that is being read takes, and may take.

use super::super::DecodeError;
use super::super::input::ItemRoom;
use super::Document;

impl Document {
    /// The room of an item that has `taken` bytes of it.
    pub(super) const fn room(&self, taken: usize) -> ItemRoom {
        ItemRoom {
            taken,
            limit: self.limits.max_item_bytes,
            held: self.builder.memory().held(),
            most_held: self.builder.memory().limit(),
        }
    }

    /// The most memory that an item took.
    #[cfg(test)]
    pub(in crate::reader) const fn peak(&self) -> usize {
        self.builder.memory().peak()
    }

    /// Hold `bytes` more for names of the item.
    pub(super) fn hold_names(&self, bytes: usize) -> Result<(), DecodeError> {
        let held = self.builder.memory().hold_names(bytes);
        held.map_err(DecodeError::ResourceLimit)
    }

    /// Hold `bytes` more for the item.
    pub(super) fn hold(&self, bytes: usize) -> Result<(), DecodeError> {
        let held = self.builder.memory().hold(bytes);
        held.map_err(DecodeError::ResourceLimit)
    }
}
