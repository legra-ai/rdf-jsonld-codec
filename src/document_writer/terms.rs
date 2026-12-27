//! [`TermWriter`] — names and literals.

use std::collections::BTreeSet;

use iri_namespace::{Abbreviation, AbbreviationPolicy, NameSyntax, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::{Literal, LiteralFacets};

use super::layout::{Container, Token};
use super::{DocumentError, DocumentPrefixes};

/// Writes terms with the prefixes of a document.
#[derive(Debug)]
pub(super) struct TermWriter {
    prefixes: PrefixMap,
    // bounded: some of the declared prefixes.
    used: BTreeSet<String>,
}

impl TermWriter {
    pub(super) const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
    pub(super) const RDF_NIL: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";
    pub(super) const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";
    const XSD_BOOLEAN: &str = "http://www.w3.org/2001/XMLSchema#boolean";
    const XSD_INTEGER: &str = "http://www.w3.org/2001/XMLSchema#integer";
    /// Below this, 2^53, every reader of JSON has the integers exactly.
    const EXACT: u64 = 1 << 53;

    pub(super) const fn new(prefixes: PrefixMap) -> Self {
        Self {
            prefixes,
            used: BTreeSet::new(),
        }
    }

    /// The prefixes that the document has names with, with their namespaces,
    /// by code point.
    pub(super) fn used(&self) -> impl Iterator<Item = (&str, &str)> {
        self.used.iter().filter_map(|label| {
            let binding = self.prefixes.get(label)?;
            Some((label.as_str(), binding.namespace().as_str()))
        })
    }

    pub(super) fn uses(&self, label: &str) -> bool {
        self.used.contains(label)
    }

    /// The name of an IRI, or the IRI itself.
    pub(super) fn iri(&mut self, iri: &Iri<String>) -> Result<String, DocumentError> {
        let name = self.prefixes.abbreviate_with(
            iri,
            NameSyntax::JsonLd,
            AbbreviationPolicy::SplitAtSeparator,
        );
        if let Abbreviation::Prefixed { prefix, local } = &name {
            let prefix = prefix.as_str();
            let name = format!("{prefix}:{}", local.as_str());
            if !self.used.contains(prefix) {
                self.used.insert(prefix.to_owned());
            }
            return Ok(name);
        }
        if let Some(prefix) = DocumentPrefixes::prefix_in(&self.prefixes, iri.as_str()) {
            return Err(DocumentError::SchemeIsPrefix {
                iri: iri.as_str().to_owned(),
                prefix: prefix.to_owned(),
            });
        }
        Ok(iri.as_str().to_owned())
    }

    /// Whether `literal` is a JSON number or Boolean that reads back as the
    /// same literal.
    pub(super) fn is_native(literal: &Literal<String>) -> bool {
        let lexical = literal.lexical();
        match literal.metadata().datatype().as_str() {
            Self::XSD_BOOLEAN => matches!(lexical, "true" | "false"),
            Self::XSD_INTEGER => lexical.parse::<i64>().is_ok_and(|value| {
                value.unsigned_abs() < Self::EXACT && value.to_string() == lexical
            }),
            _ => false,
        }
    }

    /// A literal: a plain value, or an object with `@value`.
    pub(super) fn literal(
        &mut self,
        literal: &Literal<String>,
        put: &mut dyn FnMut(Token),
    ) -> Result<(), DocumentError> {
        if Self::is_native(literal) {
            put(Token::Scalar(literal.lexical().to_owned()));
            return Ok(());
        }
        let datatype = literal.metadata().datatype();
        // In the order of all members: `@value`, `@type`, and the others.
        let mut members = Vec::with_capacity(2);
        match literal.metadata().facets() {
            LiteralFacets::None if datatype.as_str() == Self::XSD_STRING => {
                put(Token::string(literal.lexical()));
                return Ok(());
            }
            LiteralFacets::None => members.push(("@type", self.iri(datatype)?)),
            LiteralFacets::Language(language) => {
                members.push(("@language", language.as_str().to_owned()));
            }
            LiteralFacets::Directional {
                language,
                direction,
            } => {
                members.push(("@direction", direction.as_str().to_owned()));
                members.push(("@language", language.as_str().to_owned()));
            }
        }
        put(Token::Start(Container::Object));
        put(Token::key("@value"));
        put(Token::string(literal.lexical()));
        for (key, value) in members {
            put(Token::key(key));
            put(Token::string(&value));
        }
        put(Token::End);
        Ok(())
    }
}
