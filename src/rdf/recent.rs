//! The language tag and datatype that were used last.

use iri_rfc3987::Iri;
use rdf_structural_model::LanguageTag;

/// The most recent language tag and datatype, which value objects of one
/// property repeat; reusing them skips parsing.
#[derive(Debug, Clone, Default)]
pub(super) struct Recent {
    tag: Option<(String, LanguageTag)>,
    datatype: Option<Iri<String>>,
}

impl Recent {
    /// Make the language tag `text` the most recent one, if it is well formed.
    pub(super) fn tag(&mut self, text: &str) -> bool {
        if !matches!(&self.tag, Some((seen, _)) if seen == text) {
            let Ok(tag) = LanguageTag::try_new(text.to_owned()) else {
                return false;
            };
            self.tag = Some((text.to_owned(), tag));
        }
        true
    }

    /// Make the datatype `text` the most recent one, if it is an IRI.
    pub(super) fn datatype(&mut self, text: &str) -> bool {
        if !matches!(&self.datatype, Some(seen) if seen.as_str() == text) {
            let Ok(iri) = Iri::parse_owned(text.to_owned()) else {
                return false;
            };
            self.datatype = Some(iri);
        }
        true
    }

    pub(super) fn last_tag(&self) -> &LanguageTag {
        &self.tag.as_ref().expect("a recent language").1
    }

    pub(super) fn last_datatype(&self) -> &Iri<String> {
        self.datatype.as_ref().expect("a recent datatype")
    }
}
