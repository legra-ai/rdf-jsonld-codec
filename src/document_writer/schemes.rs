//! [`IriSchemes`] — the first words of the IRIs in a graph.

use std::collections::BTreeSet;

use rdf_structural_model::{Subject, Triple};

use super::DocumentWriter;

/// Collects the schemes of the IRIs that a document shows, such as `geo` in
/// `geo:52.1,4.9`, before its prefixes are known. Give them to
/// [`DocumentPrefixes::with_schemes`](crate::DocumentPrefixes::with_schemes).
///
/// An IRI such as `http://…` is left out, because JSON-LD never takes it for a
/// name with a prefix.
#[derive(Debug, Clone, Default)]
pub struct IriSchemes {
    // bounded: `Self::MOST` schemes of `Self::LONGEST` bytes.
    found: BTreeSet<String>,
    is_too_many: bool,
}

impl IriSchemes {
    /// Nobody has as many prefixes.
    const MOST: usize = 4096;
    /// No prefix is as long.
    const LONGEST: usize = 256;

    /// Note the IRIs of a statement.
    pub fn observe(&mut self, triple: &Triple) {
        DocumentWriter::names(triple, &mut |_, iri| self.see(iri.as_str()));
    }

    /// Note the name of a graph.
    pub fn observe_graph(&mut self, name: &Subject) {
        if let Subject::Iri(iri) = name {
            self.see(iri.as_str());
        }
    }

    pub(super) fn see(&mut self, iri: &str) {
        if let Some(scheme) = Self::of(iri) {
            self.note(scheme);
        }
    }

    fn note(&mut self, scheme: &str) {
        if self.is_too_many || scheme.len() > Self::LONGEST || self.found.contains(scheme) {
            return;
        }
        if self.found.len() == Self::MOST {
            // Which ones came first must not make a difference.
            self.found.clear();
            self.is_too_many = true;
        } else {
            self.found.insert(scheme.to_owned());
        }
    }

    /// What JSON-LD would take for a prefix at the start of `iri`.
    pub(super) fn of(iri: &str) -> Option<&str> {
        let (scheme, rest) = iri.split_once(':')?;
        (!rest.starts_with("//")).then_some(scheme)
    }

    /// Whether `label` can be the scheme of an IRI. If there were too many of
    /// them to note, every label can.
    pub(super) fn has(&self, label: &str) -> bool {
        self.is_too_many || self.found.contains(label)
    }

    pub(super) fn found(&self) -> impl Iterator<Item = &str> {
        self.found.iter().map(String::as_str)
    }

    pub(super) fn add(&mut self, other: &Self) {
        if other.is_too_many {
            self.found.clear();
            self.is_too_many = true;
        }
        for scheme in &other.found {
            self.note(scheme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::IriSchemes;

    #[test]
    fn too_many_schemes_are_the_same_in_every_order() {
        let of = |numbers: &mut dyn Iterator<Item = usize>| {
            let mut schemes = IriSchemes::default();
            numbers.for_each(|number| schemes.see(&format!("s{number}:x")));
            schemes
        };
        let all = of(&mut (0..IriSchemes::MOST));
        assert_eq!(all.found().count(), IriSchemes::MOST);
        assert!(all.has("s0") && !all.has("x"));
        for mut many in [
            of(&mut (0..=IriSchemes::MOST)),
            of(&mut (0..=IriSchemes::MOST).rev()),
        ] {
            assert_eq!(many.found().count(), 0);
            assert!(many.has("x"));
            many.add(&all);
            assert_eq!(many.found().count(), 0);
        }
        let mut more = all.clone();
        more.add(&all);
        assert_eq!(more.found().count(), IriSchemes::MOST);
        more.see("http://e.example/");
        assert!(!more.has("http"));
        more.see("new:x");
        assert!(more.has("x"));
    }
}
