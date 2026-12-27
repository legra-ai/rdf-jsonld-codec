//! JSON as text: its tokens as they come, and where its lines break. For a
//! tool that keeps the shape of a JSON-LD document, which the quads of
//! [`JsonLdReader`](crate::JsonLdReader) do not have.

mod layout;
mod reader;
mod text;
mod token;

pub use layout::JsonLayout;
pub use reader::JsonTokenReader;
pub use text::JsonText;
pub use token::{JsonNumber, JsonToken, PlacedToken};
