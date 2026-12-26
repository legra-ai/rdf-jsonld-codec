//! The active context threaded through expansion.

use std::sync::Arc;

use iri_rfc3987::Iri;

use super::previous::Previous;
use super::term::{Direction, TermDefinition};
use super::terms::Terms;
use crate::expand::halt::{Expanded, Halt};
use crate::expand::iri::{KeywordSet, is_blank};
use crate::json::Key;
use crate::loss::{DataLoss, LossKind, LostData};
use crate::reader::ProcessingMode;

/// Mapping state for expansion of one document.
///
/// There is one for each context that nests in another, so everything that can
/// be long is shared with the context it was copied from.
#[derive(Debug, Clone)]
pub(crate) struct ActiveContext {
    pub(crate) base: Option<Arc<Iri<String>>>,
    pub(crate) original_base: Option<Arc<Iri<String>>>,
    pub(crate) vocab: Option<Arc<str>>,
    pub(crate) language: Option<Arc<str>>,
    pub(crate) direction: Option<Direction>,
    // bounded: by `ReadLimits::max_context_terms`.
    pub(crate) terms: Terms,
    /// About the memory of this context and of those it was made from.
    // bounded: by `ReadLimits::max_context_bytes`.
    pub(super) bytes: usize,
    pub(crate) previous: Previous,
    pub(crate) mode: ProcessingMode,
    pub(crate) keywords: KeywordSet,
    pub(crate) data_loss: DataLoss,
    /// Whether a term needs no simple definition to be a prefix.
    pub(crate) expanded_term_prefixes: bool,
}

impl ActiveContext {
    pub(crate) fn new(
        base: Option<Arc<Iri<String>>>,
        mode: ProcessingMode,
        keywords: KeywordSet,
        data_loss: DataLoss,
        expanded_term_prefixes: bool,
    ) -> Self {
        Self {
            original_base: base.clone(),
            base,
            vocab: None,
            language: None,
            direction: None,
            terms: Terms::default(),
            bytes: 0,
            previous: Previous::default(),
            mode,
            keywords,
            data_loss,
            expanded_term_prefixes,
        }
    }

    pub(crate) fn term(&self, name: &str) -> Option<&TermDefinition> {
        self.terms.get(name)
    }

    /// The terms that may be the prefix of a compact IRI, with their IRIs,
    /// in label order.
    pub(crate) fn prefixes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.terms
            .iter()
            .filter(|(_, definition)| definition.prefix)
            .filter_map(|(label, definition)| Some((label, definition.iri.as_deref()?)))
            .filter(|(_, iri)| !is_blank(iri))
    }

    /// Whether `value` is a keyword in this document.
    pub(crate) fn is_keyword(&self, value: &str) -> bool {
        self.keywords.contains(value)
    }

    /// Stop because `text` would be left out, unless that is allowed.
    pub(crate) fn lose(&self, kind: LossKind, text: &str) -> Expanded<()> {
        match self.data_loss {
            DataLoss::Allow => Ok(()),
            DataLoss::Refuse => Err(Halt::Lost(LostData::new(kind, text))),
        }
    }

    /// As [`Self::lose`], because of the member `name`.
    pub(crate) fn lose_member(&self, kind: LossKind, text: &str, name: &Key) -> Expanded<()> {
        match self.data_loss {
            DataLoss::Allow => Ok(()),
            DataLoss::Refuse => Err(Halt::Lost(LostData::new(kind, text).of_member(name))),
        }
    }

    pub(crate) fn is_1_0(&self) -> bool {
        self.mode == ProcessingMode::JsonLd1_0
    }

    /// A fresh context that keeps only the original base.
    pub(crate) fn reset(&self) -> Self {
        Self::new(
            self.original_base.clone(),
            self.mode,
            self.keywords,
            self.data_loss,
            self.expanded_term_prefixes,
        )
    }
}
