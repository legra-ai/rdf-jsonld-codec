//! The encoder: statements become expanded JSON-LD in the caller's memory.

use super::node::OpenNode;
use super::record::{BlankNodeLabels, Record};
use super::{EncodeError, WriteOptions};
use crate::view::{DatasetItemView, GraphView, QuadView};

/// Encodes statements as expanded JSON-LD, appended to the caller's buffer.
///
/// This is the encoder inside [`JsonLdWriter`](crate::JsonLdWriter), without a
/// sink: use it where a document is collected in memory. It takes the same
/// statements, has the same options, and appends the same items. It does no
/// I/O.
///
/// # A document in pieces
///
/// An expanded document is one JSON array. The encoder writes its items with
/// the commas between them, and not the brackets. Several encoders, for example
/// one for each task, can write one document: what one wrote up to
/// [`Self::finish`] is a piece, and the pieces can follow one another in any
/// order. The caller puts [`Self::OPENING`] before the first,
/// [`Self::SEPARATOR`] between two that are not empty, and [`Self::CLOSING`]
/// after the last. Give all encoders of a document the same scope and the same
/// option for labels ([`Self::preserving_blank_node_labels`]), so that a blank
/// node gets the same label in each piece.
///
/// ```
/// use iri_rfc3987::Iri;
/// use rdf_jsonld_codec::{
///     EncodeError, GraphView, IriView, JsonLdEncoder, ObjectView, QuadView, SubjectView,
///     TripleView, WriteOptions,
/// };
///
/// /// What each task does with its part of the data.
/// fn piece(subject: &str) -> Result<Vec<u8>, EncodeError> {
///     let iri = IriView::new_unchecked;
///     let mut encoder = JsonLdEncoder::new(WriteOptions {
///         scope: Iri::<String>::known("urn:scope"),
///         max_item_bytes: 1 << 20,
///         use_rdf_type: false,
///         use_native_types: false,
///         rdf_direction: None,
///     })
///     .grouping_subjects();
///     let mut text = Vec::new();
///     for object in ["urn:x", "urn:y"] {
///         let triple = TripleView::new(
///             SubjectView::Iri(iri(subject)),
///             iri("urn:p"),
///             ObjectView::Iri(iri(object)),
///         );
///         encoder.encode_quad(QuadView::new(triple, GraphView::Default), &mut text)?;
///     }
///     encoder.finish(&mut text);
///     Ok(text)
/// }
///
/// let mut document = JsonLdEncoder::OPENING.as_bytes().to_vec();
/// document.extend(piece("urn:a")?);
/// document.extend(JsonLdEncoder::SEPARATOR.as_bytes());
/// document.extend(piece("urn:b")?);
/// document.extend(JsonLdEncoder::CLOSING.as_bytes());
/// assert_eq!(
///     String::from_utf8(document)?,
///     concat!(
///         r#"[{"@id":"urn:a","urn:p":[{"@id":"urn:x"},{"@id":"urn:y"}]},"#,
///         r#"{"@id":"urn:b","urn:p":[{"@id":"urn:x"},{"@id":"urn:y"}]}]"#,
///     ),
/// );
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// An error leaves the caller's buffer as it was before the call, and the
/// encoder goes on without the refused statement.
pub struct JsonLdEncoder {
    pub(super) record: Record,
    pub(super) options: WriteOptions,
    grouping: bool,
    /// The node object that the next statement may join.
    open: Option<OpenNode>,
    /// The node object of the staged item, open once that is written.
    next: Option<OpenNode>,
    /// Whether the piece has an item.
    begun: bool,
}

impl JsonLdEncoder {
    /// What a document starts with.
    pub const OPENING: &str = "[";
    /// What stands between two pieces.
    pub const SEPARATOR: &str = ",";
    /// What a document ends with.
    pub const CLOSING: &str = "]";

    /// An encoder of one document.
    #[must_use]
    pub fn new(options: WriteOptions) -> Self {
        Self {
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
            begun: false,
        }
    }

