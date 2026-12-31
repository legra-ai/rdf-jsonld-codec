//! Bounded incremental JSON tokenization and value trees.

mod array;
#[cfg(feature = "document-writer")]
mod check;
mod children;
mod copy;
mod error;
mod event;
mod intern;
mod key;
mod lexer;
mod name_table;
mod object;
mod object_memory;
mod release;
mod scan;
mod serialize;
mod tree;
mod value;
mod window;

pub(crate) use array::JsonArray;
pub use error::{JsonSyntaxError, JsonSyntaxReason};
pub(crate) use event::JsonEvent;
pub(crate) use intern::KeyInterner;
pub(crate) use key::Key;
pub(crate) use lexer::{JsonLexer, LexerBuffers, LexerLimits, Step};
pub(crate) use name_table::NameTable;
pub(crate) use object::{IntoIter as ObjectIntoIter, JsonObject};
#[cfg(feature = "document-writer")]
pub(crate) use serialize::write_escaped;
#[cfg(feature = "document-writer")]
pub(crate) use serialize::write_string;
pub(crate) use tree::{KeyOrder, TreeBuilder, TreeError, TreeLimits, TreeScratch};
pub(crate) use value::JsonValue;

#[cfg(test)]
mod cut_input;
#[cfg(test)]
mod tests;
