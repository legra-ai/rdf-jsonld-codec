//! Canonical serialization of value trees and whole-slice parsing.

use super::JsonValue;
use super::children::{Children, LEVELS};
use super::error::JsonSyntaxError;
use super::lexer::{JsonLexer, LexerLimits, Step};
use super::tree::{KeyOrder, TreeBuilder, TreeError, TreeLimits};
use crate::loss::DataLoss;

/// Bytes that the text of most containers has at least.
const SHORT: usize = 64;

/// A container being written.
struct OpenContainer<'a> {
    children: Children<'a>,
    is_first: bool,
}

impl<'a> OpenContainer<'a> {
    /// Write what comes before the next child, or after the last one.
    #[inline]
    fn next(&mut self, output: &mut String) -> Option<&'a JsonValue> {
        let Some((key, child)) = self.children.next() else {
            output.push(match self.children {
                Children::Items(_) => ']',
                Children::Members(_) => '}',
            });
            return None;
        };
        if !std::mem::take(&mut self.is_first) {
            output.push(',');
        }
        if let Some(key) = key {
            write_string(key, output);
            output.push(':');
        }
        Some(child)
    }
}

impl JsonValue {
    /// Parse one complete JSON document, which may start with a byte order
    /// mark. Nonfinite numbers are rejected.
    pub(crate) fn parse_document(
        bytes: &[u8],
        limits: LexerLimits,
    ) -> Result<Self, JsonSyntaxError> {
        let mut lexer = JsonLexer::for_slice(bytes, limits).of_document();
        let mut builder = TreeBuilder::new(
            TreeLimits {
                max_bytes: usize::MAX,
                max_memory: usize::MAX,
                repeats: DataLoss::Allow,
            },
            KeyOrder::Any,
        );
        let mut root = None;
        while let Step::Event(event) = lexer.next()? {
            {
                {
                    if let Some(value) = builder.push(event).map_err(|error| match error {
                        TreeError::TooLarge { limit } => JsonSyntaxError::ValueLimit { limit },
                        TreeError::StreamingOrder { .. }
                        | TreeError::TooMuchMemory(_)
                        | TreeError::Repeated(_) => JsonSyntaxError::UnexpectedEof,
                    })? {
                        root = Some(value);
                    }
                }
            }
        }
        root.ok_or(JsonSyntaxError::UnexpectedEof)
    }

    /// Serialize with minimal escaping and ECMAScript number formatting,
    /// and with object members in UTF-8 byte order.
    pub(crate) fn canonical(&self) -> String {
        let mut output = String::new();
        if !self.is_container() {
            self.write_start(&mut output);
            return output;
        }
        output.reserve(SHORT);
        // bounded: by the depth limit of the lexer.
        let mut open: Vec<OpenContainer<'_>> = Vec::with_capacity(LEVELS);
        let mut value = self;
        loop {
            value.write_start(&mut output);
            open.extend(value.children().map(|children| OpenContainer {
                children,
                is_first: true,
            }));
            value = loop {
                let Some(container) = open.last_mut() else {
                    return output;
                };
                match container.next(&mut output) {
                    Some(child) => break child,
                    None => open.pop(),
                };
            };
        }
    }

    /// Write a scalar, or the bracket that opens a container.
    fn write_start(&self, output: &mut String) {
        match self {
            Self::Boolean(true) => output.push_str("true"),
            Self::Boolean(false) => output.push_str("false"),
            Self::Number(value) => output.push_str(ryu_js::Buffer::new().format(*value)),
            Self::Integer(digits) => output.push_str(digits),
            Self::String(text) => write_string(text, output),
            Self::Shared(text) => write_string(text, output),
            Self::Null => output.push_str("null"),
            Self::Array(_) => output.push('['),
            Self::Object(_) => output.push('{'),
        }
    }
}

/// Write a JSON string with the RFC 8785 escaping rules.
///
/// The lexical forms of `rdf:JSON` literals are made with it, so it decides
/// what a graph says: another escape here is another graph.
pub(crate) fn write_string(text: &str, output: &mut String) {
    output.push('"');
    write_escaped(text, output);
    output.push('"');
}

/// Write what stands between the quotes of [`write_string`].
pub(crate) fn write_escaped(text: &str, output: &mut String) {
    let mut rest = text;
    // Only ASCII characters are escaped, so each is one byte.
    while let Some(at) = rest
        .bytes()
        .position(|byte| byte < b' ' || matches!(byte, b'"' | b'\\'))
    {
        output.push_str(&rest[..at]);
        match rest.as_bytes()[at] {
            b'"' => output.push_str("\\\""),
            b'\\' => output.push_str("\\\\"),
            0x08 => output.push_str("\\b"),
            b'\t' => output.push_str("\\t"),
            b'\n' => output.push_str("\\n"),
            0x0c => output.push_str("\\f"),
            b'\r' => output.push_str("\\r"),
            control => output.push_str(&format!("\\u{control:04x}")),
        }
        rest = &rest[at + 1..];
    }
    output.push_str(rest);
}
