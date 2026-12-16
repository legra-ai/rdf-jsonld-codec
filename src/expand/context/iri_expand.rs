//! IRI expansion against an active context.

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
        if is_keyword(value) {
            return Some(value.to_owned());
        }
        if has_keyword_form(value) {
            return None;
        }
        if let Some(definition) = self.term(value) {
            if definition.iri.as_deref().is_some_and(is_keyword) {
                return definition.iri.clone();
            }
            if vocab {
                return definition.iri.clone();
            }
        }
        if let Some((prefix, suffix)) = split_compact(value) {
            if prefix == "_" || suffix.starts_with("//") {
                return Some(value.to_owned());
            }
            if let Some(definition) = self.term(prefix)
                && let Some(iri) = &definition.iri
                && (definition.prefix || self.is_1_0())
            {
                return Some(format!("{iri}{suffix}"));
            }
            if is_absolute(value) {
                return Some(value.to_owned());
            }
        }
        if vocab && let Some(mapping) = &self.vocab {
            return Some(format!("{mapping}{value}"));
        }
        if document_relative {
            return Some(resolve(value, self.base.as_ref()));
        }
        Some(value.to_owned())
    }
}

/// Split at the first colon after the first character.
pub(crate) fn split_compact(value: &str) -> Option<(&str, &str)> {
    let index = value.get(1..)?.find(':')? + 1;
    Some((&value[..index], &value[index + 1..]))
}
