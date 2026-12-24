//! One staged output item: the expanded JSON-LD of a quad or graph.

use std::io::{self, Write};

use iri_rfc3987::Iri;
use rdf_structural_model::LanguageTag;
use rdf_winnow::is_blank_node_label;
use xsd_datatypes::XsdNumericDatatype;

use super::{
    EncodeError, I18N_DATATYPE, RDF_JSON, RDF_NIL, RDF_REST, RDF_TYPE, RdfDirection, WriteOptions,
    XSD_BOOLEAN, XSD_DOUBLE, XSD_INTEGER,
};
use crate::json::{JsonLexer, LexerLimits, Step};
use crate::view::{
    BlankNodeView, GraphView, LiteralAnnotation, LiteralView, ObjectView, QuadView, SubjectView,
};

pub(super) struct Record {
    pub(super) bytes: Vec<u8>,
    pub(super) max: usize,
    /// Where the first type or property value of a staged quad ends, and the
    /// item's closing brackets begin.
    pub(super) first_object_end: usize,
    pub(super) labels: BlankNodeLabels,
}

/// How the labels of blank nodes are written.
#[derive(Clone, Copy)]
pub(super) enum BlankNodeLabels {
    /// In hexadecimal, so that any label can be.
    Encoded,
    /// As they are, if the syntax has them.
    Preserved,
}

