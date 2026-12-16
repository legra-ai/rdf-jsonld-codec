//! Typed resource bounds of one JSON-LD read.

use std::num::NonZeroUsize;

/// Resource bounds applied while reading one document.
///
/// Every buffer the reader retains is bounded by one of these values or by
/// the remote context limits of its [`crate::ContextResolver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadLimits {
    pub(crate) max_depth: usize,
    pub(crate) max_value_bytes: usize,
    pub(crate) max_item_bytes: usize,
    pub(crate) max_context_terms: usize,
    pub(crate) max_remote_context_depth: usize,
    pub(crate) max_blank_nodes: usize,
}

impl Default for ReadLimits {
    fn default() -> Self {
        Self {
            max_depth: 256,
            max_value_bytes: 1024 * 1024,
            max_item_bytes: 16 * 1024 * 1024,
            max_context_terms: 4096,
            max_remote_context_depth: 32,
            max_blank_nodes: 1 << 20,
        }
    }
}

impl ReadLimits {
    /// Deepest nesting of JSON arrays and objects.
    #[must_use]
    pub fn with_max_depth(mut self, value: NonZeroUsize) -> Self {
        self.max_depth = value.get();
        self
    }

    /// Largest single JSON token, such as one string, in bytes.
    #[must_use]
    pub fn with_max_value_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_value_bytes = value.get();
        self
    }

    /// Largest retained item. An item is one top-level array element, one
    /// streamed `@graph` member, a context, or a whole top-level object that
    /// cannot stream; it is measured as decoded payload plus 16 bytes per token.
    #[must_use]
    pub fn with_max_item_bytes(mut self, value: NonZeroUsize) -> Self {
        self.max_item_bytes = value.get();
        self
    }

    /// Most term definitions in one active context.
    #[must_use]
    pub fn with_max_context_terms(mut self, value: NonZeroUsize) -> Self {
        self.max_context_terms = value.get();
        self
    }

    /// Deepest chain of remote contexts; beyond it a `context overflow`.
    #[must_use]
    pub fn with_max_remote_context_depth(mut self, value: NonZeroUsize) -> Self {
        self.max_remote_context_depth = value.get();
        self
    }

    /// Most distinct labelled blank nodes in one document.
    #[must_use]
    pub fn with_max_blank_nodes(mut self, value: NonZeroUsize) -> Self {
        self.max_blank_nodes = value.get();
        self
    }

    pub fn max_depth(&self) -> usize {
        self.max_depth
    }

    pub fn max_value_bytes(&self) -> usize {
        self.max_value_bytes
    }

    pub fn max_item_bytes(&self) -> usize {
        self.max_item_bytes
    }

    pub fn max_context_terms(&self) -> usize {
        self.max_context_terms
    }

    pub fn max_remote_context_depth(&self) -> usize {
        self.max_remote_context_depth
    }

    pub fn max_blank_nodes(&self) -> usize {
        self.max_blank_nodes
    }
}
