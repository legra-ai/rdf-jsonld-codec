use iri_rfc3987::Iri;

use crate::error::{JsonLdError, JsonLdErrorCode};
use crate::loss::LostData;

/// Why expansion of one unit stopped before producing a result.
#[derive(Debug)]
pub(crate) enum Halt {
    /// A JSON-LD processing error.
    Error(JsonLdError),
    /// A remote document must be loaded before expansion can restart.
    Load(Iri<String>),
    /// A configured resource bound was reached.
    Limit(LimitKind),
    /// Part of the document would be left out, which the caller refuses.
    Lost(LostData),
}

/// The bound a unit exceeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitKind {
    ContextTerms,
    ContextBytes,
    ExpandedBytes,
}

impl Halt {
    pub(crate) fn code(code: JsonLdErrorCode, detail: impl Into<String>) -> Self {
        Self::Error(JsonLdError::new(code, detail))
    }
}

impl From<JsonLdError> for Halt {
    fn from(error: JsonLdError) -> Self {
        Self::Error(error)
    }
}

/// Shorthand result for expansion and context processing.
pub(crate) type Expanded<T> = Result<T, Halt>;
