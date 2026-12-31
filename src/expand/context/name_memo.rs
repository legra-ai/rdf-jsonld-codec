//! Memoized expansion of object member names.

use std::cell::RefCell;
use std::sync::Arc;

use crate::expand::added::AddedText;
use crate::expand::halt::Expanded as Halting;
use crate::json::{Key, NameTable};
use crate::memory::ItemMemory;

/// One remembered expansion: the vocabulary or prefix IRI it used and its
/// result.
struct Expanded {
    /// Shared with the active context.
    head: Arc<str>,
    iri: Key,
    /// Whether this document has used it.
    is_used: bool,
}

/// Remembers what undefined terms and compact IRIs expand to. A document
/// repeats them on every node, so each is built once and then shared.
#[derive(Default)]
pub(crate) struct NameMemo {
    // bounded: by the table.
    names: RefCell<NameTable<Expanded>>,
}

impl NameMemo {
    /// `head` followed by `tail`, shared with earlier expansions of `name`:
    /// the vocabulary and the name, or the IRI and the suffix of a compact one.
    /// `added` counts an expansion that is new. Its memory counts when the
    /// document first uses it, also if an earlier document did.
    pub(super) fn joined(
        &self,
        head: &Arc<str>,
        tail: &str,
        name: &Key,
        added: &AddedText<'_>,
    ) -> Halting<Key> {
        let mut names = self.names.borrow_mut();
        if let Some((_, expanded)) = names.get_mut(name.as_str())
            // The tail is the name or its suffix, which differ in length.
            && expanded.iri.len() == head.len() + tail.len()
            && expanded.head == *head
        {
            if !expanded.is_used {
                added.memory.hold(ItemMemory::shared(expanded.iri.len()))?;
                expanded.is_used = true;
            }
            return Ok(expanded.iri.clone());
        }
        let joined = added.joined(head, tail, name)?;
        added.memory.hold_shared(joined.len())?;
        let iri = Key::from(joined);
        names.insert(
            name.clone(),
            Expanded {
                head: Arc::clone(head),
                iri: iri.clone(),
                is_used: true,
            },
            // The name, the vocabulary or prefix IRI and the result.
            2 * iri.len(),
        );
        Ok(iri)
    }

    /// The expansions for another document, or none when they are too
    /// many. Each has the vocabulary or prefix IRI it is valid for.
    pub(crate) fn recycled(self) -> Self {
        Self {
            names: RefCell::new(self.names.into_inner().recycled().with_values(|value| {
                value.is_used = false;
            })),
        }
    }
}
