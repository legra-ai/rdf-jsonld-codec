//! JSON-LD 1.1 processing errors with their specification codes.

use std::fmt;

use rdf_structural_model::DocumentPosition;

macro_rules! error_codes {
    ($($variant:ident => $text:literal,)*) => {
        /// A JSON-LD 1.1 API error code, displayed as its specification text.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum JsonLdErrorCode {
            $(
                #[doc = concat!("`", $text, "`")]
                $variant,
            )*
        }

        impl JsonLdErrorCode {
            /// The code exactly as the specification spells it.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)*
                }
            }
        }
    };
}

error_codes! {
    CollidingKeywords => "colliding keywords",
    ContextOverflow => "context overflow",
    CyclicIriMapping => "cyclic IRI mapping",
    InvalidBaseDirection => "invalid base direction",
    InvalidBaseIri => "invalid base IRI",
    InvalidContainerMapping => "invalid container mapping",
    InvalidContextEntry => "invalid context entry",
    InvalidContextNullification => "invalid context nullification",
    InvalidDefaultLanguage => "invalid default language",
    InvalidIdValue => "invalid @id value",
    InvalidImportValue => "invalid @import value",
    InvalidIncludedValue => "invalid @included value",
    InvalidIndexValue => "invalid @index value",
    InvalidIriMapping => "invalid IRI mapping",
    InvalidKeywordAlias => "invalid keyword alias",
    InvalidLanguageMapValue => "invalid language map value",
    InvalidLanguageMapping => "invalid language mapping",
    InvalidLanguageTaggedString => "invalid language-tagged string",
    InvalidLanguageTaggedValue => "invalid language-tagged value",
    InvalidLocalContext => "invalid local context",
    InvalidNestValue => "invalid @nest value",
    InvalidPrefixValue => "invalid @prefix value",
    InvalidPropagateValue => "invalid @propagate value",
    InvalidProtectedValue => "invalid @protected value",
    InvalidRemoteContext => "invalid remote context",
    InvalidReverseProperty => "invalid reverse property",
    InvalidReversePropertyMap => "invalid reverse property map",
    InvalidReversePropertyValue => "invalid reverse property value",
    InvalidReverseValue => "invalid @reverse value",
    InvalidScopedContext => "invalid scoped context",
    InvalidSetOrListObject => "invalid set or list object",
    InvalidTermDefinition => "invalid term definition",
    InvalidTripleTerm => "invalid triple term",
    InvalidTypeMapping => "invalid type mapping",
    InvalidTypeValue => "invalid type value",
    InvalidTypedValue => "invalid typed value",
    InvalidValueObject => "invalid value object",
    InvalidValueObjectValue => "invalid value object value",
    InvalidVersionValue => "invalid @version value",
    InvalidVocabMapping => "invalid vocab mapping",
    IriConfusedWithPrefix => "IRI confused with prefix",
    KeywordRedefinition => "keyword redefinition",
    ListOfLists => "list of lists",
    LoadingDocumentFailed => "loading document failed",
    LoadingRemoteContextFailed => "loading remote context failed",
    ProcessingModeConflict => "processing mode conflict",
    ProtectedTermRedefinition => "protected term redefinition",
    RecursiveContextInclusion => "recursive context inclusion",
    InvalidJsonLiteral => "invalid JSON literal",
}

impl fmt::Display for JsonLdErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A JSON-LD processing error: a specification code and its detail.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct JsonLdError {
    code: JsonLdErrorCode,
    detail: String,
    position: Option<DocumentPosition>,
}

impl JsonLdError {
    pub(crate) fn new(code: JsonLdErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            position: None,
        }
    }

    /// This error, found at `position`.
    pub(crate) fn at(mut self, position: Option<DocumentPosition>) -> Self {
        self.position = position;
        self
    }

    /// The specification error code.
    #[must_use]
    pub fn code(&self) -> JsonLdErrorCode {
        self.code
    }

    /// Human-readable detail, such as the offending term.
    #[must_use]
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// Where the name of the member that is wrong starts. `None` for an error
    /// that is not found by a member name, and where the reader keeps no
    /// places; [`crate::JsonLdReader::error_position`] then tells how far the
    /// document was read.
    #[must_use]
    pub const fn position(&self) -> Option<DocumentPosition> {
        self.position
    }
}
