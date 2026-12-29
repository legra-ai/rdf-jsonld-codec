//! The handle a pull lends: the quad stays in the reader until it is read.

use std::borrow::Cow;

use borrow_or_share::Bos;
use rdf_structural_model::{BlankNodeId, BlankNodeLabel, BlankNodeOrigin, DatatypeOrigin, Quad};

use crate::rdf::{NodeOrdinal, RdfWalker};

/// One quad lent by [`super::JsonLdReader::lend_quad`], valid until the next
/// pull.
///
/// The handle is a reference; [`LentQuad::quad`] views the terms as borrowed
/// model values, built only when asked for.
#[derive(Clone, Copy)]
pub struct LentQuad<'a> {
    walker: &'a RdfWalker,
}

impl<'a> LentQuad<'a> {
    pub(super) const fn new(walker: &'a RdfWalker) -> Self {
        Self { walker }
    }

    /// The quad as borrowed model values.
    #[must_use]
    pub fn quad(&self) -> Quad<&'a str> {
        self.walker.lent()
    }

    /// Whether the document labelled `blank`, a node of this quad, or its
    /// syntax implied it. See [`super::JsonLdReader::blank_node_origin`].
    pub fn blank_node_origin<T>(&self, blank: &BlankNodeId<T>) -> BlankNodeOrigin
    where
        T: Bos<str> + AsRef<str>,
    {
        BlankNodeLabel::origin(blank.label())
    }

    /// The label `x` that the document gave `blank`, a node of this quad, as
    /// `_:x`. See [`super::JsonLdReader::document_label`].
    pub fn document_label<'b, T>(&self, blank: &'b BlankNodeId<T>) -> Option<Cow<'b, str>>
    where
        T: Bos<str> + AsRef<str>,
    {
        BlankNodeLabel::document_label(blank.label())
    }

    /// Whether the document gave the datatype of the quad's literal, or its
    /// syntax implied it. See [`super::JsonLdReader::datatype_origin`].
    #[must_use]
    pub fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        self.walker.datatype_origin()
    }

    /// Which node object of the document this quad came from. See
    /// [`super::JsonLdReader::node_ordinal`].
    #[must_use]
    pub const fn node_ordinal(&self) -> NodeOrdinal {
        self.walker.ordinal()
    }
}
