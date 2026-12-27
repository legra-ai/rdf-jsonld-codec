//! Term definitions of an active context.

use std::sync::Arc;

use iri_rfc3987::Iri;

use crate::expand::iri::ends_with_gen_delim;
use crate::json::{JsonObject, JsonValue, Key};

/// Base direction of a string value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    /// Whether this stands in for a definition without a valid IRI. It is
    /// the definition that `null` gives.
    pub(crate) is_ignored: bool,
    /// Whether the document meant the ignored term for a prefix, so that its
    /// compact IRIs are ignored too.
    pub(crate) is_ignored_prefix: bool,
    pub(crate) prefix: bool,
    pub(crate) protected: bool,
    pub(crate) reverse: bool,
    pub(crate) base_url: Option<Arc<Iri<String>>>,
    pub(crate) context: Option<Arc<JsonValue>>,
    pub(crate) container: Container,
    pub(crate) direction: Mapping<Direction>,
    pub(crate) language: Mapping<Key>,
    pub(crate) index: Option<String>,
    pub(crate) nest: Option<String>,
    pub(crate) type_mapping: Option<Key>,
}

impl TermDefinition {
    /// Without text: the definition and the heads of the allocations for it
    /// and for the texts of its name and IRI.
    pub(super) const SIZE: usize = size_of::<Self>() + 3 * size_of::<[usize; 2]>();

    /// About the memory that the definition of `term` takes, apart from its
    /// place in the tree.
    pub(super) fn bytes(&self, term: &str) -> usize {
        let language = match &self.language {
            Mapping::Value(language) => language.len(),
            Mapping::Absent | Mapping::Null => 0,
        };
        // Objects are shared with the document.
        let context = self.context.as_ref().map_or(0, |context| {
            let items = context.items().iter();
            items
                .map(|item| size_of::<JsonValue>() + item.as_str().map_or(0, str::len))
                .sum()
        });
        let text = [&self.index, &self.nest]
            .into_iter()
            .flatten()
            .map(String::len)
            .sum::<usize>();
        let kind = self.type_mapping.as_ref().map_or(0, |kind| kind.len());
        let iri = self.iri.as_ref().map_or(0, |iri| iri.len());
        Self::SIZE + term.len() + iri + language + context + text + kind
    }

    /// Whether `map`, a definition of `term` without a valid IRI, is meant for
    /// a prefix: what the document has for the IRI ends as one, or it says so.
    fn means_prefix(term: &str, map: &JsonObject) -> bool {
        let ends_as_prefix = || {
            let id = map.get("@id").and_then(JsonValue::as_str);
            id.is_some_and(ends_with_gen_delim)
        };
        !term.contains([':', '/'])
            && match map.get("@prefix") {
                Some(prefix) => *prefix == JsonValue::Boolean(true),
                None => ends_as_prefix(),
            }
    }

    /// What stands in for `map`, a definition of `term` without a valid IRI: as
    /// if the document said null for the term.
    pub(super) fn ignored(term: &str, map: &JsonObject, protected: bool) -> Self {
        Self {
            is_ignored: true,
            is_ignored_prefix: Self::means_prefix(term, map),
            protected,
            ..Self::default()
        }
    }

    /// Equality ignoring the protected flag, for protected redefinition.
    pub(crate) fn same_except_protection(&self, other: &Self) -> bool {
        let mut left = self.clone();
        left.protected = other.protected;
        left.is_ignored = other.is_ignored;
        left.is_ignored_prefix = other.is_ignored_prefix;
        left == *other
    }
}
