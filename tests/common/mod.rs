//! Test-only dataset comparison up to blank-node renaming.

#![allow(dead_code)]

pub mod indexed;
pub mod writing;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};

use iri_rfc3987::Iri;
use rdf_line_codec::{LineSyntax, RdfVersion};
use rdf_structural_model::{
    GeneralizedGraphName, GeneralizedQuad, GeneralizedTerm, GraphName, Literal, LiteralFacets,
    Quad, Subject, Term,
};

/// Prefix that smuggles a generalized blank predicate through N-Quads.
const GENERALIZED: &str = "urn:x-test-generalized-blank:";

/// A comparison term; blank labels are local to their dataset.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Iri(String),
    Blank(String),
    Literal(String, String, Option<String>),
    Default,
}

pub type Statement = [Key; 4];

/// A set of statements.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Dataset(pub BTreeSet<Statement>);

impl Key {
    fn literal(literal: &Literal) -> Self {
        let language = match literal.metadata().facets() {
            LiteralFacets::Language(tag) => Some(tag.as_str().to_ascii_lowercase()),
            LiteralFacets::Directional { .. } => panic!("unexpected directional literal"),
            LiteralFacets::None => None,
        };
        Self::Literal(
            literal.lexical().to_owned(),
            literal.metadata().datatype().as_str().to_owned(),
            language,
        )
    }

    fn iri(iri: &Iri<String>) -> Self {
        match iri.as_str().strip_prefix(GENERALIZED) {
            Some(label) => Self::Blank(label.to_owned()),
            None => Self::Iri(iri.as_str().to_owned()),
        }
    }

    fn generalized(term: &GeneralizedTerm) -> Self {
        match term {
            GeneralizedTerm::Iri(iri) => Self::iri(iri),
            GeneralizedTerm::BlankNode(id) => Self::Blank(id.label().to_owned()),
            GeneralizedTerm::Literal(literal) => Self::literal(literal),
            GeneralizedTerm::Triple(_) => panic!("unexpected triple term"),
            GeneralizedTerm::Extension(never) => match *never {},
        }
    }

    fn is_blank(&self) -> bool {
        matches!(self, Self::Blank(_))
    }
}

impl Dataset {
    /// Parse N-Quads with the sibling line codec. A blank-node predicate,
    /// which N-Quads cannot carry, is rewritten to a marker IRI first.
    pub fn parse_nquads(bytes: &[u8]) -> Self {
        let scope = Iri::parse_owned("urn:test:expected".to_owned()).unwrap();
        let syntax = LineSyntax::new(scope, RdfVersion::V12, 32);
        let text = std::str::from_utf8(bytes).unwrap();
        let mut dataset = Self::default();
        for line in text.lines() {
            let line = generalize_predicate(line);
            if let Some(quad) = syntax.parse_nquad(line.as_bytes()).unwrap() {
                dataset.insert_quad(&quad);
            }
        }
        dataset
    }

    pub fn insert_quad(&mut self, quad: &Quad) {
        let triple = quad.triple();
        let subject = match triple.subject() {
            Subject::Iri(iri) => Key::iri(iri),
            Subject::BlankNode(id) => Key::Blank(id.label().to_owned()),
            Subject::Extension(never) => match *never {},
        };
        let object = match triple.object() {
            Term::Iri(iri) => Key::iri(iri),
            Term::BlankNode(id) => Key::Blank(id.label().to_owned()),
            Term::Literal(literal) => Key::literal(literal),
            Term::Triple(_) => panic!("unexpected triple term"),
            Term::Extension(never) => match *never {},
        };
        let graph = match quad.graph() {
            GraphName::Default => Key::Default,
            GraphName::Iri(iri) => Key::iri(iri),
            GraphName::BlankNode(id) => Key::Blank(id.label().to_owned()),
            GraphName::Extension(never) => match *never {},
        };
        self.0
            .insert([subject, Key::iri(triple.predicate()), object, graph]);
    }

    pub fn insert_generalized(&mut self, quad: &GeneralizedQuad) {
        let triple = quad.triple();
        let graph = match quad.graph() {
            GeneralizedGraphName::Default => Key::Default,
            GeneralizedGraphName::Term(term) => Key::generalized(term),
        };
        self.0.insert([
            Key::generalized(triple.subject()),
            Key::generalized(triple.predicate()),
            Key::generalized(triple.object()),
            graph,
        ]);
    }

    /// Equality up to a bijective renaming of blank nodes.
    pub fn isomorphic(&self, other: &Self) -> bool {
        if self.0.len() != other.0.len() {
            return false;
        }
        let left = self.colors();
        let right = other.colors();
        let mut left_classes: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
        for (blank, color) in &left {
            left_classes.entry(*color).or_default().push(blank);
        }
        let mut right_classes: BTreeMap<u64, Vec<&str>> = BTreeMap::new();
        for (blank, color) in &right {
            right_classes.entry(*color).or_default().push(blank);
        }
        let sizes = |classes: &BTreeMap<u64, Vec<&str>>| {
            classes
                .iter()
                .map(|(color, items)| (*color, items.len()))
                .collect::<Vec<_>>()
        };
        if sizes(&left_classes) != sizes(&right_classes) {
            return false;
        }
        let mut order: Vec<&str> = left.keys().map(String::as_str).collect();
        order.sort_by_key(|blank| left_classes[&left[*blank]].len());
        let mut mapping = HashMap::new();
        let mut used = BTreeSet::new();
        self.assign(
            other,
            &order,
            &left,
            &right_classes,
            &mut mapping,
            &mut used,
        )
    }

