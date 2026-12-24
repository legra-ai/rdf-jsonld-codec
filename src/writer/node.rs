//! The node object a grouping writer keeps open for its next statement.

use std::collections::HashSet;

use super::{EncodeError, RDF_TYPE, Record, WriteOptions};
use crate::view::{
    BlankNodeView, GraphView, IriView, ObjectView, QuadView, SubjectView, TripleView,
};

/// The text of an IRI or of a blank node, whose scope is that of the
/// document.
enum NodeKey {
    // bounded: part of the item, so the item limit bounds it.
    Iri(String),
    // bounded: likewise.
    Blank(String),
}

impl NodeKey {
    fn is_iri(&self, iri: IriView<'_>) -> bool {
        matches!(self, Self::Iri(text) if text == iri.as_str())
    }

    fn is_blank(&self, blank: BlankNodeView<'_>, options: &WriteOptions) -> bool {
        matches!(self, Self::Blank(label) if label == blank.label())
            && blank.scope().as_str() == options.scope.as_str()
    }

    fn of_subject(subject: SubjectView<'_>) -> Self {
        match subject {
            SubjectView::Iri(iri) => Self::Iri(iri.as_str().to_owned()),
            SubjectView::BlankNode(blank) => Self::Blank(blank.label().to_owned()),
        }
    }

    fn is_subject(&self, subject: SubjectView<'_>, options: &WriteOptions) -> bool {
        match subject {
            SubjectView::Iri(iri) => self.is_iri(iri),
            SubjectView::BlankNode(blank) => self.is_blank(blank, options),
        }
    }

    /// The default graph has no name.
    fn of_graph(graph: GraphView<'_>) -> Option<Self> {
        match graph {
            GraphView::Default => None,
            GraphView::Iri(iri) => Some(Self::Iri(iri.as_str().to_owned())),
            GraphView::BlankNode(blank) => Some(Self::Blank(blank.label().to_owned())),
        }
    }

    fn is_graph(this: Option<&Self>, graph: GraphView<'_>, options: &WriteOptions) -> bool {
        match (this, graph) {
            (None, GraphView::Default) => true,
            (Some(key), GraphView::Iri(iri)) => key.is_iri(iri),
            (Some(key), GraphView::BlankNode(blank)) => key.is_blank(blank, options),
            _ => false,
        }
    }
}

/// The array the latest object went into, which the next one may join.
enum Tail {
    /// `@type`. The `@id` is still to be written: streaming JSON-LD wants it
    /// after the types.
    Types,
    /// The values of this property.
    Property(String),
}

/// A node object without its closing brackets.
pub(super) struct OpenNode {
    graph: Option<NodeKey>,
    subject: NodeKey,
    tail: Tail,
    /// Properties that already have their key. Their text is part of the
    /// item, so the item limit bounds it.
    closed: HashSet<String>,
    /// Bytes delivered for this item, without `ending`.
    written: usize,
    /// What closes the item as it stands.
    ending: Vec<u8>,
}

impl OpenNode {
    /// Take the closing brackets off a staged item of one statement.
    pub(super) fn begin(quad: &QuadView<'_>, record: &mut Record, options: &WriteOptions) -> Self {
        let triple = &quad.triple;
        let tail = if Self::is_type(triple, options) {
            Tail::Types
        } else {
            Tail::Property(triple.predicate.as_str().to_owned())
        };
        let ending = record.bytes.split_off(record.first_object_end);
        Self {
            graph: NodeKey::of_graph(quad.graph),
            subject: NodeKey::of_subject(triple.subject),
            tail,
            closed: HashSet::new(),
            written: record.bytes.len(),
            ending,
        }
    }

    /// Stage a statement as part of this node. False if it needs a node
    /// object of its own: it is about another subject or graph, its key is
    /// already closed, or the item would exceed its limit.
    pub(super) fn extend(
        &mut self,
        quad: &QuadView<'_>,
        record: &mut Record,
        options: &WriteOptions,
    ) -> Result<bool, EncodeError> {
        let triple = &quad.triple;
        if !self.subject.is_subject(triple.subject, options)
            || !NodeKey::is_graph(self.graph.as_ref(), quad.graph, options)
        {
            return Ok(false);
        }
        record.bytes.clear();
        let limit = record.max;
        // The rest of the item limit is what this statement may take.
        record.max = limit - self.written;
        let staged = self.stage(triple, record, options);
        record.max = limit;
        let tail = match staged {
            Ok(Some(tail)) => tail,
            Ok(None) | Err(EncodeError::ItemLimit { .. }) => return Ok(false),
            Err(error) => return Err(error),
        };
        let ending = record.bytes.split_off(record.first_object_end);
        self.written += record.bytes.len();
        self.ending = ending;
        if let Some(tail) = tail
            && let Tail::Property(closed) = std::mem::replace(&mut self.tail, tail)
        {
            self.closed.insert(closed);
        }
        Ok(true)
    }

    /// Stage the object and the item's new ending. Returns the new tail if
    /// the statement starts a property, and `None` if it does not fit here.
    fn stage(
        &self,
        triple: &TripleView<'_>,
        record: &mut Record,
        options: &WriteOptions,
    ) -> Result<Option<Option<Tail>>, EncodeError> {
        let predicate = triple.predicate.as_str();
        let object = &triple.object;
        let tail = match (&self.tail, Self::is_type(triple, options)) {
            (Tail::Types, true) => {
                record.raw(b",")?;
                record.type_object(object, &options.scope)?;
                None
            }
            (Tail::Property(_), true) => return Ok(None),
            (Tail::Property(open), false) if open == predicate => {
                record.raw(b",{")?;
                record.object(predicate, object, options)?;
                record.raw(b"}")?;
                None
            }
            (tail, false) => {
                if self.closed.contains(predicate) {
                    return Ok(None);
                }
                record.raw(b"]")?;
                if matches!(tail, Tail::Types) {
                    record.raw(br#","@id":"#)?;
                    match &self.subject {
                        NodeKey::Iri(iri) => record.string(iri)?,
                        NodeKey::Blank(label) => record.label(label)?,
                    }
                }
                record.raw(b",")?;
                record.string(predicate)?;
                record.raw(b":[{")?;
                record.object(predicate, object, options)?;
                record.raw(b"}")?;
                Some(Tail::Property(predicate.to_owned()))
            }
        };
        record.first_object_end = record.bytes.len();
        if tail.is_some() {
            record.raw(b"]}")?;
            if self.graph.is_some() {
                record.raw(b"]}")?;
            }
        } else {
            record.raw(&self.ending)?;
        }
        Ok(Some(tail))
    }

    /// The bytes that close the item.
    pub(super) fn ending(&self) -> &[u8] {
        &self.ending
    }

    /// Whether the statement is written with the `@type` keyword.
    fn is_type(triple: &TripleView<'_>, options: &WriteOptions) -> bool {
        !options.use_rdf_type
            && triple.predicate.as_str() == RDF_TYPE
            && matches!(triple.object, ObjectView::Iri(_) | ObjectView::BlankNode(_))
    }
}
