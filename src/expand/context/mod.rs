//! JSON-LD 1.1 context processing.

mod active;
mod define;
mod define_scope;
mod iri_expand;
mod mappings;
mod memo;
mod name_memo;
mod previous;
mod process;
mod remote_url;
mod scope_memo;
mod steps;
mod store;
mod term;
mod term_name;
mod terms;
mod tree;

pub(crate) use active::ActiveContext;
pub(crate) use iri_expand::{concat, split_compact};
pub(crate) use memo::ContextMemo;
pub(crate) use name_memo::NameMemo;
pub(crate) use previous::Previous;
pub(crate) use process::{ContextProcessor, ProcessFlags};
pub(crate) use steps::ContextSteps;
pub(crate) use store::{RemoteDocumentBody, RemoteStore};
pub(crate) use term::{Container, Direction, Mapping, TermDefinition};
