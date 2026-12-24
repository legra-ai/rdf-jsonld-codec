use std::io;

use iri_rfc3987::Iri;
use tokio::io::{AsyncWrite, AsyncWriteExt};
use xsd_datatypes::XsdNumericDatatype;

use crate::json::JsonSyntaxError;
use crate::view::{DatasetItemView, QuadView};

mod indexed;
mod node;
mod record;

pub use indexed::{
    IndexedCursor, IndexedDataset, IndexedWriteError, IndexedWriteOptions, ListCellTypes, Scan,
};
use node::OpenNode;
use record::{BlankNodeLabels, Record};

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

/// How RDF expresses the base direction of a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RdfDirection {
    /// Decode language and direction from the W3C i18n datatype IRI.
    I18nDatatype,
    /// Represent a directional string as a compound literal node with
    /// `rdf:value`, `rdf:language` and `rdf:direction`. The reader produces
    /// it; the streaming writer keeps such nodes as ordinary statements.
    CompoundLiteral,
    /// Keep a string with a language and a base direction as one
    /// `rdf:dirLangString` literal of RDF 1.2, in both directions. JSON-LD 1.1
    /// has no name for this. RDF has no literal with a base direction and no
    /// language, so there the reader drops the direction, or refuses the
    /// document when [`crate::ReadOptions::data_loss`] says so.
    DirLangString,
}

/// Failure to encode or deliver JSON-LD output.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    #[error("JSON-LD item exceeds {limit} bytes")]
    ItemLimit { limit: usize },
    #[error("a blank node belongs to a different document scope")]
    ForeignBlankScope,
    /// Only a writer that
    /// [preserves labels](JsonLdWriter::preserving_blank_node_labels) refuses
    /// a label.
    #[error("the blank node label is not a BLANK_NODE_LABEL")]
    BlankNodeLabel,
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
/// Each quad becomes one array item, unless the writer
/// [groups subjects](Self::grouping_subjects). Named graph items carry a graph wrapper.
/// A named graph declaration becomes a wrapper with an empty graph array.
/// The writer retains one bounded item and no registry of earlier statements.
/// Blank labels are mapped injectively within the selected document scope
/// without writing the scope IRI, or
/// [kept](Self::preserving_blank_node_labels).
pub struct JsonLdWriter<W> {
    sink: W,
    record: Record,
    options: WriteOptions,
    grouping: bool,
    open: Option<OpenNode>,
    /// The node object of the staged item, open once that is written.
    next: Option<OpenNode>,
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
                first_object_end: 0,
                labels: BlankNodeLabels::Encoded,
            },
            options,
            grouping: false,
            open: None,
            next: None,
            started: false,
            state: State::Ready,
        }
    }

    /// Write consecutive quads about one subject in one graph as one node
    /// object, for a smaller document. The writer still holds one statement
    /// at a time, and closes a node object before it exceeds the item limit.
    /// A subject also gets another node object when a property comes back
    /// after a different one, or a type comes after a property: a JSON key
    /// must not repeat, and streaming JSON-LD wants types first.
    ///
    /// The end of a node object is written with the next statement or by
    /// [`finish`](Self::finish).
    #[must_use]
    pub fn grouping_subjects(mut self) -> Self {
        self.grouping = true;
        self
    }

    /// Write blank node labels as they are: the node `x` becomes `_:x`.
    ///
    /// Labels are the caller's here, and equal labels are one node. All nodes
    /// must belong to [`WriteOptions::scope`], as they must without this. A
    /// label that is not a `BLANK_NODE_LABEL` of Turtle and N-Triples is
    /// refused with [`EncodeError::BlankNodeLabel`], so another syntax can
    /// write the document that this one gives.
    ///
    /// Without this, labels are encoded, and any label can be written.
    #[must_use]
    pub fn preserving_blank_node_labels(mut self) -> Self {
        self.record.labels = BlankNodeLabels::Preserved;
        self
    }

    /// Validate and stage one item before writing to the sink. A validation
    /// failure leaves the output unchanged. I/O failures and cancellation can
    /// leave partial bytes and make the writer unusable.
    ///
    /// Takes a [`QuadView`] of the caller's own text, or a reference to a
    /// structural quad.
    pub async fn write_quad<'a>(
        &mut self,
        quad: impl Into<QuadView<'a>>,
    ) -> Result<(), EncodeError> {
        self.ensure_ready()?;
        if self.stage_quad(&quad.into())? {
            self.write_staged_item().await?;
            self.open = self.next.take();
            return Ok(());
        }
        self.deliver(None).await
    }

    /// Stage a quad: as an item of its own, or, if false, as part of the
    /// open node object.
    fn stage_quad(&mut self, quad: &QuadView<'_>) -> Result<bool, EncodeError> {
        if let Some(open) = &mut self.open
            && open.extend(quad, &mut self.record, &self.options)?
        {
            return Ok(false);
        }
        self.record.bytes.clear();
        self.record.quad(quad, &self.options)?;
        self.next = self
            .grouping
            .then(|| OpenNode::begin(quad, &mut self.record, &self.options));
        Ok(true)
    }

    /// Write one shared dataset item, preserving named graph declarations
    /// even when a graph contains no statements. The default graph is
    /// implicit and consumes no output item. Graph declarations use the
    /// same item limit, blank scope and delivery contract as quads.
    pub async fn write_dataset_item<'a>(
        &mut self,
        item: impl Into<DatasetItemView<'a>>,
    ) -> Result<(), EncodeError> {
        match item.into() {
            DatasetItemView::Quad(quad) => self.write_quad(quad).await,
            DatasetItemView::Graph(graph) => {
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

    /// Close the open node object, if any, and write the staged item.
    async fn write_staged_item(&mut self) -> Result<(), EncodeError> {
        let separator = if self.started { b"," } else { b"[" };
        let open = self.open.take();
        self.deliver(Some((
            open.as_ref().map_or(&[], OpenNode::ending),
            separator,
        )))
        .await?;
        self.started = true;
        Ok(())
    }

    /// Write the staged bytes, after the end of the previous item and a
    /// separator if they start an item.
    async fn deliver(&mut self, before: Option<(&[u8], &[u8])>) -> Result<(), EncodeError> {
        self.state = State::Writing;
        let result = async {
            if let Some((ending, separator)) = before {
                self.sink.write_all(ending).await?;
                self.sink.write_all(separator).await?;
            }
            self.sink.write_all(&self.record.bytes).await
        }
        .await;
        if let Err(error) = result {
            self.state = State::Failed;
            return Err(error.into());
        }
        self.state = State::Ready;
        Ok(())
    }

    /// Close the JSON array and flush, returning the caller's sink.
    pub async fn finish(mut self) -> Result<W, EncodeError> {
        self.ensure_ready()?;
        if let Some(open) = self.open.take() {
            self.sink.write_all(open.ending()).await?;
        }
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
