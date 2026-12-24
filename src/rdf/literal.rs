//! Conversion of expanded value objects to RDF literals.

use iri_rfc3987::Iri;
use rdf_structural_model::{BaseDirection, LanguageTag, Literal};

use super::Node;
use super::number::{canonical_double, canonical_integer, is_double};
use crate::jcs::JsonLiteralForm;
use crate::json::{JsonObject, JsonValue, MemberOrder};
use crate::loss::{DataLoss, LossKind, LostData};
use crate::writer::RdfDirection;

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const RDF_JSON: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON";
const I18N: &str = "https://www.w3.org/ns/i18n#";

/// How value objects become literals.
#[derive(Debug, Clone)]
pub(crate) struct LiteralPolicy {
    rdf_direction: Option<RdfDirection>,
    data_loss: DataLoss,
    json: JsonLiteralForm,
    pub(super) constants: Constants,
    recent: Recent,
}

/// The most recent language tag and datatype, which value objects of one
/// property repeat; reusing them skips parsing.
#[derive(Debug, Clone, Default)]
struct Recent {
    tag: Option<(String, LanguageTag)>,
    datatype: Option<(String, Iri<String>)>,
}

impl Recent {
    fn tag(&mut self, text: &str) -> Option<LanguageTag> {
        if let Some((seen, tag)) = &self.tag
            && seen == text
        {
            return Some(tag.clone());
        }
        let tag = LanguageTag::try_new(text.to_owned()).ok()?;
        self.tag = Some((text.to_owned(), tag.clone()));
        Some(tag)
    }

    fn datatype(&mut self, text: &str) -> Option<Iri<String>> {
        if let Some((seen, iri)) = &self.datatype
            && seen == text
        {
            return Some(iri.clone());
        }
        let iri = Iri::parse_owned(text.to_owned()).ok()?;
        self.datatype = Some((text.to_owned(), iri.clone()));
        Some(iri)
    }
}

/// The terms every document uses, which depend on no document.
#[derive(Debug, Clone)]
pub(super) struct Constants {
    datatypes: Datatypes,
    pub(super) vocabulary: Vocabulary,
}

