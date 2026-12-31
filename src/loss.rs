//! What a document says that its RDF statements would leave out.

use std::fmt;

use rdf_structural_model::DocumentPosition;

use crate::expand::iri::has_scheme;
use crate::json::Key;

/// What reading does with a part of the document that JSON-LD 1.1 tells a
/// processor to leave out of the RDF dataset without a word.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DataLoss {
    /// Leave it out, as the JSON-LD 1.1 algorithms prescribe.
    /// [`crate::JsonLdReader::next_loss`] tells what, for all kinds but
    /// [`LossKind::EmptyGraph`].
    #[default]
    Allow,
    /// Stop with [`crate::DecodeError::DataLoss`]. For one kind,
    /// [`LossKind::InvalidBase`], it is the error of the specification.
    ///
    /// A member that the context maps to `null` is not a loss: that is how a
    /// document marks what is not RDF. A member that the context does not
    /// mention is one. An index is not data either;
    /// [`crate::ReadOptions::ignored_indexes`] counts those.
    Refuse,
    /// As [`DataLoss::Refuse`], but leave out what is of one of these kinds.
    /// [`crate::JsonLdReader::next_loss`] tells of them as with
    /// [`DataLoss::Allow`].
    ///
    /// ```
    /// use rdf_jsonld_codec::{DataLoss, LossKind, LossKinds};
    ///
    /// // Ordinary JSON may have members that are not data.
    /// let data_loss = DataLoss::RefuseExcept(LossKinds::from([LossKind::UnmappedMember]));
    /// # let _ = data_loss;
    /// ```
    RefuseExcept(LossKinds),
}

impl DataLoss {
    /// Refuse what is of one of these kinds, and leave out all else. A kind
    /// that a later version of this crate adds is left out as well.
    ///
    /// ```
    /// use rdf_jsonld_codec::{DataLoss, LossKind, LossKinds};
    ///
    /// let kinds = LossKinds::from([LossKind::MissingLanguage, LossKind::RoundedInteger]);
    /// let data_loss = DataLoss::refuse_only(kinds);
    /// # let _ = data_loss;
    /// ```
    #[must_use]
    pub const fn refuse_only(kinds: LossKinds) -> Self {
        Self::RefuseExcept(kinds.others())
    }

    /// Whether a loss of `kind` stops the reader.
    pub(crate) const fn refuses(self, kind: LossKind) -> bool {
        match self {
            Self::Allow => false,
            Self::Refuse => true,
            Self::RefuseExcept(allowed) => !allowed.contains(kind),
        }
    }

    /// Whether some kind of loss may stop the reader.
    pub(crate) const fn may_refuse(self) -> bool {
        !matches!(self, Self::Allow)
    }
}

/// A set of [`LossKind`]s.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct LossKinds(u32);

impl LossKinds {
    /// The set without a kind.
    pub const NONE: Self = Self(0);

    /// This set and `kind`.
    #[must_use]
    pub const fn with(self, kind: LossKind) -> Self {
        Self(self.0 | Self::bit(kind))
    }

    /// Whether `kind` is in the set.
    #[must_use]
    pub const fn contains(self, kind: LossKind) -> bool {
        self.0 & Self::bit(kind) != 0
    }

    /// The kinds that are not in the set.
    const fn others(self) -> Self {
        Self(!self.0 & ((1 << LossKind::ALL.len()) - 1))
    }

    const fn bit(kind: LossKind) -> u32 {
        1 << kind as u32
    }
}

impl FromIterator<LossKind> for LossKinds {
    fn from_iter<I: IntoIterator<Item = LossKind>>(kinds: I) -> Self {
        kinds.into_iter().fold(Self::NONE, Self::with)
    }
}

impl<const N: usize> From<[LossKind; N]> for LossKinds {
    fn from(kinds: [LossKind; N]) -> Self {
        kinds.into_iter().collect()
    }
}

impl fmt::Debug for LossKinds {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kinds = LossKind::ALL.iter().filter(|kind| self.contains(**kind));
        formatter.debug_set().entries(kinds).finish()
    }
}

/// The kind of thing a statement could not be made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LossKind {
    /// A name in the form of a keyword that JSON-LD 1.1 does not define, such
    /// as `@triple`, `@reifies` or `@annotation`, or a keyword that has no
    /// meaning in its place.
    Keyword,
    /// An IRI reference that is still relative: there is no base IRI.
    RelativeIri,
    /// Text that is not an IRI.
    InvalidIri,
    /// A `@base` in a context that does not give an IRI. Relative IRIs then
    /// have no base, and each is a loss too. [`LostData::text`] is the
    /// value as the document has it.
    ///
    /// Only where [`DataLoss`] allows it: otherwise, and in
    /// [`crate::ReadOptions::expand_context`], it is an error with
    /// [`crate::JsonLdErrorCode::InvalidBaseIri`].
    InvalidBase,
    /// A term that [`crate::ReadOptions::ignore_invalid_terms`] reads as null.
    /// [`LostData::text`] is the term.
    InvalidTerm,
    /// Text that is not a language tag.
    InvalidLanguage,
    /// A value of type `rdf:langString` or `rdf:dirLangString`, which need a
    /// language, and there is none. [`LostData::text`] is the value.
    MissingLanguage,
    /// A base direction that [`crate::ReadOptions::rdf_direction`] cannot
    /// express for this value.
    Direction,
    /// A blank node in the place of a predicate.
    BlankPredicate,
    /// A value or list that is not the value of a property.
    FreeFloating,
    /// An integer that JSON-LD's number conversion would round.
    RoundedInteger,
    /// A member name that its object repeats; only the last would count.
    RepeatedMember,
    /// A member name that the context does not map to an IRI, most often a
    /// misspelt term. Mapping it to `null` tells that it is not RDF.
    UnmappedMember,
    /// A named graph without a statement of its own. RDF quads name a graph
    /// only in its statements.
    ///
    /// The statements can be in any node object with the same `@id`, so this
    /// is found at the end of the document. In one with more than 65,536 named
    /// graphs an empty part is also refused if the reader no longer knows that
    /// it has read statements of that graph.
    EmptyGraph,
}

