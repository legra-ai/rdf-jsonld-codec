//! Conversion of expanded value objects to RDF literals.

use iri_rfc3987::Iri;
use rdf_structural_model::{LanguageTag, Literal};

use super::number::{canonical_double, canonical_integer, is_double};
use crate::jcs::JsonLiteralForm;
use crate::json::{JsonObject, JsonValue, MemberOrder};
use crate::writer::RdfDirection;

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const RDF_JSON: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON";
const I18N: &str = "https://www.w3.org/ns/i18n#";

/// How value objects become literals.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LiteralPolicy {
    pub(crate) rdf_direction: Option<RdfDirection>,
    pub(crate) json: JsonLiteralForm,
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
    pub(crate) fn convert(&self, value: &JsonObject) -> Converted {
        let Some(raw) = value.get("@value") else {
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
            JsonValue::Boolean(flag) => (flag.to_string(), "boolean"),
            JsonValue::Number(number)
                if is_double(*number) || datatype == Some(&format!("{XSD}double")) =>
            {
                (canonical_double(*number), "double")
            }
            JsonValue::Number(number) => (canonical_integer(*number), "integer"),
            JsonValue::String(text) => (text.clone(), "string"),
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
        typed(lexical, &format!("{XSD}{default_type}"))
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
