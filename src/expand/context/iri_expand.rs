//! IRI expansion against an active context.

use std::sync::Arc;

use super::{ActiveContext, NameMemo};
use crate::error::JsonLdErrorCode as Code;
use crate::expand::added::AddedText;
use crate::expand::halt::{Expanded, Halt};
use crate::expand::iri::{has_keyword_form, is_absolute};
use crate::json::{JsonValue, Key};

/// How a value expands, decided without allocating.
enum Expansion<'a> {
    /// The value itself: a keyword, blank node, absolute or kept IRI.
    Itself,
    /// A null mapping or a keyword-like value that must be ignored.
    Ignored,
    /// The IRI of a term definition.
    Term(&'a Key),
    /// A prefix IRI followed by the suffix of a compact IRI.
    Compact(&'a Key, &'a str),
    /// The vocabulary mapping followed by the value.
    Vocab(&'a Arc<str>),
    /// The value resolved against the base IRI.
    Relative,
}

impl ActiveContext {
    fn classify<'a>(
        &'a self,
        value: &'a str,
        document_relative: bool,
        vocab: bool,
    ) -> Expansion<'a> {
        if self.is_keyword(value) {
            return Expansion::Itself;
        }
        if has_keyword_form(value) {
            return Expansion::Ignored;
        }
        if let Some(definition) = self.term(value)
            && (vocab
                || definition
                    .iri
                    .as_deref()
                    .is_some_and(|iri| self.is_keyword(iri)))
        {
            return match &definition.iri {
                Some(iri) => Expansion::Term(iri),
                None => Expansion::Ignored,
            };
        }
        if let Some((prefix, suffix)) = split_compact(value) {
            if prefix == "_" || suffix.starts_with("//") {
                return Expansion::Itself;
            }
            if let Some(definition) = self.term(prefix) {
                if definition.is_ignored_prefix {
                    return Expansion::Ignored;
                }
                if let Some(iri) = &definition.iri
                    && (definition.prefix || self.is_1_0())
                {
                    return Expansion::Compact(iri, suffix);
                }
            }
            if is_absolute(value) {
                return Expansion::Itself;
            }
        }
        if vocab && let Some(mapping) = &self.vocab {
            return Expansion::Vocab(mapping);
        }
        if document_relative {
            return Expansion::Relative;
        }
        Expansion::Itself
    }

    /// [`Self::classify`], which fails when what `value` expands to is longer
    /// than it may be. Only a relative reference is left to check.
    fn classify_within<'a>(
        &'a self,
        value: &'a str,
        document_relative: bool,
        vocab: bool,
    ) -> Expanded<Expansion<'a>> {
        let expansion = self.classify(value, document_relative, vocab);
        let length = match &expansion {
            Expansion::Itself | Expansion::Ignored | Expansion::Relative => return Ok(expansion),
            Expansion::Term(iri) => iri.len(),
            Expansion::Compact(prefix, suffix) => prefix.len() + suffix.len(),
            Expansion::Vocab(mapping) => mapping.len() + value.len(),
        };
        self.resolved.check(length, value.len())?;
        Ok(expansion)
    }

    /// `head` followed by `tail`, which the document has as `written`.
    pub(super) fn joined(&self, head: &str, tail: &str, written: &str) -> Expanded<String> {
        self.resolved
            .check(head.len() + tail.len(), written.len())?;
        Ok(concat(head, tail))
    }

    /// Expand a term, compact IRI or relative IRI. `None` is a null mapping
    /// or a keyword-like value that must be ignored.
    pub(crate) fn expand_iri(
        &self,
        value: &str,
        document_relative: bool,
        vocab: bool,
    ) -> Expanded<Option<String>> {
        Ok(Some(
            match self.classify_within(value, document_relative, vocab)? {
                Expansion::Itself => value.to_owned(),
                Expansion::Ignored => return Ok(None),
                Expansion::Term(iri) => iri.as_str().to_owned(),
                Expansion::Compact(prefix, suffix) => concat(prefix, suffix),
                Expansion::Vocab(mapping) => concat(mapping, value),
                Expansion::Relative => self.resolved.resolve(value, self.base.as_deref())?,
            },
        ))
    }

    /// [`Self::expand_iri`] for an object member name, as a shared key.
    /// Term IRIs and repeated expansions cost no allocation. An
    /// [`AddedText::check`] has to follow.
    pub(crate) fn expand_key(
        &self,
        key: &Key,
        memo: &NameMemo,
        added: &AddedText<'_>,
    ) -> Expanded<Option<Key>> {
        Ok(Some(match self.classify_within(key, false, true)? {
            Expansion::Itself => key.clone(),
            Expansion::Ignored => return Ok(None),
            Expansion::Term(iri) => iri.clone(),
            Expansion::Compact(prefix, suffix) => match prefix.shared() {
                Some(prefix) => memo.joined(prefix, suffix, key, added)?,
                None => {
                    let joined = added.joined(prefix, suffix, key)?;
                    added.memory.hold_shared(joined.len())?;
                    Key::from(joined)
                }
            },
            Expansion::Vocab(mapping) => memo.joined(mapping, key, key, added)?,
            Expansion::Relative => {
                let resolved = self.held_relative(key, added)?;
                added.memory.hold_shared(resolved.len())?;
                Key::from(resolved)
            }
        }))
    }

    /// `reference` resolved against the base.
    fn held_relative(&self, reference: &str, added: &AddedText<'_>) -> Expanded<String> {
        let base = self.base.as_deref();
        let bytes = base.map_or(0, |base| base.as_str().len());
        added.resolved(bytes, reference, || self.resolved.resolve(reference, base))
    }

    /// [`Self::expand_iri`] for a part of the expanded item. The IRI of a term
    /// is shared, and `added` counts what the others have more than `value`.
    pub(crate) fn expand_value(
        &self,
        value: &str,
        document_relative: bool,
        vocab: bool,
        added: &AddedText<'_>,
    ) -> Expanded<Option<JsonValue>> {
        let joined = match self.classify_within(value, document_relative, vocab)? {
            Expansion::Itself => {
                added.memory.hold(value.len())?;
                return Ok(Some(JsonValue::String(value.to_owned())));
            }
            Expansion::Ignored => return Ok(None),
            Expansion::Term(iri) => return Ok(Some(JsonValue::Shared(iri.clone()))),
            Expansion::Compact(prefix, suffix) => added.joined(prefix, suffix, value)?,
            Expansion::Vocab(mapping) => added.joined(mapping, value, value)?,
            Expansion::Relative => self.held_relative(value, added)?,
        };
        added.check()?;
        Ok(Some(JsonValue::String(joined)))
    }
}