    fn assign<'a>(
        &self,
        other: &Self,
        order: &[&'a str],
        colors: &HashMap<String, u64>,
        candidates: &BTreeMap<u64, Vec<&'a str>>,
        mapping: &mut HashMap<&'a str, &'a str>,
        used: &mut BTreeSet<&'a str>,
    ) -> bool {
        let Some((blank, rest)) = order.split_first() else {
            return self.maps_onto(other, mapping, true);
        };
        for candidate in &candidates[&colors[*blank]] {
            if used.contains(candidate) {
                continue;
            }
            mapping.insert(blank, candidate);
            used.insert(candidate);
            if self.maps_onto(other, mapping, false)
                && self.assign(other, rest, colors, candidates, mapping, used)
            {
                return true;
            }
            mapping.remove(blank);
            used.remove(candidate);
        }
        false
    }

    fn maps_onto(&self, other: &Self, mapping: &HashMap<&str, &str>, complete: bool) -> bool {
        self.0.iter().all(|statement| {
            let mut mapped = statement.clone();
            for key in &mut mapped {
                if let Key::Blank(label) = key {
                    match mapping.get(label.as_str()) {
                        Some(target) => *label = (*target).to_owned(),
                        None if complete => return false,
                        None => return true,
                    }
                }
            }
            other.0.contains(&mapped)
        })
    }

    /// Iterated refinement of blank-node colors by their neighbourhoods.
    fn colors(&self) -> HashMap<String, u64> {
        let mut colors: HashMap<String, u64> = HashMap::new();
        for statement in &self.0 {
            for key in statement {
                if let Key::Blank(label) = key {
                    colors.insert(label.clone(), 0);
                }
            }
        }
        let mut classes = 1;
        for _ in 0..=colors.len() {
            let mut signatures: HashMap<String, Vec<u64>> = HashMap::new();
            for statement in &self.0 {
                for (position, key) in statement.iter().enumerate() {
                    let Key::Blank(label) = key else { continue };
                    let mut hasher = DefaultHasher::new();
                    position.hash(&mut hasher);
                    for other in statement {
                        match other {
                            Key::Blank(neighbour) => colors[neighbour].hash(&mut hasher),
                            plain => plain.hash(&mut hasher),
                        }
                    }
                    signatures
                        .entry(label.clone())
                        .or_default()
                        .push(hasher.finish());
                }
            }
            for (label, mut signature) in signatures {
                signature.sort_unstable();
                let mut hasher = DefaultHasher::new();
                colors[&label].hash(&mut hasher);
                signature.hash(&mut hasher);
                colors.insert(label, hasher.finish());
            }
            let count = colors.values().collect::<BTreeSet<_>>().len();
            if count == classes {
                break;
            }
            classes = count;
        }
        colors
    }

    pub fn has_blank(&self) -> bool {
        self.0
            .iter()
            .any(|statement| statement.iter().any(Key::is_blank))
    }
}

/// Rewrite `_:x _:p ...` so that the blank predicate parses as an IRI.
fn generalize_predicate(line: &str) -> String {
    let mut parts = line.splitn(3, ' ');
    let (Some(subject), Some(predicate), Some(rest)) = (parts.next(), parts.next(), parts.next())
    else {
        return line.to_owned();
    };
    match predicate.strip_prefix("_:") {
        Some(label) => format!("{subject} <{GENERALIZED}{label}> {rest}"),
        None => line.to_owned(),
    }
}

/// Parse N-Quads into shared model quads with the given blank-node scope.
pub fn nquads(bytes: &[u8], scope: &str) -> Vec<Quad> {
    let syntax = LineSyntax::new(
        Iri::parse_owned(scope.to_owned()).unwrap(),
        RdfVersion::V12,
        32,
    );
    std::str::from_utf8(bytes)
        .unwrap()
        .lines()
        .filter_map(|line| syntax.parse_nquad(line.as_bytes()).unwrap())
        .collect()
}

/// Read a JSON-LD document with the native reader into a comparable set.
pub async fn jsonld_dataset(bytes: &[u8]) -> Dataset {
    let options = rdf_jsonld_codec::ReadOptions {
        form: rdf_jsonld_codec::InputForm::General,
        processing_mode: rdf_jsonld_codec::ProcessingMode::JsonLd1_1,
        scope: Iri::parse_owned("urn:test:jsonld".to_owned()).unwrap(),
        base: None,
        max_bytes: 1 << 24,
        max_quads: 1 << 24,
        json_literals: rdf_jsonld_codec::JsonLiteralForm::Engine,
        integers: rdf_jsonld_codec::IntegerForm::Double,
        rdf_direction: None,
        expand_context: None,
        produce_generalized_rdf: false,
        triple_terms: false,
        expanded_term_prefixes: false,
        rdflib_scoped_contexts: false,
        ignore_null_datatypes: false,
        data_loss: rdf_jsonld_codec::DataLoss::Allow,
        ignored_indexes: false,
        ignore_invalid_terms: false,
        limits: rdf_jsonld_codec::ReadLimits::default(),
    };
    let mut reader = rdf_jsonld_codec::JsonLdReader::new(bytes, options).unwrap();
    let mut dataset = Dataset::default();
    while let Some(quad) = reader.next_quad().await.unwrap() {
        dataset.insert_quad(&quad);
    }
    dataset
}
