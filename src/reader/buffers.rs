//! The allocations one reader hands to the next.

use crate::expand::context::{ContextMemo, NameMemo};
use crate::json::{LexerBuffers, TreeScratch};
use crate::rdf::{IdentityTables, WalkerBuffers};

/// The buffers of a finished, failed or abandoned reader, for reading
/// another document with [`JsonLdReader::with_buffers`].
///
/// Reading many small documents this way allocates the working buffers
/// once and builds the names and the context the documents share once. No
/// state of the previous document remains: its active context, base,
/// language, loaded remote contexts, blank node labels and counters are
/// dropped when the buffers are taken. What is kept depends on its inputs
/// alone: the text of member names, names joined to the vocabulary they
/// were joined to, validated predicate IRIs, and the result of the last
/// context, reused only for an identical context that refers to neither a
/// base IRI nor another document.
///
/// The buffers hold neither a source nor a resolver. They retain at most
/// the memory budget of the reader they came from, and about 80 KiB when
/// every name table is full; ordinary documents leave a few KiB.
///
/// [`JsonLdReader::with_buffers`]: crate::JsonLdReader::with_buffers
#[derive(Default)]
pub struct ReaderBuffers {
    pub(super) lexer: LexerBuffers,
    pub(super) tree: TreeScratch,
    pub(super) contexts: ContextMemo,
    pub(super) names: NameMemo,
    pub(super) identities: IdentityTables,
    pub(super) walker: WalkerBuffers,
}

impl ReaderBuffers {
    /// Buffers that no reader has used yet. They hold no memory.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for ReaderBuffers {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ReaderBuffers")
            .finish_non_exhaustive()
    }
}
