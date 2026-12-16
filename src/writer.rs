use std::io::{self, Write};

use iri_rfc3987::Iri;
use rdf_structural_model::{
    BlankNodeId, DatasetItem, GraphName, LanguageTag, Literal, LiteralFacets, Quad, Subject, Term,
    XSD_STRING,
};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use xsd_datatypes::XsdNumericDatatype;

use crate::json::{JsonLexer, JsonSyntaxError, LexerLimits, Step};

mod indexed;
pub use indexed::{IndexedCursor, IndexedDataset, IndexedWriteError, Scan};

const RDF_FIRST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
const RDF_NIL: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";
const RDF_REST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#rest";
const RDF_TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
const I18N_DATATYPE: &str = "https://www.w3.org/ns/i18n#";
const RDF_JSON: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#JSON";
const XSD_BOOLEAN: &str = "http://www.w3.org/2001/XMLSchema#boolean";
const XSD_INTEGER: &str = XsdNumericDatatype::Integer.iri();
const XSD_DOUBLE: &str = XsdNumericDatatype::Double.iri();

/// Caller-selected resource and identity constraints for one RDF document.
#[derive(Debug, Clone)]
pub struct WriteOptions {
    /// Every blank node in the document must belong to this scope.
    pub scope: Iri<String>,
    /// Maximum UTF-8 bytes in one expanded JSON-LD item, before framing.
    pub max_item_bytes: usize,
    /// Keep RDF type statements as ordinary properties when true. False is
    /// the JSON-LD 1.1 default and uses `@type` for named or blank node objects.
    pub use_rdf_type: bool,
    /// Convert supported XML Schema literals to native JSON values.
    /// False keeps typed lexical values, which is the JSON-LD default.
    pub use_native_types: bool,
    /// Optional JSON-LD 1.1 direction projection. None preserves RDF datatypes.
    pub rdf_direction: Option<RdfDirection>,
}

/// Direction encodings recognized by the streaming RDF-to-JSON-LD writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RdfDirection {
    /// Decode language and direction from the W3C i18n datatype IRI.
    I18nDatatype,
    /// Represent a directional string as a compound literal node with
    /// `rdf:value`, `rdf:language` and `rdf:direction`. The reader produces
    /// it; the streaming writer keeps such nodes as ordinary statements.
    CompoundLiteral,
}

