//! Pull-based JSON-LD to RDF dataset conversion using Tokio I/O.

mod allowance;
mod budget;
mod context;
#[cfg(feature = "document-writer")]
mod document_writer;
mod error;
mod expand;
#[cfg(feature = "format")]
mod format;
mod indexes;
mod jcs;
mod json;
#[cfg(feature = "document-writer")]
mod json_text;
mod limit;
mod limits;
mod loss;
mod losses;
mod memory;
mod rdf;
mod reader;
mod stack;
mod view;

pub use context::{
    ContextCacheLimits, ContextLimits, ContextLoadError, ContextResolver, DocumentLoader,
    DocumentRequest, LoadRefusal, NoDocumentLoader, RemoteDocument, RequestProfile,
};
#[cfg(feature = "document-writer")]
pub use document_writer::{DocumentError, DocumentPrefixes, DocumentWriter, IriSchemes, NameRole};
pub use error::{JsonLdError, JsonLdErrorCode};
#[cfg(feature = "format")]
pub use format::{JsonLdFormat, JsonLdTriples};
pub use indexes::IgnoredIndexes;
pub use jcs::JsonLiteralForm;
pub use json::{JsonSyntaxError, JsonSyntaxReason};
#[cfg(feature = "document-writer")]
pub use json_text::{JsonLayout, JsonNumber, JsonText, JsonToken, JsonTokenReader, PlacedToken};
pub use limits::ReadLimits;
pub use loss::{DataLoss, LossKind, LossKinds, LostData};
pub use memory_budget::reader::{MemoryBudget, MemoryBudgetError};
pub use rdf::NodeOrdinal;
pub use rdf_structural_model::{BlankNodeOrigin, DatatypeOrigin, DocumentPosition};
pub use reader::{
    DecodeError, ExpandContext, InputForm, IntegerForm, JsonLdReader, LentQuad, ProcessingMode,
    ReadOptions, ReaderBuffers, ResourceLimit,
};

pub use view::{
    BlankNodeView, DatasetItemView, GraphView, IriView, LanguageView, LiteralView, NestedView,
    ObjectView, QuadView, SubjectView, TripleView,
};

mod writer;
pub use writer::{
    EncodeError, IndexedCursor, IndexedDataset, IndexedWriteError, IndexedWriteOptions,
    JsonLdEncoder, JsonLdWriter, ListCellTypes, RdfDirection, Scan, WriteOptions,
};
