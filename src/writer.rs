use std::io;

use iri_rfc3987::Iri;
use rdf_structural_model::{DatasetItem, Quad};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use xsd_datatypes::XsdNumericDatatype;

use crate::json::JsonSyntaxError;

mod indexed;
mod record;

pub use indexed::{
    IndexedCursor, IndexedDataset, IndexedWriteError, IndexedWriteOptions, ListCellTypes, Scan,
};
use record::Record;

const RDF_FIRST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#first";
const RDF_LIST: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#List";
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
