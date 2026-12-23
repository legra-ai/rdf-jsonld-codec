//! The JSON-LD 1.1 Expansion algorithm over bounded value trees.

pub(crate) mod context;
mod expander;
mod halt;
pub(crate) mod iri;
mod keyword;
mod object;
mod property;
mod reference;
mod triple;
mod value;

pub(crate) use expander::Expander;
pub(crate) use halt::{Expanded, Halt, LimitKind};
