//! Conversion of expanded value objects to RDF literals.

use std::sync::OnceLock;

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BaseDirection, DatatypeOrigin, LanguageTag, Literal, LiteralFacets, LiteralMetadata,
    RDF_DIR_LANG_STRING, RDF_LANG_STRING,
};

use super::Node;
use super::number::{canonical_double, canonical_integer, is_double};
use crate::jcs::JsonLiteralForm;
use crate::json::{JsonObject, JsonValue};
use crate::loss::{DataLoss, LossKind, LostData};
use crate::writer::RdfDirection;

const XSD_DOUBLE: &str = "http://www.w3.org/2001/XMLSchema#double";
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
    datatype: Option<Iri<String>>,
}

impl Recent {
    /// Make the language tag `text` the most recent one, if it is well formed.
    fn tag(&mut self, text: &str) -> bool {
        if !matches!(&self.tag, Some((seen, _)) if seen == text) {
            let Ok(tag) = LanguageTag::try_new(text.to_owned()) else {
                return false;
            };
            self.tag = Some((text.to_owned(), tag));
        }
        true
    }

    /// Make the datatype `text` the most recent one, if it is an IRI.
    fn datatype(&mut self, text: &str) -> bool {
        if !matches!(&self.datatype, Some(seen) if seen.as_str() == text) {
            let Ok(iri) = Iri::parse_owned(text.to_owned()) else {
                return false;
            };
            self.datatype = Some(iri);
        }
        true
    }

    fn last_tag(&self) -> &LanguageTag {
        &self.tag.as_ref().expect("a recent language").1
    }

    fn last_datatype(&self) -> &Iri<String> {
        self.datatype.as_ref().expect("a recent datatype")
    }
}

/// The terms every document uses, which depend on no document. Each is made
/// when a document first needs it: a small one needs few.
#[derive(Debug, Clone, Default)]
pub(super) struct Constants {
    datatypes: Datatypes,
    pub(super) vocabulary: Vocabulary,
}

/// A name of the RDF vocabulary.
#[derive(Debug, Clone, Copy)]
pub(super) enum Word {
    Type,
    First,
    Rest,
    Nil,
    Value,
    Language,
    Direction,
}

impl Word {
    const COUNT: usize = Self::Direction as usize + 1;

    const fn iri(self) -> &'static str {
        match self {
            Self::Type => "http://www.w3.org/1999/02/22-rdf-syntax-ns#type",
            Self::First => "http://www.w3.org/1999/02/22-rdf-syntax-ns#first",
            Self::Rest => "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest",
            Self::Nil => "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil",
            Self::Value => "http://www.w3.org/1999/02/22-rdf-syntax-ns#value",
            Self::Language => "http://www.w3.org/1999/02/22-rdf-syntax-ns#language",
            Self::Direction => "http://www.w3.org/1999/02/22-rdf-syntax-ns#direction",
        }
    }
}

/// RDF vocabulary nodes used by types, lists and compound literals.
#[derive(Debug, Clone, Default)]
pub(super) struct Vocabulary([OnceLock<Node>; Word::COUNT]);

impl Vocabulary {
    pub(super) fn node(&self, word: Word) -> &Node {
        self.0[word as usize].get_or_init(|| Node::Iri(Iri::known(word.iri())))
    }
}

/// The datatype ToRDF assigns to a native value without `@type`.
#[derive(Debug, Clone, Copy)]
enum NativeType {
    Boolean,
    Double,
    Integer,
    String,
}

impl NativeType {
    const COUNT: usize = Self::String as usize + 1;

    const fn iri(self) -> &'static str {
        match self {
            Self::Boolean => "http://www.w3.org/2001/XMLSchema#boolean",
            Self::Double => XSD_DOUBLE,
            Self::Integer => "http://www.w3.org/2001/XMLSchema#integer",
            Self::String => "http://www.w3.org/2001/XMLSchema#string",
        }
    }
}

