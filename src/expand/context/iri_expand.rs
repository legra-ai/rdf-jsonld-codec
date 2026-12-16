//! IRI expansion against an active context.

use std::borrow::Cow;

use super::ActiveContext;
use crate::expand::iri::{has_keyword_form, is_absolute, is_keyword, resolve};

impl ActiveContext {
    /// Expand a term, compact IRI or relative IRI. `None` is a null mapping
    /// or a keyword-like value that must be ignored.
    pub(crate) fn expand_iri(
        &self,
        value: &str,
        document_relative: bool,
        vocab: bool,
    ) -> Option<String> {
        self.expand_iri_borrowed(value, document_relative, vocab)
            .map(Cow::into_owned)
    }

    /// [`Self::expand_iri`] borrowing keywords and term IRIs, which are
    /// most of the keys a document repeats.
    pub(crate) fn expand_iri_borrowed<'a>(
        &'a self,
        value: &'a str,
        document_relative: bool,
        vocab: bool,
    ) -> Option<Cow<'a, str>> {
        if is_keyword(value) {
            return Some(Cow::Borrowed(value));
        }
        if has_keyword_form(value) {
            return None;
        }
        if let Some(definition) = self.term(value)
            && (vocab || definition.iri.as_deref().is_some_and(is_keyword))
        {
            return definition.iri.as_deref().map(Cow::Borrowed);
        }
        if let Some((prefix, suffix)) = split_compact(value) {
            if prefix == "_" || suffix.starts_with("//") {
                return Some(Cow::Borrowed(value));
            }
            if let Some(definition) = self.term(prefix)
                && let Some(iri) = &definition.iri
                && (definition.prefix || self.is_1_0())
            {
                return Some(Cow::Owned(format!("{iri}{suffix}")));
            }
            if is_absolute(value) {
                return Some(Cow::Borrowed(value));
            }
        }
        if vocab && let Some(mapping) = &self.vocab {
            return Some(Cow::Owned(format!("{mapping}{value}")));
        }
        if document_relative {
            return Some(Cow::Owned(resolve(value, self.base.as_ref())));
        }
        Some(Cow::Borrowed(value))
    }
}

impl ActiveContext {
    /// Whether `key` expands to `keyword`, without allocating. Only a
    /// keyword itself or a keyword alias can expand to a keyword.
    pub(crate) fn is_alias_of(&self, key: &str, keyword: &str) -> bool {
        key == keyword
            || self
                .term(key)
                .is_some_and(|definition| definition.iri.as_deref() == Some(keyword))
    }
}

/// Split at the first colon after the first character.
pub(crate) fn split_compact(value: &str) -> Option<(&str, &str)> {
    let index = value.get(1..)?.find(':')? + 1;
    Some((&value[..index], &value[index + 1..]))
}
