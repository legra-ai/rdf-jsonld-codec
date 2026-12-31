use std::io;

use crate::context::ContextLoadError;
use crate::error::JsonLdError;
use crate::json::JsonSyntaxError;
use crate::loss::LostData;

/// A bound of [`crate::ReadLimits`] that the document exceeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ResourceLimit {
    #[error("a retained JSON-LD item exceeds {limit} bytes")]
    ItemBytes { limit: usize },
    #[error("an active context exceeds {limit} term definitions")]
    ContextTerms { limit: usize },
    /// The limit is [`crate::ReadLimits::MAX_TERM_CHAIN`].
    #[error("more than {limit} terms of a context are each defined with the next")]
    TermChain { limit: usize },
    #[error("the active contexts take more than {limit} bytes")]
    ContextBytes { limit: usize },
    /// The limit is what all of the document until here could take.
    #[error("processing the contexts takes more than {limit} steps")]
    ContextSteps { limit: usize },
    #[error("expansion adds more than {limit} bytes to the text of one JSON-LD item")]
    ExpandedBytes { limit: usize },
    /// See [`crate::ReadLimits::with_max_item_memory_bytes`].
    #[error("one JSON-LD item takes more than {limit} bytes of memory")]
    ItemMemory { limit: usize },
    /// An IRI that is longer than what the document has in its place.
    #[error("an expanded IRI exceeds {limit} bytes")]
    ResolvedIri { limit: usize },
    /// The base itself is longer than an IRI may be that it makes longer.
    #[error("the base IRI exceeds {limit} bytes, so nothing is resolved against it")]
    BaseIri { limit: usize },
}

/// Failure to produce the next complete RDF quad.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("JSON-LD input exceeds {limit} bytes")]
    InputLimit { limit: usize },
    #[error("JSON-LD output exceeds {limit} quads")]
    QuadLimit { limit: usize },
    #[error(transparent)]
    ResourceLimit(ResourceLimit),
    #[error("JSON-LD input I/O failed: {0}")]
    Io(#[source] io::Error),
    #[error("the input is not JSON: {0}")]
    Json(#[source] JsonSyntaxError),
    #[error("JSON-LD processing failed: {0}")]
    Syntax(#[source] JsonLdError),
    /// Only with [`crate::DataLoss::Refuse`].
    #[error("the document would lose data: {0}")]
    DataLoss(LostData),
    /// The member `key` comes after data that was already read with what was known
    /// by then. [`crate::JsonLdReader::error_position`] tells where it is.
    #[error(
        "{key:?} comes too late in a document that streams: put \"@context\" first and \"@graph\" last"
    )]
    StreamingOrder { key: String },
    #[error("remote context loading is disabled: {0}")]
    RemoteContext(#[source] JsonLdError),
    #[error("loading remote context {url:?} failed: {source}")]
    ContextLoad {
        url: String,
        #[source]
        source: ContextLoadError,
    },
    #[error("the statement has a blank-node predicate; read generalized quads")]
    UnsupportedTerm,
    #[error("the previous read was cancelled before reaching a record boundary")]
    Interrupted,
    #[error("the reader stopped after an earlier failure")]
    Stopped,
}