impl Record {
    pub(super) fn quad(
        &mut self,
        quad: &QuadView<'_>,
        options: &WriteOptions,
    ) -> Result<(), EncodeError> {
        let scope = &options.scope;
        let named = self.begin_graph(quad.graph, scope)?;
        let triple = &quad.triple;
        let predicate = triple.predicate.as_str();
        let object = &triple.object;
        self.raw(b"{")?;
        // Streaming JSON-LD requires @type to precede @id.
        let keyword_type = match (options.use_rdf_type, predicate, object) {
            (false, RDF_TYPE, ObjectView::Iri(_) | ObjectView::BlankNode(_)) => {
                self.raw(br#""@type":["#)?;
                self.type_object(object, scope)?;
                self.first_object_end = self.bytes.len();
                self.raw(b"],")?;
                true
            }
            _ => false,
        };
        self.raw(br#""@id":"#)?;
        self.subject(triple.subject, scope)?;
        if !keyword_type {
            self.property(predicate, object, options)?;
            self.first_object_end = self.bytes.len() - 1;
        }
        self.raw(b"}")?;
        if named {
            self.raw(b"]}")?;
        }
        Ok(())
    }

    /// The value of `@type` for a type statement's object.
    pub(super) fn type_object(
        &mut self,
        object: &ObjectView<'_>,
        scope: &Iri<String>,
    ) -> Result<(), EncodeError> {
        match object {
            ObjectView::Iri(iri) => self.string(iri.as_str()),
            ObjectView::BlankNode(id) => self.blank(*id, scope),
            _ => Err(EncodeError::UnsupportedTerm),
        }
    }

    pub(super) fn subject(
        &mut self,
        subject: SubjectView<'_>,
        scope: &Iri<String>,
    ) -> Result<(), EncodeError> {
        match subject {
            SubjectView::Iri(iri) => self.string(iri.as_str()),
            SubjectView::BlankNode(id) => self.blank(id, scope),
        }
    }

    pub(super) fn begin_graph(
        &mut self,
        graph: GraphView<'_>,
        scope: &Iri<String>,
    ) -> Result<bool, EncodeError> {
        match graph {
            GraphView::Default => return Ok(false),
            GraphView::Iri(iri) => {
                self.raw(br#"{"@id":"#)?;
                self.string(iri.as_str())?;
            }
            GraphView::BlankNode(id) => {
                self.raw(br#"{"@id":"#)?;
                self.blank(id, scope)?;
            }
        }
        self.raw(br#","@graph":["#)?;
        Ok(true)
    }

    pub(super) fn property(
        &mut self,
        predicate: &str,
        object: &ObjectView<'_>,
        options: &WriteOptions,
    ) -> Result<(), EncodeError> {
        self.raw(b",")?;
        self.string(predicate)?;
        self.raw(b":[{")?;
        self.object(predicate, object, options)?;
        self.raw(b"}]")
    }

    pub(super) fn object(
        &mut self,
        predicate: &str,
        object: &ObjectView<'_>,
        options: &WriteOptions,
    ) -> Result<(), EncodeError> {
        match object {
            ObjectView::Iri(iri) if iri.as_str() == RDF_NIL && predicate != RDF_REST => {
                self.raw(br#""@list":[]"#)?;
            }
            ObjectView::Iri(iri) => {
                self.raw(br#""@id":"#)?;
                self.string(iri.as_str())?;
            }
            ObjectView::BlankNode(id) => {
                self.raw(br#""@id":"#)?;
                self.blank(*id, &options.scope)?;
            }
            ObjectView::Literal(literal) => self.literal(literal, options)?,
            ObjectView::Triple(_) => return Err(EncodeError::UnsupportedTerm),
        }
        Ok(())
    }

    pub(super) fn literal(
        &mut self,
        literal: &LiteralView<'_>,
        options: &WriteOptions,
    ) -> Result<(), EncodeError> {
        match literal.annotation() {
            LiteralAnnotation::Language(tag) => {
                self.raw(br#""@language":"#)?;
                self.string(tag.as_str())?;
                self.raw(b",")?;
            }
            LiteralAnnotation::Directional(language, direction)
                if options.rdf_direction == Some(RdfDirection::DirLangString) =>
            {
                self.raw(br#""@language":"#)?;
                self.string(language.as_str())?;
                self.raw(br#","@direction":"#)?;
                self.string(direction.as_str())?;
                self.raw(b",")?;
            }
            LiteralAnnotation::Directional(..) => return Err(EncodeError::UnsupportedTerm),
            LiteralAnnotation::String => {}
            LiteralAnnotation::Datatype(datatype) => {
                let datatype = datatype.as_str();
                if options.use_native_types && self.native_literal(datatype, literal.lexical())? {
                    return Ok(());
                }
                if datatype == RDF_JSON {
                    self.raw(br#""@type":"@json","@value":"#)?;
                    // Bound the lexical input through staging before decoding
                    // its events with the same tokenizer used by the reader.
                    let lexical = literal.lexical().as_bytes();
                    self.raw(lexical)?;
                    let limits = LexerLimits {
                        max_value_bytes: lexical.len(),
                        max_depth: usize::MAX,
                    };
                    let mut parser = JsonLexer::for_slice(lexical, limits);
                    while parser.next().map_err(EncodeError::InvalidJsonLiteral)? != Step::End {}
                    return Ok(());
                }
                if options.rdf_direction == Some(RdfDirection::I18nDatatype)
                    && let Some(fragment) = datatype.strip_prefix(I18N_DATATYPE)
                {
                    self.i18n_direction(fragment)?;
                } else {
                    self.raw(br#""@type":"#)?;
                    self.string(datatype)?;
                    self.raw(b",")?;
                }
            }
        }
        self.raw(br#""@value":"#)?;
        self.string(literal.lexical())
    }

    pub(super) fn i18n_direction(&mut self, fragment: &str) -> Result<(), EncodeError> {
        if fragment.len() > self.max {
            return Err(EncodeError::ItemLimit { limit: self.max });
        }
        let (language, direction) = fragment
            .split_once('_')
            .ok_or(EncodeError::InvalidI18nDatatype)?;
        if !matches!(direction, "ltr" | "rtl") {
            return Err(EncodeError::InvalidI18nDatatype);
        }
        if !language.is_empty() {
            LanguageTag::try_new(language).map_err(|_| EncodeError::InvalidI18nDatatype)?;
            self.raw(br#""@language":"#)?;
            self.string(language)?;
            self.raw(b",")?;
        }
        self.raw(br#""@direction":"#)?;
        self.string(direction)?;
        self.raw(b",")
    }

    pub(super) fn native_literal(
        &mut self,
        datatype: &str,
        lexical: &str,
    ) -> Result<bool, EncodeError> {
        let mut number = ryu_js::Buffer::new();
        let value = match datatype {
            // JSON-LD API §8.5.2 step 2.4.2 (w3c/json-ld-api#656).
            XSD_BOOLEAN => match lexical {
                "true" | "1" => "true",
                "false" | "0" => "false",
                _ => return Ok(false),
            },
            XSD_INTEGER | XSD_DOUBLE => {
                // Keep the lexical validator's temporary allocation bounded
                // even if the resulting JSON number has a small spelling.
                if lexical.len() > self.max {
                    return Err(EncodeError::ItemLimit { limit: self.max });
                }
                let datatype = if datatype == XSD_INTEGER {
                    XsdNumericDatatype::Integer
                } else {
                    XsdNumericDatatype::Double
                };
                if datatype.parse_lexical(lexical).is_err() {
                    return Ok(false);
                }
                let Ok(value) = lexical.parse::<f64>() else {
                    return Ok(false);
                };
                if !value.is_finite() {
                    return Ok(false);
                }
                number.format_finite(value)
            }
            _ => return Ok(false),
        };
        self.raw(br#""@value":"#)?;
        self.raw(value.as_bytes())?;
        Ok(true)
    }

    pub(super) fn blank(
        &mut self,
        id: BlankNodeView<'_>,
        scope: &Iri<String>,
    ) -> Result<(), EncodeError> {
        if id.scope().as_str() != scope.as_str() {
            return Err(EncodeError::ForeignBlankScope);
        }
        self.label(id.label())
    }

    /// The identifier of the document's blank node with this label.
    pub(super) fn label(&mut self, label: &str) -> Result<(), EncodeError> {
        if matches!(self.labels, BlankNodeLabels::Preserved) {
            if !is_blank_node_label(label) {
                return Err(EncodeError::BlankNodeLabel);
            }
            // The grammar has no character that JSON escapes.
            self.raw(br#""_:"#)?;
            self.raw(label.as_bytes())?;
            return self.raw(b"\"");
        }
        self.raw(br#""_:b"#)?;
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &byte in label.as_bytes() {
            self.raw(&[HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]])?;
        }
        self.raw(b"\"")
    }

    pub(super) fn string(&mut self, value: &str) -> Result<(), EncodeError> {
        serde_json::to_writer(&mut *self, value).map_err(|error| {
            if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
                EncodeError::ItemLimit { limit: self.max }
            } else {
                EncodeError::Escaping(error)
            }
        })
    }

    pub(super) fn raw(&mut self, bytes: &[u8]) -> Result<(), EncodeError> {
        self.append(bytes)
            .ok_or(EncodeError::ItemLimit { limit: self.max })
    }

    pub(super) fn append(&mut self, bytes: &[u8]) -> Option<()> {
        if bytes.len() > self.max - self.bytes.len() {
            return None;
        }
        self.bytes.extend_from_slice(bytes);
        Some(())
    }
}

impl Write for Record {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.append(bytes).ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