/// Datatype IRIs that ToRDF assigns by default.
#[derive(Debug, Clone, Default)]
struct Datatypes([OnceLock<Iri<String>>; NativeType::COUNT]);

impl Datatypes {
    fn of(&self, native: NativeType) -> &Iri<String> {
        self.0[native as usize].get_or_init(|| Iri::known(native.iri()))
    }
}

/// A literal whose datatype and language are still in the policy, until it
/// converts another value.
pub(super) struct LiteralDraft {
    lexical: String,
    kind: DraftKind,
}

enum DraftKind {
    Native(NativeType),
    /// Of the most recent datatype, which the document wrote or not.
    Typed(DatatypeOrigin),
    /// In the most recent language.
    Tagged(Option<BaseDirection>),
}

impl LiteralDraft {
    /// An `xsd:string`.
    pub(super) const fn string(lexical: String) -> Self {
        Self {
            lexical,
            kind: DraftKind::Native(NativeType::String),
        }
    }

    /// Whether the document gave the datatype.
    pub(super) const fn datatype_origin(&self) -> DatatypeOrigin {
        match self.kind {
            DraftKind::Typed(origin) => origin,
            DraftKind::Native(_) | DraftKind::Tagged(_) => DatatypeOrigin::Implied,
        }
    }
}

/// The RDF shape of one value object.
pub(super) enum Converted {
    Literal(LiteralDraft),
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
    const fn literal(lexical: String, kind: DraftKind) -> Self {
        Self::Literal(LiteralDraft { lexical, kind })
    }

    fn language(text: &str) -> Self {
        Self::Lost(LostData::new(LossKind::InvalidLanguage, text))
    }
}

/// The members of a value object that make its literal.
#[derive(Default)]
struct ValueParts {
    raw: Option<JsonValue>,
    datatype: Option<String>,
    language: Option<String>,
    direction: Option<String>,
}

