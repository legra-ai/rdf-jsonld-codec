use iri_rfc3987::Iri;

use crate::error::{JsonLdError, JsonLdErrorCode};
use crate::json::Key;
use crate::loss::LostData;
use crate::reader::ResourceLimit;

/// Why expansion of one unit stopped before producing a result.
#[derive(Debug)]
pub(crate) enum Halt {
    /// A JSON-LD processing error.
    Error(JsonLdError),
    /// A remote document must be loaded before expansion can restart.
    Load(Iri<String>),
    /// A configured resource bound was reached.
    Limit(ResourceLimit),
    /// The definition of a term has no valid IRI where it needs one. Whoever
    /// defines the term makes it an error, or ignores the term.
    Term(JsonLdError),
    /// Part of the document would be left out, which the caller refuses.
    Lost(LostData),
}

impl Halt {
    pub(crate) fn code(code: JsonLdErrorCode, detail: impl Into<String>) -> Self {
        Self::Error(JsonLdError::new(code, detail))
    }

    /// As [`Self::code`], because of the member `name` if it is known.
    pub(crate) fn code_at(
        code: JsonLdErrorCode,
        detail: impl Into<String>,
        name: Option<&Key>,
    ) -> Self {
        let position = name.and_then(Key::place);
        Self::Error(JsonLdError::new(code, detail).at(position))
    }

    pub(crate) fn term(code: JsonLdErrorCode, term: &str) -> Self {
        Self::Term(JsonLdError::new(code, term))
    }
}

impl From<JsonLdError> for Halt {
    fn from(error: JsonLdError) -> Self {
        Self::Error(error)
    }
}

impl From<ResourceLimit> for Halt {
    fn from(limit: ResourceLimit) -> Self {
        Self::Limit(limit)
    }
}

/// Shorthand result for expansion and context processing.
pub(crate) type Expanded<T> = Result<T, Halt>;