/// Failure to encode or deliver JSON-LD output.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("JSON-LD item exceeds {limit} bytes")]
    ItemLimit { limit: usize },
    #[error("a blank node belongs to a different document scope")]
    ForeignBlankScope,
    #[error("the term requires RDF 1.2 output")]
    UnsupportedTerm,
    #[error("invalid rdf:JSON literal: {0}")]
    InvalidJsonLiteral(#[source] JsonSyntaxError),
    #[error("invalid W3C i18n datatype")]
    InvalidI18nDatatype,
    #[error("could not escape a JSON string: {0}")]
    Escaping(#[source] serde_json::Error),
    #[error("JSON-LD output I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("the previous write was cancelled and may have partially written an item")]
    Interrupted,
    #[error("the writer stopped after an I/O failure")]
    Stopped,
}

#[derive(Clone, Copy)]
enum State {
    Ready,
    Writing,
    Failed,
}

/// Write expanded JSON-LD in RDF 1.1 conversion mode.
///
/// Each quad becomes one array item. Named graph items carry a graph wrapper.
/// A named graph declaration becomes a wrapper with an empty graph array.
/// The writer retains one bounded item and no registry of earlier statements.
/// Blank labels are mapped injectively within the selected document scope
/// without writing the scope IRI.
pub struct JsonLdWriter<W> {
    sink: W,
    record: Record,
    options: WriteOptions,
    started: bool,
    state: State,
}

impl<W: AsyncWrite + Unpin> JsonLdWriter<W> {
    pub fn new(sink: W, options: WriteOptions) -> Self {
        Self {
            sink,
            record: Record {
                bytes: Vec::new(),
                max: options.max_item_bytes,
            },
            options,
            started: false,
            state: State::Ready,
        }
    }

    /// Validate and stage one item before writing to the sink. A validation
    /// failure leaves the output unchanged. I/O failures and cancellation can
    /// leave partial bytes and make the writer unusable.
    pub async fn write_quad(&mut self, quad: &Quad) -> Result<(), EncodeError> {
        self.ensure_ready()?;
        self.record.bytes.clear();
        self.record.quad(quad, &self.options)?;

        self.write_staged_item().await
    }

    /// Write one shared dataset item, preserving named graph declarations
    /// even when a graph contains no statements. The default graph is
    /// implicit and consumes no output item. Graph declarations use the
    /// same item limit, blank scope and delivery contract as quads.
    pub async fn write_dataset_item(&mut self, item: &DatasetItem) -> Result<(), EncodeError> {
        match item {
            DatasetItem::Quad(quad) => self.write_quad(quad).await,
            DatasetItem::Graph(graph) => {
                self.ensure_ready()?;
                self.record.bytes.clear();
                if !self.record.begin_graph(graph, &self.options.scope)? {
                    return Ok(());
                }
                self.record.raw(b"]}")?;
                self.write_staged_item().await
            }
        }
    }

    async fn write_staged_item(&mut self) -> Result<(), EncodeError> {
        self.state = State::Writing;
        let separator = if self.started { b"," } else { b"[" };
        let result = async {
            self.sink.write_all(separator).await?;
            self.sink.write_all(&self.record.bytes).await
        }
        .await;
        if let Err(error) = result {
            self.state = State::Failed;
            return Err(error.into());
        }

        self.started = true;
        self.state = State::Ready;
        Ok(())
    }

    /// Close the JSON array and flush, returning the caller's sink.
    pub async fn finish(mut self) -> Result<W, EncodeError> {
        self.ensure_ready()?;
        let ending = if self.started { b"]".as_slice() } else { b"[]" };
        self.sink.write_all(ending).await?;
        self.sink.flush().await?;
        Ok(self.sink)
    }

    fn ensure_ready(&self) -> Result<(), EncodeError> {
        match self.state {
            State::Ready => Ok(()),
            State::Writing => Err(EncodeError::Interrupted),
            State::Failed => Err(EncodeError::Stopped),
        }
    }
}

struct Record {
    bytes: Vec<u8>,
    max: usize,
}

impl Record {
    fn quad(&mut self, quad: &Quad, options: &WriteOptions) -> Result<(), EncodeError> {
        let scope = &options.scope;
        let named = self.begin_graph(quad.graph(), scope)?;
        let triple = quad.triple();
        let predicate = triple.predicate().as_str();
        let object = triple.object();
        self.raw(b"{")?;
        // Streaming JSON-LD requires @type to precede @id.
        let keyword_type = match (options.use_rdf_type, predicate, object) {
            (false, RDF_TYPE, Term::Iri(iri)) => {
                self.raw(br#""@type":["#)?;
                self.string(iri.as_str())?;
                self.raw(b"],")?;
                true
            }
            (false, RDF_TYPE, Term::BlankNode(id)) => {
                self.raw(br#""@type":["#)?;
                self.blank(id, scope)?;
                self.raw(b"],")?;
                true
            }
            _ => false,
        };
        self.raw(br#""@id":"#)?;
        self.subject(triple.subject(), scope)?;
        if !keyword_type {
            self.property(predicate, object, options)?;
        }
        self.raw(b"}")?;
        if named {
            self.raw(b"]}")?;
        }
        Ok(())
    }

    fn subject(&mut self, subject: &Subject, scope: &Iri<String>) -> Result<(), EncodeError> {
        match subject {
            Subject::Iri(iri) => self.string(iri.as_str()),
            Subject::BlankNode(id) => self.blank(id, scope),
            Subject::Extension(never) => match *never {},
        }
    }

    fn begin_graph(&mut self, graph: &GraphName, scope: &Iri<String>) -> Result<bool, EncodeError> {
        match graph {
            GraphName::Default => return Ok(false),
            GraphName::Iri(iri) => {
                self.raw(br#"{"@id":"#)?;
                self.string(iri.as_str())?;
            }
            GraphName::BlankNode(id) => {
                self.raw(br#"{"@id":"#)?;
                self.blank(id, scope)?;
            }
            GraphName::Extension(never) => match *never {},
        }
        self.raw(br#","@graph":["#)?;
        Ok(true)
    }

    fn property(
        &mut self,
        predicate: &str,
        object: &Term,
        options: &WriteOptions,
    ) -> Result<(), EncodeError> {
        self.raw(b",")?;
        self.string(predicate)?;
        self.raw(b":[{")?;
        self.object(predicate, object, options)?;
        self.raw(b"}]")
    }

    fn object(
        &mut self,
        predicate: &str,
        object: &Term,
        options: &WriteOptions,
    ) -> Result<(), EncodeError> {
        match object {
            Term::Iri(iri) if iri.as_str() == RDF_NIL && predicate != RDF_REST => {
                self.raw(br#""@list":[]"#)?;
            }
            Term::Iri(iri) => {
                self.raw(br#""@id":"#)?;
                self.string(iri.as_str())?;
            }
            Term::BlankNode(id) => {
                self.raw(br#""@id":"#)?;
                self.blank(id, &options.scope)?;
            }
            Term::Literal(literal) => self.literal(literal, options)?,
            Term::Triple(_) => return Err(EncodeError::UnsupportedTerm),
            Term::Extension(never) => match *never {},
        }
        Ok(())
    }

    fn literal(&mut self, literal: &Literal, options: &WriteOptions) -> Result<(), EncodeError> {
        match literal.metadata().facets() {
            LiteralFacets::Language(tag) => {
                self.raw(br#""@language":"#)?;
                self.string(tag.as_str())?;
                self.raw(b",")?;
            }
            LiteralFacets::Directional { .. } => return Err(EncodeError::UnsupportedTerm),
            LiteralFacets::None => {
                let datatype = literal.metadata().datatype().as_str();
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
                } else if datatype != XSD_STRING {
                    self.raw(br#""@type":"#)?;
                    self.string(datatype)?;
                    self.raw(b",")?;
                }
            }
        }
        self.raw(br#""@value":"#)?;
        self.string(literal.lexical())
    }

    fn i18n_direction(&mut self, fragment: &str) -> Result<(), EncodeError> {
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

    fn native_literal(&mut self, datatype: &str, lexical: &str) -> Result<bool, EncodeError> {
        let mut number = ryu_js::Buffer::new();
        let value = match datatype {
            XSD_BOOLEAN if matches!(lexical, "true" | "false") => lexical,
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

    fn blank(&mut self, id: &BlankNodeId, scope: &Iri<String>) -> Result<(), EncodeError> {
        if id.scope() != scope {
            return Err(EncodeError::ForeignBlankScope);
        }
        self.raw(br#""_:b"#)?;
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for &byte in id.label().as_bytes() {
            self.raw(&[HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]])?;
        }
        self.raw(b"\"")
    }

    fn string(&mut self, value: &str) -> Result<(), EncodeError> {
        serde_json::to_writer(&mut *self, value).map_err(|error| {
            if error.io_error_kind() == Some(io::ErrorKind::FileTooLarge) {
                EncodeError::ItemLimit { limit: self.max }
            } else {
                EncodeError::Escaping(error)
            }
        })
    }

    fn raw(&mut self, bytes: &[u8]) -> Result<(), EncodeError> {
        self.append(bytes)
            .ok_or(EncodeError::ItemLimit { limit: self.max })
    }

    fn append(&mut self, bytes: &[u8]) -> Option<()> {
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