impl ValueParts {
    /// Take `value` apart in one pass, without a search for each member.
    fn of(value: JsonObject) -> Self {
        let mut parts = Self::default();
        for (key, value) in value {
            match (key.as_str(), value) {
                ("@value", raw) => parts.raw = Some(raw),
                ("@type", JsonValue::String(text)) => parts.datatype = Some(text),
                ("@language", JsonValue::String(text)) => parts.language = Some(text),
                ("@direction", JsonValue::String(text)) => parts.direction = Some(text),
                _ => {}
            }
        }
        parts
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
            constants: constants.unwrap_or_default(),
            recent: Recent::default(),
        }
    }

    /// The constant terms, for the policy of another document.
    pub(super) fn into_constants(self) -> Constants {
        self.constants
    }

    pub(crate) fn convert(&mut self, value: JsonObject) -> Converted {
        let ValueParts {
            raw,
            datatype,
            language,
            direction,
        } = ValueParts::of(value);
        let Some(raw) = raw else {
            return Converted::Lost(LostData::new(LossKind::FreeFloating, "@value"));
        };
        let datatype = datatype.as_deref();
        if datatype == Some("@json") {
            if self.json == JsonLiteralForm::Jcs
                && self.data_loss == DataLoss::Refuse
                && let Some(digits) = raw.inexact_integer()
            {
                return Converted::Lost(LostData::new(LossKind::RoundedInteger, digits));
            }
            let lexical = raw.canonical();
            let lexical = self.json.apply(&lexical).unwrap_or(lexical);
            return self.typed(lexical, RDF_JSON, DatatypeOrigin::Written);
        }
        let language = language.as_deref();
        let (lexical, default_type) = match raw {
            JsonValue::Boolean(flag) => (flag.to_string(), NativeType::Boolean),
            JsonValue::Number(number) if is_double(number) || datatype == Some(XSD_DOUBLE) => {
                (canonical_double(number), NativeType::Double)
            }
            JsonValue::Number(number) => (canonical_integer(number), NativeType::Integer),
            JsonValue::Integer(digits) if datatype == Some(XSD_DOUBLE) => {
                if self.data_loss == DataLoss::Refuse && !JsonValue::is_exact(&digits) {
                    return Converted::Lost(LostData::new(LossKind::RoundedInteger, digits));
                }
                let number = digits.parse().unwrap_or(f64::INFINITY);
                (canonical_double(number), NativeType::Double)
            }
            JsonValue::Integer(digits) => (digits, NativeType::Integer),
            JsonValue::String(text) => (text, NativeType::String),
            _ => return Converted::Lost(LostData::new(LossKind::FreeFloating, "@value")),
        };
        if let Some(datatype) = datatype {
            return self.typed(lexical, datatype, DatatypeOrigin::Written);
        }
        if let Some(direction) = direction.as_deref() {
            match self.rdf_direction {
                Some(RdfDirection::I18nDatatype) => {
                    let language = language.unwrap_or_default().to_ascii_lowercase();
                    let datatype = format!("{I18N}{language}_{direction}");
                    return self.typed(lexical, &datatype, DatatypeOrigin::Implied);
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
                        (true, Some(direction)) => {
                            Converted::literal(lexical, DraftKind::Tagged(Some(direction)))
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
                true => Converted::literal(lexical, DraftKind::Tagged(None)),
                false => Converted::language(language),
            };
        }
        Converted::literal(lexical, DraftKind::Native(default_type))
    }

    fn typed(&mut self, lexical: String, datatype: &str, origin: DatatypeOrigin) -> Converted {
        // The datatypes of language-tagged strings need a language.
        if matches!(datatype, RDF_LANG_STRING | RDF_DIR_LANG_STRING) {
            return Converted::Lost(LostData::new(LossKind::InvalidLanguage, datatype));
        }
        if self.recent.datatype(datatype) {
            Converted::literal(lexical, DraftKind::Typed(origin))
        } else {
            Converted::Lost(LostData::reference(datatype))
        }
    }

    /// The literal of `draft`, the last that this policy converted.
    pub(super) fn own(&self, draft: LiteralDraft) -> Literal {
        let LiteralDraft { lexical, kind } = draft;
        let typed = |lexical, datatype: &Iri<String>| {
            Literal::typed(lexical, datatype.clone()).expect("a datatype checked before")
        };
        match kind {
            DraftKind::Native(native) => typed(lexical, self.constants.datatypes.of(native)),
            DraftKind::Typed(_) => typed(lexical, self.recent.last_datatype()),
            DraftKind::Tagged(None) => {
                Literal::language_tagged(lexical, self.recent.last_tag().clone())
            }
            DraftKind::Tagged(Some(direction)) => {
                Literal::directional(lexical, self.recent.last_tag().clone(), direction)
            }
        }
    }

    /// As [`Self::own`], in the text of the draft and this policy.
    pub(super) fn lent<'a>(&'a self, draft: &'a LiteralDraft) -> Literal<&'a str> {
        let known = |datatype| Iri::parse(datatype).expect("a vocabulary IRI");
        let metadata = match draft.kind {
            DraftKind::Native(native) => LiteralMetadata::new(
                self.constants.datatypes.of(native).borrow(),
                LiteralFacets::None,
            ),
            DraftKind::Typed(_) => {
                LiteralMetadata::new(self.recent.last_datatype().borrow(), LiteralFacets::None)
            }
            DraftKind::Tagged(None) => LiteralMetadata::new(
                known(RDF_LANG_STRING),
                LiteralFacets::Language(self.recent.last_tag().as_ref()),
            ),
            DraftKind::Tagged(Some(direction)) => LiteralMetadata::new(
                known(RDF_DIR_LANG_STRING),
                LiteralFacets::Directional {
                    language: self.recent.last_tag().as_ref(),
                    direction,
                },
            ),
        };
        Literal::try_new(draft.lexical.as_str(), metadata)
            .expect("facets that match their datatype")
    }
}

fn base_direction(text: &str) -> Option<BaseDirection> {
    match text {
        "ltr" => Some(BaseDirection::Ltr),
        "rtl" => Some(BaseDirection::Rtl),
        _ => None,
    }
}
