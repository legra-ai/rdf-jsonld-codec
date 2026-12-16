use std::num::NonZeroUsize;

/// Per-document bounds on remote context loading.
///
/// Every load request counts, including shared-cache hits, because the
/// expansion engine retains each distinct context for the rest of the
/// document. The retained context state of one document is therefore at
/// most `max_loads_per_document` times `max_context_bytes` of source JSON.
/// Context nesting is also limited by the expansion engine to eight active
/// remote contexts and reported as a `context overflow` syntax error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextLimits {
    max_context_bytes: NonZeroUsize,
    max_loads_per_document: NonZeroUsize,
}

impl ContextLimits {
    pub fn new(max_context_bytes: NonZeroUsize, max_loads_per_document: NonZeroUsize) -> Self {
        Self {
            max_context_bytes,
            max_loads_per_document,
        }
    }

    /// Largest accepted response body. Reading stops one byte past the cap.
    pub fn max_context_bytes(&self) -> NonZeroUsize {
        self.max_context_bytes
    }

    /// Largest number of context requests a single document may issue.
    pub fn max_loads_per_document(&self) -> NonZeroUsize {
        self.max_loads_per_document
    }
}

/// Aggregate bounds on the context cache shared by readers of one resolver.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContextCacheLimits {
    max_entries: NonZeroUsize,
    max_bytes: NonZeroUsize,
}

impl ContextCacheLimits {
    pub fn new(max_entries: NonZeroUsize, max_bytes: NonZeroUsize) -> Self {
        Self {
            max_entries,
            max_bytes,
        }
    }

    pub fn max_entries(&self) -> NonZeroUsize {
        self.max_entries
    }

    /// Sum of cached response bodies and their request and final IRIs.
    pub fn max_bytes(&self) -> NonZeroUsize {
        self.max_bytes
    }
}
