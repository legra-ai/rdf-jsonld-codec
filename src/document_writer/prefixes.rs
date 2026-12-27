//! [`DocumentPrefixes`] — labels that JSON-LD reads as they are meant.

use std::collections::{BTreeMap, BTreeSet};

use iri_namespace::{PrefixBinding, PrefixLabel, PrefixMap};
use rdf_structural_model::{Subject, Triple};

#[cfg(doc)]
use super::DocumentWriter;
use super::IriSchemes;

/// The prefixes that a document may declare in its `@context`.
///
/// JSON-LD differs from Turtle in two ways. A term cannot be empty, so the
/// empty prefix becomes `ns`. And in an IRI such as `geo:52.1,4.9` a prefix
/// `geo` would replace the scheme, so in a document with such an IRI that
/// prefix gets a number, as in `geo1`. For the latter, show every statement to
/// [`Self::observe`], and the name of every graph to [`Self::observe_graph`],
/// before you make the [`DocumentWriter`]. If the prefixes are known only after
/// the statements were read, collect the [`IriSchemes`] first, for
/// [`Self::with_schemes`].
#[derive(Debug, Clone)]
pub struct DocumentPrefixes {
    declared: PrefixMap,
    /// The schemes in the document, among them those of the namespaces.
    schemes: IriSchemes,
}

/// The label that the document has for each declared one.
#[derive(Debug, Default)]
pub(super) struct PrefixRenames(BTreeMap<String, String>);

impl PrefixRenames {
    pub(super) fn label(&self, declared: &str) -> Option<&str> {
        self.0.get(declared).map(String::as_str)
    }
}

impl DocumentPrefixes {
    /// What the empty prefix is called.
    const EMPTY: &str = "ns";

    /// The prefixes that the document may use.
    #[must_use]
    pub fn new(prefixes: &PrefixMap) -> Self {
        let mut schemes = IriSchemes::default();
        // The context has the namespaces, and expands them too.
        for binding in prefixes.iter() {
            schemes.see(binding.namespace().as_str());
        }
        Self {
            declared: prefixes.clone(),
            schemes,
        }
    }

    /// Note the IRIs of a statement of the graph.
    pub fn observe(&mut self, triple: &Triple) {
        self.schemes.observe(triple);
    }

    /// Note the name of a graph.
    pub fn observe_graph(&mut self, name: &Subject) {
        self.schemes.observe_graph(name);
    }

    /// Note all `schemes`, as if each statement was observed.
    #[must_use]
    pub fn with_schemes(mut self, schemes: &IriSchemes) -> Self {
        self.schemes.add(schemes);
        self
    }

    /// The label among `prefixes` that an absolute `iri` seems to begin with.
    /// JSON-LD never takes `http://…` for a name.
    pub(super) fn prefix_in<'a>(prefixes: &'a PrefixMap, iri: &str) -> Option<&'a str> {
        prefixes
            .get(IriSchemes::of(iri)?)
            .map(|binding| binding.label().as_str())
    }

    /// The prefixes with the labels that the document gives them.
    pub(super) fn resolve(&self) -> (PrefixMap, PrefixRenames) {
        // bounded: the declared prefixes, and the schemes that were noted.
        let mut labels: BTreeSet<String> = self
            .declared
            .iter()
            .map(|binding| binding.label().as_str())
            .chain(self.schemes.found())
            .map(str::to_owned)
            .collect();
        let mut resolved = PrefixMap::default();
        let mut renames = PrefixRenames::default();
        for binding in self.declared.in_block_order() {
            let label = binding.label().as_str();
            let new = if label.is_empty() {
                // One with a name of its own is as good.
                let is_named = |other: &PrefixBinding| {
                    !other.label().as_str().is_empty()
                        && other.namespace().as_str() == binding.namespace().as_str()
                };
                if self.declared.iter().any(is_named) {
                    continue;
                }
                Self::renamed(binding, Self::EMPTY.to_owned(), &mut labels)
            } else if self.schemes.has(label) {
                Self::renamed(binding, format!("{label}1"), &mut labels)
            } else {
                PrefixBinding::new(binding.label().clone(), binding.namespace().clone())
            };
            let new_label = new.label().as_str().to_owned();
            renames.0.insert(label.to_owned(), new_label);
            resolved
                .declare_binding(new)
                .expect("the labels are distinct");
        }
        (resolved, renames)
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