impl Constants {
    fn new() -> Self {
        Self {
            datatypes: Datatypes::new(),
            vocabulary: Vocabulary::new(),
        }
    }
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

/// The datatype ToRDF assigns to a native value without `@type`.
#[derive(Clone, Copy)]
enum NativeType {
    Boolean,
    Double,
    Integer,
    String,
}

impl Datatypes {
    fn of(&self, kind: NativeType) -> &Iri<String> {
        match kind {
            NativeType::Boolean => &self.boolean,
            NativeType::Double => &self.double,
            NativeType::Integer => &self.integer,
            NativeType::String => &self.string,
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
    Lost(LostData),
}

impl Converted {
    /// A literal of a datatype that needs no more than a lexical form. The
    /// datatypes of language-tagged strings do need more.
    fn typed(lexical: String, datatype: Iri<String>) -> Self {
        match Literal::typed(lexical, datatype.clone()) {
            Ok(literal) => Self::Literal(literal),
            Err(_) => Self::Lost(LostData::new(LossKind::InvalidLanguage, datatype.as_str())),
        }
    }

    fn language(text: &str) -> Self {
        Self::Lost(LostData::new(LossKind::InvalidLanguage, text))
    }
}

impl LiteralPolicy {
    /// A policy using the constant terms of an earlier one, if any.
    pub(super) fn new(
        rdf_direction: Option<RdfDirection>,
        data_loss: DataLoss,
        json: JsonLiteralForm,
        constants: Option<Constants>,
    ) -> Self {
        Self {
            rdf_direction,
            data_loss,
            json,
            constants: constants.unwrap_or_else(Constants::new),
            recent: Recent::default(),
        }
    }

    /// The constant terms, for the policy of another document.
    pub(super) fn into_constants(self) -> Constants {
        self.constants
    }

    pub(crate) fn convert(&mut self, mut value: JsonObject) -> Converted {
        let Some(raw) = value.remove("@value") else {
            return Converted::Lost(LostData::new(LossKind::FreeFloating, "@value"));
        };
        let datatype = value.get("@type").and_then(JsonValue::as_str);
        if datatype == Some("@json") {
            if self.json == JsonLiteralForm::Jcs
                && self.data_loss == DataLoss::Refuse
                && let Some(digits) = raw.inexact_integer()
            {
                return Converted::Lost(LostData::new(LossKind::RoundedInteger, digits));
            }
            let lexical = raw.canonical(MemberOrder::Utf8);
            let lexical = self.json.apply(&lexical).unwrap_or(lexical);
            return self.typed(lexical, RDF_JSON);
        }
        let language = value.get("@language").and_then(JsonValue::as_str);
        let (lexical, default_type) = match raw {
            JsonValue::Boolean(flag) => (flag.to_string(), NativeType::Boolean),
            JsonValue::Number(number)
                if is_double(number)
                    || datatype == Some(self.constants.datatypes.double.as_str()) =>
            {
                (canonical_double(number), NativeType::Double)
            }
            JsonValue::Number(number) => (canonical_integer(number), NativeType::Integer),
            JsonValue::Integer(digits)
                if datatype == Some(self.constants.datatypes.double.as_str()) =>
            {
                if self.data_loss == DataLoss::Refuse && !JsonValue::is_exact(&digits) {
                    return Converted::Lost(LostData::new(LossKind::RoundedInteger, digits));
                }
                let number = digits.parse().unwrap_or(f64::INFINITY);
                (canonical_double(number), NativeType::Double)
            }
            JsonValue::Integer(digits) => (digits.into_string(), NativeType::Integer),
            JsonValue::String(text) => (text, NativeType::String),
            _ => return Converted::Lost(LostData::new(LossKind::FreeFloating, "@value")),
        };
        if let Some(datatype) = datatype {
            return self.typed(lexical, datatype);
        }
        if let Some(direction) = value.get("@direction").and_then(JsonValue::as_str) {
            match self.rdf_direction {
                Some(RdfDirection::I18nDatatype) => {
                    let language = language.unwrap_or_default().to_ascii_lowercase();
                    return self.typed(lexical, &format!("{I18N}{language}_{direction}"));
                }
                Some(RdfDirection::CompoundLiteral) => {
                    return Converted::Compound {
                        lexical,
                        language: language.map(str::to_ascii_lowercase),
                        direction: direction.to_owned(),
                    };
                }
                Some(RdfDirection::DirLangString) if let Some(language) = language => {
                    return match (self.recent.tag(language), base_direction(direction)) {
                        (Some(tag), Some(direction)) => {
                            Converted::Literal(Literal::directional(lexical, tag, direction))
                        }
                        _ => Converted::language(language),
                    };
                }
                Some(RdfDirection::DirLangString) | None => {
                    if self.data_loss == DataLoss::Refuse {
                        return Converted::Lost(LostData::new(LossKind::Direction, direction));
                    }
                }
            }
        }
        if let Some(language) = language {
            return match self.recent.tag(language) {
                Some(tag) => Converted::Literal(Literal::language_tagged(lexical, tag)),
                None => Converted::language(language),
            };
        }
        let datatype = self.constants.datatypes.of(default_type).clone();
        Converted::typed(lexical, datatype)
    }

    fn typed(&mut self, lexical: String, datatype: &str) -> Converted {
        match self.recent.datatype(datatype) {
            Some(datatype) => Converted::typed(lexical, datatype),
            None => Converted::Lost(LostData::reference(datatype)),
        }
    }
}

fn base_direction(text: &str) -> Option<BaseDirection> {
    match text {
        "ltr" => Some(BaseDirection::Ltr),
        "rtl" => Some(BaseDirection::Rtl),
        _ => None,
    }
}
