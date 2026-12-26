//! Reads, orders and writes documents.

use std::collections::{BTreeMap, HashSet, hash_map::DefaultHasher};
use std::hash::{Hash, Hasher};
use std::num::NonZeroUsize;
use std::sync::Arc;

use iri_namespace::{PrefixBinding, PrefixLabel, PrefixMap, PrefixResolver, PrefixSource};
use iri_rfc3987::{Iri, IriRef};
use rdf_canonical_form::{DocumentOrder, OrderingLimits, OrderingStage, SubjectTree};
use rdf_jsonld_codec::{
    DecodeError, DocumentError, DocumentPrefixes, DocumentWriter, IntegerForm, JsonLdReader,
    RdfDirection, ReadLimits, ReadOptions,
};
use rdf_structural_model::{BlankNodeId, GraphName, Subject, Term, Triple};
use sort_governor::{SorterConfig, SorterHandle, StaticPressure};

pub fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

/// The statements and prefixes of a document.
#[derive(Clone, Default)]
pub struct Document {
    pub triples: Vec<Triple>,
    pub prefixes: Vec<(String, String)>,
}

impl Document {
    /// A document without named graphs.
    pub async fn read(source: &str) -> Self {
        Self::try_read(source, true)
            .await
            .unwrap_or_else(|error| panic!("{error} in\n{source}"))
    }

    /// The default graph of a document. A triple term is an ordinary value
    /// only with `triple_terms`.
    pub async fn try_read(source: &str, triple_terms: bool) -> Result<Self, DecodeError> {
        let depth = NonZeroUsize::new(ReadLimits::MAX_DEPTH).unwrap();
        let options = ReadOptions {
            base: Some(iri("http://base.example/dir/doc")),
            integers: IntegerForm::Digits,
            rdf_direction: Some(RdfDirection::DirLangString),
            limits: ReadLimits::default().with_max_depth(depth),
            triple_terms,
            ..ReadOptions::new(iri("urn:document"))
        };
        let mut reader = JsonLdReader::new(source.as_bytes(), options)?;
        let mut triples = Vec::new();
        while let Some(quad) = reader.next_quad().await? {
            if matches!(quad.graph(), GraphName::Default) {
                triples.push(quad.triple().clone());
            }
        }
        let prefixes = reader
            .prefixes()
            .map(|(label, namespace)| (label.to_owned(), namespace.to_owned()))
            .collect();
        Ok(Self { triples, prefixes })
    }

    pub fn declare(&mut self, label: &str, namespace: &str) {
        self.prefixes.push((label.to_owned(), namespace.to_owned()));
    }

    /// The document in the canonical layout.
    pub async fn write(&self) -> String {
        self.try_write().await.unwrap()
    }

    pub async fn try_write(&self) -> Result<String, DocumentError> {
        let trees = self.trees().await;
        let mut prefixes = DocumentPrefixes::new(&self.used_prefixes());
        for triple in &self.triples {
            prefixes.observe(triple);
        }
        Self::write_with(&trees, &prefixes)
    }

    pub fn write_with(
        trees: &[SubjectTree],
        prefixes: &DocumentPrefixes,
    ) -> Result<String, DocumentError> {
        let mut writer = DocumentWriter::new(prefixes);
        let mut body = String::new();
        for tree in trees {
            writer.subject(tree)?;
            body += &writer.take();
        }
        Ok([writer.header(), body, writer.footer().to_owned()].concat())
    }

    pub async fn trees(&self) -> Vec<SubjectTree> {
        let sorter = SorterHandle::spawn(
            SorterConfig::default(),
            32,
            Arc::new(StaticPressure::new(64 * 1024 * 1024, 0)),
            std::env::temp_dir(),
        );
        let depth = NonZeroUsize::new(OrderingLimits::MAX_DEPTH).unwrap();
        let limits = OrderingLimits::default().with_depth(depth);
        let mut stage = OrderingStage::open(sorter, DocumentOrder::Form1, limits)
            .await
            .unwrap();
        for triple in &self.triples {
            stage.insert(triple.clone()).await.unwrap();
        }
        let mut graph = stage.finish().await.unwrap();
        let mut trees = Vec::new();
        while let Some(tree) = graph.next_subject().await.unwrap() {
            trees.push(tree);
        }
        trees
    }

    /// The prefixes of the document, and well-known ones for other names.
    pub fn used_prefixes(&self) -> PrefixMap {
        let mut resolver = PrefixResolver::new();
        for (label, namespace) in &self.prefixes {
            let (Ok(label), Ok(namespace)) = (
                PrefixLabel::try_new(label.clone()),
                IriRef::parse_owned(namespace.clone()),
            ) else {
                continue;
            };
            resolver.declare(PrefixSource::Document, PrefixBinding::new(label, namespace));
        }
        for triple in &self.triples {
            DocumentWriter::names(triple, &mut |_, iri| {
                let _ = resolver.offer_for(iri);
            });
        }
        resolver.resolve().to_prefix_map()
    }

    /// Equal for graphs that differ in blank node labels alone, and, but for
    /// contrived graphs, for no others. It shares no code with the writer.
    pub fn fingerprint(&self) -> Vec<u64> {
        let distinct: HashSet<_> = self.triples.iter().collect();
        let mut colors = BTreeMap::<String, u64>::new();
        for _ in 0..distinct.len().min(24) + 2 {
            let mut next = BTreeMap::<String, Vec<u64>>::new();
            for triple in &distinct {
                let hash = Self::hash(triple, &colors);
                let mut note = |node: &BlankNodeId<String>, place: u8| {
                    let mut hasher = DefaultHasher::new();
                    (hash, place).hash(&mut hasher);
                    let hashes = next.entry(node.label().to_owned()).or_default();
                    hashes.push(hasher.finish());
                };
                if let Subject::BlankNode(node) = triple.subject() {
                    note(node, 0);
                }
                if let Term::BlankNode(node) = triple.object() {
                    note(node, 1);
                }
            }
            colors = next
                .into_iter()
                .map(|(node, mut hashes)| {
                    hashes.sort_unstable();
                    let mut hasher = DefaultHasher::new();
                    hashes.hash(&mut hasher);
                    (node, hasher.finish())
                })
                .collect();
        }
        let mut hashes: Vec<_> = distinct
            .iter()
            .map(|triple| Self::hash(triple, &colors))
            .collect();
        hashes.sort_unstable();
        hashes
    }

    fn hash(triple: &Triple, colors: &BTreeMap<String, u64>) -> u64 {
        let color = |node: &BlankNodeId<String>| colors.get(node.label()).copied().unwrap_or(0);
        let mut hasher = DefaultHasher::new();
        match triple.subject() {
            Subject::BlankNode(node) => (0, color(node)).hash(&mut hasher),
            other => other.hash(&mut hasher),
        }
        triple.predicate().hash(&mut hasher);
        match triple.object() {
            Term::BlankNode(node) => (0, color(node)).hash(&mut hasher),
            other => other.hash(&mut hasher),
        }
        hasher.finish()
    }
}