impl LossKind {
    pub(crate) const ALL: [Self; 14] = [
        Self::Keyword,
        Self::RelativeIri,
        Self::InvalidIri,
        Self::InvalidBase,
        Self::InvalidTerm,
        Self::InvalidLanguage,
        Self::MissingLanguage,
        Self::Direction,
        Self::BlankPredicate,
        Self::FreeFloating,
        Self::RoundedInteger,
        Self::RepeatedMember,
        Self::UnmappedMember,
        Self::EmptyGraph,
    ];

    /// What the offending text is, for a message.
    const fn describe(self) -> &'static str {
        match self {
            Self::Keyword => "a keyword that JSON-LD 1.1 does not support here",
            Self::RelativeIri => "a relative IRI, and there is no base IRI",
            Self::InvalidIri => "not a valid IRI",
            Self::InvalidBase => "not a valid base IRI",
            Self::InvalidTerm => "a term without a valid IRI, which is ignored",
            Self::InvalidLanguage => "not a valid language tag",
            Self::MissingLanguage => "a language-tagged string without a language",
            Self::Direction => "a base direction that cannot be kept",
            Self::BlankPredicate => "a blank node used as a predicate",
            Self::FreeFloating => "not the value of a property",
            Self::RoundedInteger => "an integer that would be rounded; write it as a string",
            Self::RepeatedMember => "a member that its object repeats",
            Self::UnmappedMember => {
                "a member that the context does not map; map it to an IRI or to null"
            }
            Self::EmptyGraph => "a named graph without statements",
        }
    }
}

/// A part of the document that its RDF statements would leave out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostData {
    kind: LossKind,
    text: String,
    position: Option<DocumentPosition>,
}

impl LostData {
    /// Most bytes of the document that a message repeats.
    const MAX_TEXT: usize = 256;

    pub(crate) fn new(kind: LossKind, text: impl AsRef<str>) -> Self {
        let text = text.as_ref();
        Self {
            kind,
            text: text[..text.floor_char_boundary(Self::MAX_TEXT)].to_owned(),
            position: None,
        }
    }

    /// This loss, of the member `name` or its value.
    pub(crate) fn of_member(mut self, name: &Key) -> Self {
        self.position = name.place();
        self
    }

    /// This loss, of the value at `position`.
    pub(crate) const fn at(mut self, position: DocumentPosition) -> Self {
        self.position = Some(position);
        self
    }

    /// As [`Self::of_member`], if the member is known.
    pub(crate) fn of(self, name: Option<&Key>) -> Self {
        match name {
            Some(name) => self.of_member(name),
            None => self,
        }
    }

    /// The loss of a reference that is not an absolute IRI.
    pub(crate) fn reference(text: &str) -> Self {
        let kind = if has_scheme(text) {
            LossKind::InvalidIri
        } else {
            LossKind::RelativeIri
        };
        Self::new(kind, text)
    }

    #[must_use]
    pub const fn kind(&self) -> LossKind {
        self.kind
    }

    /// Where the name of the lost member starts, or the rounded integer.
    /// `None` for a loss that is found by neither, and where the reader keeps
    /// no places of names, as with [`DataLoss::Allow`]. After an error
    /// [`crate::JsonLdReader::error_position`] then tells how far the document
    /// was read, and otherwise [`crate::JsonLdReader::position`].
    #[must_use]
    pub const fn position(&self) -> Option<DocumentPosition> {
        self.position
    }

    /// The offending text of the document, or the keyword it belongs to. Text
    /// of more than 256 bytes is cut off there, between two characters.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

impl fmt::Display for LostData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:?} is {}", self.text, self.kind.describe())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_set_has_the_kinds_that_were_put_in() {
        for (place, kind) in LossKind::ALL.into_iter().enumerate() {
            assert_eq!(kind as usize, place, "{kind:?}");
            let set = LossKinds::from([kind]);
            assert_eq!(format!("{set:?}"), format!("{{{kind:?}}}"));
            for other in LossKind::ALL {
                assert_eq!(set.contains(other), other == kind);
                assert!(DataLoss::Refuse.refuses(other));
                assert!(!DataLoss::Allow.refuses(other));
                assert_eq!(DataLoss::RefuseExcept(set).refuses(other), other != kind);
                assert_eq!(DataLoss::refuse_only(set).refuses(other), other == kind);
            }
        }
        assert_eq!(LossKinds::default(), LossKinds::NONE);
        assert_eq!(LossKinds::NONE.others(), LossKinds::from(LossKind::ALL));
    }
}