/// Two strings joined in one exact allocation.
pub(crate) fn concat(head: &str, tail: &str) -> String {
    let mut joined = String::with_capacity(head.len() + tail.len());
    joined.push_str(head);
    joined.push_str(tail);
    joined
}

impl ActiveContext {
    /// Whether `value` is a term that is ignored for want of a valid IRI, or a
    /// compact IRI with such a prefix.
    pub(crate) fn is_ignored(&self, value: &str) -> bool {
        self.term(value)
            .is_some_and(|definition| definition.is_ignored)
            || self.has_ignored_prefix(value)
    }

    /// Whether `value` is a compact IRI with a prefix that is ignored.
    pub(crate) fn has_ignored_prefix(&self, value: &str) -> bool {
        split_compact(value).is_some_and(|(prefix, suffix)| {
            let definition = self.term(prefix);
            !suffix.starts_with("//")
                && definition.is_some_and(|definition| definition.is_ignored_prefix)
        })
    }

    /// The error `code` for `term`, whose definition uses `value`. If that has an
    /// ignored prefix, the term can be ignored in turn.
    pub(super) fn halt_in(&self, value: &str, code: Code, term: &str) -> Halt {
        match self.has_ignored_prefix(value) {
            true => Halt::term(code, term),
            false => Halt::code(code, term),
        }
    }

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
    let index = match value.find(':')? {
        0 => value[1..].find(':')? + 1,
        index => index,
    };
    Some((&value[..index], &value[index + 1..]))
}
