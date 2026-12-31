//! [`NodeFrame`] — a node object that is being walked.

use std::borrow::Cow;

use rdf_structural_model::BlankNodeLabel;

use super::{GraphRef, RdfWalker, Reference};
use crate::json::{JsonObject, JsonValue, Key, ObjectIntoIter};
use crate::loss::{LossKind, LostData};
use crate::rdf::Node;
use crate::rdf::identities::Identities;

/// The entries of a node object still to walk, in walking order: regular
/// properties from the last, then `@included`, `@graph`, `@reverse`
/// properties from the last, and `@type`.
pub(in crate::rdf) struct NodeFrame {
    pub(super) subject: Reference,
    /// Whether the subject is a blank node without an identifier.
    pub(super) unlabelled: bool,
    graph: GraphRef,
    /// Whether a statement of the graph that this node names was found.
    pub(super) has_statements: bool,
    properties: ObjectIntoIter,
    /// The first regular property, read while looking past the keywords.
    first: Option<(Key, JsonValue)>,
    types: Option<JsonValue>,
    /// `@included`, `@graph` and `@reverse`, which few nodes have.
    rare: Option<Box<RareParts>>,
}

/// The keyword entries of a node object that few nodes have.
#[derive(Default)]
pub(super) struct RareParts {
    included: Option<JsonValue>,
    members: Option<JsonValue>,
    /// The name of the member that holds `members`.
    named: Option<Key>,
    reverse: Option<ObjectIntoIter>,
}

/// One piece of work a node frame hands out.
pub(super) enum Part {
    Members(JsonValue, GraphRef),
    Edges(Key, JsonValue, bool),
    Types(JsonValue),
}

impl NodeFrame {
    /// The frame of a node object, identified by its `@id` or a fresh
    /// blank node. Keywords sort before IRIs and blank node identifiers,
    /// so they are read from the front without searching.
    #[inline]
    pub(super) fn new(object: JsonObject, graph: GraphRef, ids: &mut Identities) -> Self {
        Self::of(object, graph, |id| {
            (id.is_none(), RdfWalker::identify(id, ids))
        })
    }

    /// The frame of a node object whose identity is known.
    pub(super) fn known(
        subject: Reference,
        unlabelled: bool,
        object: JsonObject,
        graph: GraphRef,
    ) -> Self {
        Self::of(object, graph, |_| (unlabelled, subject))
    }

    /// The frame of a node object. `identity` gets its `@id`, and tells whether it
    /// has none and what it is.
    #[inline]
    fn of(
        object: JsonObject,
        graph: GraphRef,
        identity: impl FnOnce(Option<JsonValue>) -> (bool, Reference),
    ) -> Self {
        let mut properties = object.into_iter();
        let (mut id, mut types, mut rare, mut first) = (None, None, None::<Box<RareParts>>, None);
        for (key, value) in properties.by_ref() {
            if !key.starts_with('@') {
                first = Some((key, value));
                break;
            }
            match key.as_str() {
                "@id" => id = Some(value),
                "@type" => types = Some(value),
                "@included" => rare.get_or_insert_default().included = Some(value),
                "@graph" => {
                    let rare = rare.get_or_insert_default();
                    rare.members = Some(value);
                    rare.named = Some(key);
                }
                "@reverse" => {
                    if let JsonValue::Object(reverse) = value {
                        rare.get_or_insert_default().reverse = Some(reverse.into_iter());
                    }
                }
                _ => {}
            }
        }
        let (unlabelled, subject) = identity(id);
        Self {
            subject,
            unlabelled,
            graph,
            has_statements: false,
            properties,
            first,
            types,
            rare,
        }
    }

    /// The next part of this frame, which sits at `index` among the frames.
    pub(super) fn next_part(&mut self, index: usize) -> Option<Part> {
        if let Some((key, values)) = self.properties.next_back().or_else(|| self.first.take()) {
            return Some(Part::Edges(key, values, false));
        }
        if let Some(rare) = &mut self.rare {
            if let Some(included) = rare.included.take() {
                return Some(Part::Members(included, self.graph));
            }
            if let Some(members) = rare.members.take() {
                let named = match self.subject {
                    Some(_) => GraphRef::Frame(index),
                    None => GraphRef::Invalid,
                };
                return Some(Part::Members(members, named));
            }
            if let Some(reverse) = &mut rare.reverse
                && let Some((key, values)) = reverse.next_back()
            {
                return Some(Part::Edges(key, values, true));
            }
        }
        self.types.take().map(Part::Types)
    }

    /// Note whether the graph that this node names, if any, has statements.
    pub(super) fn note_graph(&self, ids: &mut Identities) {
        let member = self.rare.as_ref().and_then(|rare| rare.named.as_ref());
        let (Some(member), Some(name)) = (member, &self.subject) else {
            return;
        };
        if self.has_statements {
            // No other node object can mention an unlabelled graph.
            if !self.unlabelled {
                ids.graphs.fill(name);
            }
            return;
        }
        let text = match name {
            Node::Iri(name) => Cow::Borrowed(name.as_str()),
            Node::Blank(name) => BlankNodeLabel::document_label(name.label())
                .map_or(Cow::Borrowed("@graph"), |label| format!("_:{label}").into()),
        };
        let lost = LostData::new(LossKind::EmptyGraph, text).of_member(member);
        let lost = if self.unlabelled {
            Some(lost)
        } else {
            ids.graphs.leave_empty(name, lost)
        };
        if let Some(lost) = lost {
            ids.losses.push(lost);
        }
    }

    pub(super) fn graph(&self) -> GraphRef {
        self.graph
    }
}
