//! Canonical serialization of value trees and whole-slice parsing.

use std::cmp::Ordering;

use super::JsonValue;
use super::error::JsonSyntaxError;
use super::lexer::{JsonLexer, LexerLimits, Step};
use super::tree::{KeyOrder, TreeBuilder, TreeError, TreeLimits};
use crate::loss::DataLoss;

/// Order of object members in serialized output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MemberOrder {
    /// UTF-8 byte order of member names.
    Utf8,
    /// UTF-16 code unit order, as RFC 8785 requires.
    Utf16,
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
                        TreeError::StreamingOrder { .. } | TreeError::Repeated { .. } => {
                            JsonSyntaxError::UnexpectedEof
                        }
                    })? {
                        root = Some(value);
                    }
                }
            }
        }
        root.ok_or(JsonSyntaxError::UnexpectedEof)
    }

    /// Serialize with minimal escaping and ECMAScript number formatting.
    pub(crate) fn canonical(&self, order: MemberOrder) -> String {
        let mut output = String::new();
        self.write_canonical(order, &mut output);
        output
    }

    fn write_canonical(&self, order: MemberOrder, output: &mut String) {
        match self {
            Self::Null => output.push_str("null"),
            Self::Boolean(true) => output.push_str("true"),
            Self::Boolean(false) => output.push_str("false"),
            Self::Number(value) => output.push_str(ryu_js::Buffer::new().format(*value)),
            Self::Integer(digits) => output.push_str(digits),
            Self::String(text) => write_string(text, output),
            Self::Array(items) => {
                output.push('[');
                for (index, item) in items.iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    item.write_canonical(order, output);
                }
                output.push(']');
            }
            Self::Object(members) => {
                // bounded: one reference per member of an already bounded tree.
                let mut entries: Vec<_> = members.iter().collect();
                if order == MemberOrder::Utf16 {
                    entries.sort_by(|left, right| utf16_order(left.0, right.0));
                }
                output.push('{');
                for (index, (key, value)) in entries.into_iter().enumerate() {
                    if index > 0 {
                        output.push(',');
                    }
                    write_string(key, output);
                    output.push(':');
                    value.write_canonical(order, output);
                }
                output.push('}');
            }
        }
    }
}

fn utf16_order(left: &str, right: &str) -> Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// Write a JSON string with the RFC 8785 escaping rules.
pub(crate) fn write_string(text: &str, output: &mut String) {
    output.push('"');
    for character in text.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{8}' => output.push_str("\\b"),
            '\t' => output.push_str("\\t"),
            '\n' => output.push_str("\\n"),
            '\u{c}' => output.push_str("\\f"),
            '\r' => output.push_str("\\r"),
            '\0'..='\u{1f}' => {
                output.push_str(&format!("\\u{:04x}", u32::from(character)));
            }
            _ => output.push(character),
        }
    }
    output.push('"');
}
