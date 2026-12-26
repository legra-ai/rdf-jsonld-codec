//! The active context threaded through expansion.

use std::collections::BTreeMap;
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::previous::Previous;
use super::term::{Direction, TermDefinition};
use crate::expand::halt::{Expanded, Halt};
use crate::expand::iri::{KeywordSet, is_blank};
use crate::json::Key;
use crate::loss::{DataLoss, LossKind, LostData};
use crate::reader::ProcessingMode;

/// Mapping state for expansion of one document.
#[derive(Debug, Clone)]
pub(crate) struct ActiveContext {
    pub(crate) base: Option<Iri<String>>,
    pub(crate) original_base: Option<Iri<String>>,
    pub(crate) vocab: Option<String>,
    pub(crate) language: Option<String>,
    pub(crate) direction: Option<Direction>,
    // bounded: by `ReadLimits::max_context_terms`.
    // Definitions are shared, so a B-tree node holds pointers, not the
    // definitions themselves.
    pub(crate) terms: Arc<BTreeMap<String, Arc<TermDefinition>>>,
    pub(crate) previous: Previous,
    pub(crate) mode: ProcessingMode,
    pub(crate) keywords: KeywordSet,
    pub(crate) data_loss: DataLoss,
    /// Whether a term needs no simple definition to be a prefix.
    pub(crate) expanded_term_prefixes: bool,
}

impl ActiveContext {
    pub(crate) fn new(
        base: Option<Iri<String>>,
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
            terms: Arc::default(),
            previous: Previous::default(),
            mode,
            keywords,
            data_loss,
            expanded_term_prefixes,
        }
    }

    pub(crate) fn term(&self, name: &str) -> Option<&TermDefinition> {
        self.terms.get(name).map(|definition| &**definition)
    }

    /// The terms that may be the prefix of a compact IRI, with their IRIs,
    /// in label order.
    pub(crate) fn prefixes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.terms
            .iter()
            .filter(|(_, definition)| definition.prefix)
            .filter_map(|(label, definition)| Some((label.as_str(), definition.iri.as_deref()?)))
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

    pub(crate) fn has_protected_terms(&self) -> bool {
        self.terms.values().any(|definition| definition.protected)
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
