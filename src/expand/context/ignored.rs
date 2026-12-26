//! Terms that are ignored because their IRI is invalid.
//!
//! Such a term stays in the context, mapped to null: an undefined one would
//! become a property of the vocabulary, and its compact IRIs would become
//! absolute ones. Neither is what the document says.

use super::define_scope::DefineScope;
use super::iri_expand::Expansion;
use super::term::TermDefinition;
use super::{ActiveContext, ContextProcessor};
use crate::expand::halt::{Expanded, Halt};
use crate::loss::LossKind;

impl ActiveContext {
    /// Whether `value` uses an ignored term, so that it has no meaning.
    pub(crate) fn is_ignored(&self, value: &str, vocab: bool) -> bool {
        matches!(self.classify(value, false, vocab), Expansion::IgnoredTerm)
    }

    /// The kind of loss of a reference that expansion made null.
    pub(crate) fn loss_of_reference(&self, value: &str, vocab: bool) -> LossKind {
        if self.is_ignored(value, vocab) {
            LossKind::InvalidIri
        } else {
            LossKind::Keyword
        }
    }
}

impl ContextProcessor<'_> {
    /// Map a term without a valid IRI to null, if the caller wants that.
    pub(super) fn without_iri(
        &self,
        active: &ActiveContext,
        term: &str,
        simple: bool,
        definition: &mut TermDefinition,
        halt: Halt,
    ) -> Expanded<()> {
        let Halt::Term(error) = halt else {
            return Err(halt);
        };
        if !self.losses.ignores_terms() {
            return Err(Halt::Error(error));
        }
        definition.is_ignored = true;
        // Whether a valid IRI could have made it a prefix.
        definition.prefix = !term.contains([':', '/'])
            && (simple || active.is_1_0() || active.expanded_term_prefixes);
        Ok(())
    }

    /// Tell that `term` is ignored, once for each place that defines it.
    pub(super) fn tell_ignored(&self, scope: &DefineScope<'_>, term: &str) -> Expanded<()> {
        self.losses.ignore_term(term, scope.local.name(term))
    }

    /// The vocabulary mapping that `text` gives.
    pub(super) fn vocabulary(&self, active: &ActiveContext, text: &str) -> Expanded<String> {
        if active.is_ignored(text, true) {
            self.losses.lose_in_context(LossKind::InvalidIri, text)?;
        }
        Ok(active.expand_iri(text, true, true).unwrap_or_default())
    }
}
