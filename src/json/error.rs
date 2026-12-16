use std::fmt;

/// Why a byte sequence is not one well-formed, bounded JSON text.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JsonSyntaxError {
    /// An unexpected byte or token at the given input offset.
    #[error("invalid JSON at byte {offset}: {reason}")]
    Invalid {
        /// Byte offset of the offending token from the start of input.
        offset: u64,
        /// What the tokenizer expected or rejected.
        reason: JsonSyntaxReason,
    },
    /// The input ended inside a value.
    #[error("unexpected end of JSON input")]
    UnexpectedEof,
    /// One token exceeds the configured value size.
    #[error("a JSON token exceeds {limit} bytes")]
    ValueLimit {
        /// The configured value size limit.
        limit: usize,
    },
    /// Arrays and objects nest deeper than the configured limit.
    #[error("JSON nesting exceeds {limit} levels")]
    DepthLimit {
        /// The configured depth limit.
        limit: usize,
    },
}

/// The specific grammar rule an invalid token violates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonSyntaxReason {
    /// A byte that cannot start or continue the expected token.
    UnexpectedByte,
    /// An escape sequence that JSON does not define.
    InvalidEscape,
    /// A `\u` escape that encodes an unpaired UTF-16 surrogate.
    UnpairedSurrogate,
    /// A raw control character inside a string.
    ControlCharacter,
    /// String content that is not UTF-8.
    InvalidUtf8,
    /// A number that does not follow the JSON number grammar.
    InvalidNumber,
    /// Content after the single top-level value.
    TrailingContent,
}

impl fmt::Display for JsonSyntaxReason {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::UnexpectedByte => "unexpected byte",
            Self::InvalidEscape => "invalid escape sequence",
            Self::UnpairedSurrogate => "unpaired UTF-16 surrogate escape",
            Self::ControlCharacter => "unescaped control character in a string",
            Self::InvalidUtf8 => "invalid UTF-8 in a string",
            Self::InvalidNumber => "invalid number",
            Self::TrailingContent => "content after the top-level value",
        })
    }
}
