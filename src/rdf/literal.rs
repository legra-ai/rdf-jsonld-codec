//! Conversion of expanded value objects to RDF literals.

use iri_rfc3987::Iri;
use rdf_structural_model::{LanguageTag, Literal};

use super::Node;
use super::number::{canonical_double, canonical_integer, is_double};
use crate::jcs::JsonLiteralForm;
use crate::json::{JsonObject, JsonValue, MemberOrder};
use crate::writer::RdfDirection;

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const RDF_JSON: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON";
const I18N: &str = "https://www.w3.org/ns/i18n#";

/// How value objects become literals.
#[derive(Debug, Clone)]
pub(crate) struct LiteralPolicy {
    rdf_direction: Option<RdfDirection>,
    json: JsonLiteralForm,
    datatypes: Datatypes,
    pub(crate) vocabulary: Vocabulary,
}

/// RDF vocabulary nodes used by list and compound literal conversion.
#[derive(Debug, Clone)]
pub(crate) struct Vocabulary {
    pub(crate) kind: Node,
    pub(crate) first: Node,
    pub(crate) rest: Node,
    pub(crate) nil: Node,
    pub(crate) value: Node,
    pub(crate) language: Node,
    pub(crate) direction: Node,
}

impl Vocabulary {
    fn new() -> Self {
        let rdf = |local: &str| {
            Node::Iri(
                Iri::parse_owned(format!("{RDF}{local}")).expect("RDF vocabulary IRIs are valid"),
            )
        };
        Self {
            kind: rdf("type"),
            first: rdf("first"),
            rest: rdf("rest"),
            nil: rdf("nil"),
            value: rdf("value"),
            language: rdf("language"),
            direction: rdf("direction"),
        }
    }
}

/// Datatype IRIs that ToRDF assigns by default, validated once per reader.
#[derive(Debug, Clone)]
struct Datatypes {
    boolean: Iri<String>,
    double: Iri<String>,
    integer: Iri<String>,
    string: Iri<String>,
}

impl Datatypes {
    fn new() -> Self {
        let xsd = |local: &str| {
            Iri::parse_owned(format!("{XSD}{local}")).expect("XSD datatype IRIs are valid")
        };
        Self {
            boolean: xsd("boolean"),
            double: xsd("double"),
            integer: xsd("integer"),
            string: xsd("string"),
        }
    }
}

/// The RDF shape of one value object.
pub(crate) enum Converted {
    Literal(Literal),
    /// A compound literal node: value, optional language and direction.
    Compound {
        lexical: String,
        language: Option<String>,
        direction: String,
    },
    /// The value object has no RDF representation.
    Skip,
}

impl LiteralPolicy {
    pub(crate) fn new(rdf_direction: Option<RdfDirection>, json: JsonLiteralForm) -> Self {
        Self {
            rdf_direction,
            json,
            datatypes: Datatypes::new(),
            vocabulary: Vocabulary::new(),
        }
    }

    pub(crate) fn convert(&self, mut value: JsonObject) -> Converted {
        let Some(raw) = value.remove("@value") else {
            return Converted::Skip;
        };
        let datatype = value.get("@type").and_then(JsonValue::as_str);
        if datatype == Some("@json") {
            let lexical = raw.canonical(MemberOrder::Utf8);
            let lexical = self.json.apply(&lexical).unwrap_or(lexical);
            return typed(lexical, RDF_JSON);
        }
        let language = value.get("@language").and_then(JsonValue::as_str);
        let (lexical, default_type) = match raw {
            JsonValue::Boolean(flag) => (flag.to_string(), &self.datatypes.boolean),
            JsonValue::Number(number)
                if is_double(number) || datatype == Some(self.datatypes.double.as_str()) =>
            {
                (canonical_double(number), &self.datatypes.double)
            }
            JsonValue::Number(number) => (canonical_integer(number), &self.datatypes.integer),
            JsonValue::String(text) => (text, &self.datatypes.string),
            _ => return Converted::Skip,
        };
        if let Some(datatype) = datatype {
            return typed(lexical, datatype);
        }
        if let Some(direction) = value.get("@direction").and_then(JsonValue::as_str) {
            match self.rdf_direction {
                Some(RdfDirection::I18nDatatype) => {
                    let language = language.unwrap_or_default().to_ascii_lowercase();
                    return typed(lexical, &format!("{I18N}{language}_{direction}"));
                }
                Some(RdfDirection::CompoundLiteral) => {
                    return Converted::Compound {
                        lexical,
                        language: language.map(str::to_ascii_lowercase),
                        direction: direction.to_owned(),
                    };
                }
                None => {}
            }
        }
        if let Some(language) = language {
            return match LanguageTag::try_new(language.to_owned()) {
                Ok(tag) => Converted::Literal(Literal::language_tagged(lexical, tag)),
                Err(_) => Converted::Skip,
            };
        }
        match Literal::typed(lexical, default_type.clone()) {
            Ok(literal) => Converted::Literal(literal),
            Err(_) => Converted::Skip,
        }
    }
}

fn typed(lexical: String, datatype: &str) -> Converted {
    let Ok(datatype) = Iri::parse_owned(datatype.to_owned()) else {
        return Converted::Skip;
    };
    match Literal::typed(lexical, datatype) {
        Ok(literal) => Converted::Literal(literal),
        Err(_) => Converted::Skip,
    }
}
