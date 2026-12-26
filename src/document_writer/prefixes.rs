//! [`DocumentPrefixes`] — labels that JSON-LD reads as they are meant.

use std::collections::BTreeSet;

use iri_namespace::{PrefixBinding, PrefixLabel, PrefixMap};
use iri_rfc3987::Iri;
use rdf_structural_model::Triple;

use super::DocumentWriter;

/// The prefixes that a document may declare in its `@context`.
///
/// JSON-LD differs from Turtle in two ways. A term cannot be empty, so the
/// empty prefix becomes `ns`. And in an IRI such as `geo:52.1,4.9` a prefix
/// `geo` would replace the scheme, so in a document with such an IRI that
/// prefix gets a number, as in `geo1`. For the latter, show every statement to
/// [`Self::observe`] before you make the [`DocumentWriter`].
#[derive(Debug, Clone)]
pub struct DocumentPrefixes {
    declared: PrefixMap,
    /// The labels that are also the scheme of an IRI.
    // bounded: some of the declared labels.
    schemes: BTreeSet<String>,
}

impl DocumentPrefixes {
    /// What the empty prefix is called.
    const EMPTY: &str = "ns";

    /// The prefixes that the document may use.
    #[must_use]
    pub fn new(prefixes: &PrefixMap) -> Self {
        let mut found = Self {
            declared: prefixes.clone(),
            schemes: BTreeSet::new(),
        };
        // The context has the namespaces, and expands them too.
        for binding in prefixes.iter() {
            found.see(binding.namespace().as_str());
        }
        found
    }

    /// Note the IRIs of a statement of the graph.
    pub fn observe(&mut self, triple: &Triple) {
        DocumentWriter::names(triple, &mut |_, iri: &Iri<String>| self.see(iri.as_str()));
    }

    fn see(&mut self, iri: &str) {
        if let Some(label) = Self::prefix_in(&self.declared, iri)
            && !self.schemes.contains(label)
        {
            self.schemes.insert(label.to_owned());
        }
    }

    /// The label among `prefixes` that an absolute `iri` seems to begin with.
    /// JSON-LD never takes `http://…` for a name.
    pub(super) fn prefix_in<'a>(prefixes: &'a PrefixMap, iri: &str) -> Option<&'a str> {
        let (scheme, rest) = iri.split_once(':')?;
        if rest.starts_with("//") {
            return None;
        }
        prefixes.get(scheme).map(|binding| binding.label().as_str())
    }

    /// The prefixes with the labels that the document gives them.
    pub(super) fn resolve(&self) -> PrefixMap {
        // bounded: the declared prefixes.
        let mut labels: BTreeSet<String> = self
            .declared
            .iter()
            .map(|binding| binding.label().as_str().to_owned())
            .collect();
        let mut resolved = PrefixMap::default();
        for binding in self.declared.in_block_order() {
            let label = binding.label().as_str();
            let binding = if label.is_empty() {
                // One with a name of its own is as good.
                let is_named = |other: &PrefixBinding| {
                    !other.label().as_str().is_empty()
                        && other.namespace().as_str() == binding.namespace().as_str()
                };
                if self.declared.iter().any(is_named) {
                    continue;
                }
                Self::renamed(binding, Self::EMPTY.to_owned(), &mut labels)
            } else if self.schemes.contains(label) {
                Self::renamed(binding, format!("{label}1"), &mut labels)
            } else {
                PrefixBinding::new(binding.label().clone(), binding.namespace().clone())
            };
            resolved
                .declare_binding(binding)
                .expect("the labels are distinct");
        }
        resolved
    }

    /// `binding` as `label`, or with the first number that is free.
    fn renamed(
        binding: &PrefixBinding,
        label: String,
        labels: &mut BTreeSet<String>,
    ) -> PrefixBinding {
        let stem = label.trim_end_matches('1').to_owned();
        let label = std::iter::once(label)
            .chain((1_u64..).map(|number| format!("{stem}{number}")))
            .find(|label| !labels.contains(label))
            .expect("there are more numbers than labels");
        labels.insert(label.clone());
        let label = PrefixLabel::try_new(label).expect("a label with a number is a label");
        PrefixBinding::new(label, binding.namespace().clone())
    }
}
