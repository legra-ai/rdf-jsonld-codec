//! Caller-controlled asynchronous remote context loading.

mod cache;
mod error;
mod limits;
mod loader;
mod resolver;

pub(crate) use cache::ResolvedContext;
pub use error::{ContextLoadError, LoadRefusal};
pub use limits::{ContextCacheLimits, ContextLimits};
pub use loader::{
    DocumentLoader, DocumentRequest, NoDocumentLoader, RemoteDocument, RequestProfile,
};
pub use resolver::ContextResolver;
