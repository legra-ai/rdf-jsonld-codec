//! JSON-LD 1.1 context processing.

mod active;
mod define;
mod iri_expand;
mod mappings;
mod process;
mod store;
mod term;

pub(crate) use active::ActiveContext;
pub(crate) use iri_expand::split_compact;
pub(crate) use process::{ContextProcessor, ProcessFlags};
pub(crate) use store::{RemoteDocumentBody, RemoteStore};
pub(crate) use term::{Container, Direction, Mapping};
