//! Restartable units of expansion work.

use std::sync::Arc;

use iri_rfc3987::Iri;

use crate::expand::context::{ActiveContext, ProcessFlags};
use crate::expand::{Expanded, Expander};
use crate::json::JsonValue;

/// One bounded piece of the document whose expansion can be retried after
/// a remote document is loaded. Expansion is pure, so a retry is exact.
#[derive(Debug)]
pub(super) enum Unit {
    /// A context that replaces the document's top-level active context.
    Context(JsonValue),
    /// The context that the caller gave, in force before the document's.
    CallerContext(JsonValue),
    /// A top-level array element.
    Element(JsonValue),
    /// A whole top-level object.
    Document(JsonValue),
    /// A member of a streamed top-level `@graph`.
    GraphMember(JsonValue),
}

/// What a completed unit produced.
pub(super) enum Outcome {
    Context(Arc<ActiveContext>),
    Expanded(JsonValue),
}

impl Unit {
    /// The context a whole top-level object gives its own members. Expansion
    /// finds it in the context memo.
    pub(super) fn document_context(
        &self,
        expander: Expander<'_>,
        active: &ActiveContext,
        base: Option<&Arc<Iri<String>>>,
    ) -> Expanded<Option<ActiveContext>> {
        let Self::Document(document) = self else {
            return Ok(None);
        };
        document
            .as_object()
            .and_then(|object| object.get("@context"))
            .map(|context| {
                expander
                    .contexts
                    .process(active, context, base, ProcessFlags::DEFAULT)
            })
            .transpose()
    }

    /// Whether this came from the caller and not from the document.
    pub(super) const fn is_callers(&self) -> bool {
        matches!(self, Self::CallerContext(_))
    }

    pub(super) fn run(
        &self,
        expander: Expander<'_>,
        active: &ActiveContext,
        base: Option<&Arc<Iri<String>>>,
    ) -> Expanded<Outcome> {
        match self {
            Self::Context(context) | Self::CallerContext(context) => {
                Ok(Outcome::Context(Arc::new(expander.contexts.process(
                    active,
                    context,
                    base,
                    ProcessFlags::DEFAULT,
                )?)))
            }
            Self::Element(element) => Ok(Outcome::Expanded(
                expander.expand(active, None, element, base, false)?,
            )),
            Self::Document(document) => {
                let expanded = expander.expand(active, None, document, base, false)?;
                Ok(Outcome::Expanded(unwrap_default_graph(expanded)))
            }
            Self::GraphMember(member) => Ok(Outcome::Expanded(expander.expand(
                active,
                Some("@graph"),
                member,
                base,
                false,
            )?)),
        }
    }
}

/// A top-level map with only `@graph` stands for the default graph.
fn unwrap_default_graph(expanded: JsonValue) -> JsonValue {
    match expanded {
        JsonValue::Object(mut object) if object.len() == 1 && object.contains_key("@graph") => {
            object.remove("@graph").unwrap_or(JsonValue::Null)
        }
        other => other,
    }
}