    /// Write consecutive quads about one subject in one graph as one node
    /// object, as
    /// [`JsonLdWriter::grouping_subjects`](crate::JsonLdWriter::grouping_subjects)
    /// does.
    ///
    /// The end of a node object is written with the next statement or by
    /// [`finish`](Self::finish).
    #[must_use]
    pub fn grouping_subjects(mut self) -> Self {
        self.grouping = true;
        self
    }

    /// Write blank node labels as they are, as
    /// [`JsonLdWriter::preserving_blank_node_labels`](crate::JsonLdWriter::preserving_blank_node_labels)
    /// does.
    #[must_use]
    pub fn preserving_blank_node_labels(mut self) -> Self {
        self.record.labels = BlankNodeLabels::Preserved;
        self
    }

    /// Append one quad.
    ///
    /// Takes a [`QuadView`] of the caller's own text, or a reference to a
    /// structural quad.
    ///
    /// # Errors
    ///
    /// JSON-LD cannot express the quad, or it exceeds the item limit.
    pub fn encode_quad<'a>(
        &mut self,
        quad: impl Into<QuadView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        if self.stage_quad(&quad.into())? {
            self.append_item(text);
        } else {
            text.extend_from_slice(self.staged());
        }
        Ok(())
    }

    /// Append one dataset item, also a declaration of a named graph that may
    /// have no statements, as
    /// [`JsonLdWriter::write_dataset_item`](crate::JsonLdWriter::write_dataset_item)
    /// writes it.
    ///
    /// # Errors
    ///
    /// Those of [`Self::encode_quad`].
    pub fn encode_dataset_item<'a>(
        &mut self,
        item: impl Into<DatasetItemView<'a>>,
        text: &mut Vec<u8>,
    ) -> Result<(), EncodeError> {
        match item.into() {
            DatasetItemView::Quad(quad) => self.encode_quad(quad, text),
            DatasetItemView::Graph(graph) => {
                if self.stage_graph(graph)? {
                    self.append_item(text);
                }
                Ok(())
            }
        }
    }

    /// Close the open node object, if any, so that the piece is complete. The
    /// encoder can then start another one.
    pub fn finish(&mut self, text: &mut Vec<u8>) {
        text.extend_from_slice(self.ending());
        self.open = None;
        self.begun = false;
    }

    fn append_item(&mut self, text: &mut Vec<u8>) {
        text.extend_from_slice(self.ending());
        if self.has_items() {
            text.extend_from_slice(Self::SEPARATOR.as_bytes());
        }
        text.extend_from_slice(self.staged());
        self.begin_item();
    }
}

/// What the encoder and the writer share.
impl JsonLdEncoder {
    /// Stage a quad: as an item of its own, or, if false, as part of the
    /// open node object.
    pub(super) fn stage_quad(&mut self, quad: &QuadView<'_>) -> Result<bool, EncodeError> {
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

    /// Stage the declaration of a graph. False if there is nothing to write:
    /// the default graph is implicit.
    pub(super) fn stage_graph(&mut self, graph: GraphView<'_>) -> Result<bool, EncodeError> {
        self.record.bytes.clear();
        self.next = None;
        if !self.record.begin_graph(graph, &self.options.scope)? {
            return Ok(false);
        }
        self.record.raw(b"]}")?;
        Ok(true)
    }

    /// The text of the last stage.
    pub(super) fn staged(&self) -> &[u8] {
        &self.record.bytes
    }

    /// What closes the open node object.
    pub(super) fn ending(&self) -> &[u8] {
        self.open.as_ref().map_or(&[], OpenNode::ending)
    }

    /// Whether the piece has an item, so that the next one needs a comma.
    pub(super) const fn has_items(&self) -> bool {
        self.begun
    }

    /// The staged item was written.
    pub(super) fn begin_item(&mut self) {
        self.open = self.next.take();
        self.begun = true;
    }
}
