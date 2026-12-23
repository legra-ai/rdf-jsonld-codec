//! The node object a grouping writer keeps open for its next statement.

use std::collections::HashSet;

use iri_rfc3987::Iri;
use rdf_structural_model::{GraphName, Quad, Subject, Term, Triple};

use super::{EncodeError, RDF_TYPE, Record, WriteOptions};

/// The array the latest object went into, which the next one may join.
enum Tail {
    /// `@type`. The `@id` is still to be written: streaming JSON-LD wants it
    /// after the types.
    Types,
    /// The values of this property.
    Property(Iri<String>),
}

/// A node object without its closing brackets.
pub(super) struct OpenNode {
    graph: GraphName,
    subject: Subject,
    tail: Tail,
    /// Properties that already have their key. Their text is part of the
    /// item, so the item limit bounds it.
    closed: HashSet<Iri<String>>,
    /// Bytes delivered for this item, without `ending`.
    written: usize,
    /// What closes the item as it stands.
    ending: Vec<u8>,
}

impl OpenNode {
    /// Take the closing brackets off a staged item of one statement.
    pub(super) fn begin(quad: &Quad, record: &mut Record, options: &WriteOptions) -> Self {
        let triple = quad.triple();
        let tail = if Self::is_type(triple, options) {
            Tail::Types
        } else {
            Tail::Property(triple.predicate().clone())
        };
        let ending = record.bytes.split_off(record.first_object_end);
        Self {
            graph: quad.graph().clone(),
            subject: triple.subject().clone(),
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
        quad: &Quad,
        record: &mut Record,
        options: &WriteOptions,
    ) -> Result<bool, EncodeError> {
        let triple = quad.triple();
        if triple.subject() != &self.subject || quad.graph() != &self.graph {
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
        triple: &Triple,
        record: &mut Record,
        options: &WriteOptions,
    ) -> Result<Option<Option<Tail>>, EncodeError> {
        let predicate = triple.predicate();
        let object = triple.object();
        let tail = match (&self.tail, Self::is_type(triple, options)) {
            (Tail::Types, true) => {
                record.raw(b",")?;
                record.type_object(object, &options.scope)?;
                None
            }
            (Tail::Property(_), true) => return Ok(None),
            (Tail::Property(open), false) if open == predicate => {
                record.raw(b",{")?;
                record.object(predicate.as_str(), object, options)?;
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
                    record.subject(&self.subject, &options.scope)?;
                }
                record.raw(b",")?;
                record.string(predicate.as_str())?;
                record.raw(b":[{")?;
                record.object(predicate.as_str(), object, options)?;
                record.raw(b"}")?;
                Some(Tail::Property(predicate.clone()))
            }
        };
        record.first_object_end = record.bytes.len();
        if tail.is_some() {
            record.raw(b"]}")?;
            if self.graph != GraphName::Default {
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
    fn is_type(triple: &Triple, options: &WriteOptions) -> bool {
        !options.use_rdf_type
            && triple.predicate().as_str() == RDF_TYPE
            && matches!(triple.object(), Term::Iri(_) | Term::BlankNode(_))
    }
}
