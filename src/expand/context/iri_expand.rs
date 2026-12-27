//! IRI expansion against an active context.

use std::borrow::Cow;
use std::sync::Arc;

use super::{ActiveContext, NameMemo};
use crate::error::JsonLdErrorCode as Code;
use crate::expand::added::AddedText;
use crate::expand::halt::{Expanded, Halt};
use crate::expand::iri::{has_keyword_form, is_absolute, resolve};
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
        Some(match self.classify(value, document_relative, vocab) {
            Expansion::Itself => Cow::Borrowed(value),
            Expansion::Ignored => return None,
            Expansion::Term(iri) => Cow::Borrowed(iri.as_str()),
            Expansion::Compact(prefix, suffix) => Cow::Owned(concat(prefix, suffix)),
            Expansion::Vocab(mapping) => Cow::Owned(concat(mapping, value)),
            Expansion::Relative => Cow::Owned(resolve(value, self.base.as_deref())),
        })
    }

    /// [`Self::expand_iri`] for an object member name, as a shared key.
    /// Term IRIs and repeated expansions cost no allocation. An
    /// [`AddedText::check`] has to follow.
    pub(crate) fn expand_key(&self, key: &Key, memo: &NameMemo, added: &AddedText) -> Option<Key> {
        Some(match self.classify(key, false, true) {
            Expansion::Itself => key.clone(),
            Expansion::Ignored => return None,
            Expansion::Term(iri) => iri.clone(),
            Expansion::Compact(prefix, suffix) => match prefix.shared() {
                Some(prefix) => memo.joined(prefix, suffix, key, added),
                None => Key::from(added.count(concat(prefix, suffix), key)),
            },
            Expansion::Vocab(mapping) => memo.joined(mapping, key, key, added),
            Expansion::Relative => Key::from(added.count(resolve(key, self.base.as_deref()), key)),
        })
    }

    /// [`Self::expand_iri`] for a part of the expanded item. The IRI of a term
    /// is shared, and `added` counts what the others have more than `value`.
    pub(crate) fn expand_value(
        &self,
        value: &str,
        document_relative: bool,
        vocab: bool,
        added: &AddedText,
    ) -> Expanded<Option<JsonValue>> {
        let joined = match self.classify(value, document_relative, vocab) {
            Expansion::Itself => return Ok(Some(JsonValue::String(value.to_owned()))),
            Expansion::Ignored => return Ok(None),
            Expansion::Term(iri) => return Ok(Some(JsonValue::Shared(iri.clone()))),
            Expansion::Compact(prefix, suffix) => concat(prefix, suffix),
            Expansion::Vocab(mapping) => concat(mapping, value),
            Expansion::Relative => resolve(value, self.base.as_deref()),
        };
        let joined = added.count(joined, value);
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
