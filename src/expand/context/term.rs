//! Term definitions of an active context.

use std::sync::Arc;

use iri_rfc3987::Iri;

use crate::json::{JsonValue, Key};

/// Base direction of a string value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Direction {
    Ltr,
    Rtl,
}

impl Direction {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        match value {
            "ltr" => Some(Self::Ltr),
            "rtl" => Some(Self::Rtl),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ltr => "ltr",
            Self::Rtl => "rtl",
        }
    }
}

/// Container mapping keywords as a bit set.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Container(u8);

impl Container {
    pub(crate) const GRAPH: Self = Self(1);
    pub(crate) const ID: Self = Self(2);
    pub(crate) const INDEX: Self = Self(4);
    pub(crate) const LANGUAGE: Self = Self(8);
    pub(crate) const LIST: Self = Self(16);
    pub(crate) const SET: Self = Self(32);
    pub(crate) const TYPE: Self = Self(64);

    pub(crate) fn keyword(value: &str) -> Option<Self> {
        Some(match value {
            "@graph" => Self::GRAPH,
            "@id" => Self::ID,
            "@index" => Self::INDEX,
            "@language" => Self::LANGUAGE,
            "@list" => Self::LIST,
            "@set" => Self::SET,
            "@type" => Self::TYPE,
            _ => return None,
        })
    }

    pub(crate) fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub(crate) fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub(crate) fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// An optional mapping that distinguishes "absent" from "explicitly null".
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Mapping<T> {
    #[default]
    Absent,
    Null,
    Value(T),
}

/// One term definition; `iri` of `None` is a null mapping.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct TermDefinition {
    pub(crate) iri: Option<Key>,
    pub(crate) prefix: bool,
    pub(crate) protected: bool,
    pub(crate) reverse: bool,
    pub(crate) base_url: Option<Iri<String>>,
    pub(crate) context: Option<Arc<JsonValue>>,
    pub(crate) container: Container,
    pub(crate) direction: Mapping<Direction>,
    pub(crate) language: Mapping<String>,
    pub(crate) index: Option<String>,
    pub(crate) nest: Option<String>,
    pub(crate) type_mapping: Option<String>,
}

impl TermDefinition {
    /// Equality ignoring the protected flag, for protected redefinition.
    pub(crate) fn same_except_protection(&self, other: &Self) -> bool {
        let mut left = self.clone();
        left.protected = other.protected;
        left == *other
    }
}
