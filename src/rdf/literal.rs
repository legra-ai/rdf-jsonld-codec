//! Conversion of expanded value objects to RDF literals.

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BaseDirection, LanguageTag, Literal, LiteralFacets, LiteralMetadata, RDF_DIR_LANG_STRING,
    RDF_LANG_STRING,
};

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

/// RDF vocabulary nodes used by types, lists and compound literals.
#[derive(Debug, Clone)]
pub(super) struct Vocabulary {
    kind: Node,
    first: Node,
    rest: Node,
    nil: Node,
    value: Node,
    language: Node,
    direction: Node,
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

    pub(super) const fn node(&self, word: Word) -> &Node {
        match word {
            Word::Type => &self.kind,
            Word::First => &self.first,
            Word::Rest => &self.rest,
            Word::Nil => &self.nil,
            Word::Value => &self.value,
            Word::Language => &self.language,
            Word::Direction => &self.direction,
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
#[derive(Debug, Clone, Copy)]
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

/// A literal whose datatype and language are still in the policy, until it
/// converts another value.
pub(super) struct LiteralDraft {
    lexical: String,
    kind: DraftKind,
}

enum DraftKind {
    Native(NativeType),
    /// Of the most recent datatype.
    Typed,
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
            JsonValue::Integer(digits) => (digits, NativeType::Integer),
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

    fn typed(&mut self, lexical: String, datatype: &str) -> Converted {
        // The datatypes of language-tagged strings need a language.
        if matches!(datatype, RDF_LANG_STRING | RDF_DIR_LANG_STRING) {
            return Converted::Lost(LostData::new(LossKind::InvalidLanguage, datatype));
        }
        if self.recent.datatype(datatype) {
            Converted::literal(lexical, DraftKind::Typed)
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
            DraftKind::Typed => typed(lexical, self.recent.last_datatype()),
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
            DraftKind::Typed => {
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
