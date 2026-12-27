//! Element dispatch of the Expansion algorithm.

use std::sync::Arc;

use iri_rfc3987::Iri;

use super::added::AddedText;
use super::context::{ActiveContext, Container, ContextProcessor, NameMemo, ProcessFlags};
use super::halt::{Expanded, Halt};
use crate::error::JsonLdErrorCode as Code;
use crate::indexes::IndexTally;
use crate::json::{JsonValue, Key};
use crate::loss::LossKind;
use crate::stack::Stack;

/// Expands elements against active contexts and loaded remote documents.
#[derive(Clone, Copy)]
pub(crate) struct Expander<'a> {
    pub(crate) contexts: ContextProcessor<'a>,
    pub(crate) names: &'a NameMemo,
    /// Counts the text that this expansion adds.
    pub(crate) added: &'a AddedText,
    /// Whether a value with a base direction becomes a node of its own.
    pub(crate) compound_literals: bool,
    /// Whether scoped contexts apply where RDFLib applies them.
    pub(crate) rdflib_scoped_contexts: bool,
    /// Whether a datatype that the context maps to null counts as absent.
    pub(crate) ignore_null_datatypes: bool,
    /// Counts the indexes, if that was asked for.
    pub(crate) indexes: Option<&'a IndexTally>,
    /// Whether the element is an item of a list, which has to keep its items.
    pub(crate) in_list: bool,
}

impl Expander<'_> {
    /// This expander, for elements that are items of a list or are not.
    pub(super) fn in_list(self, in_list: bool) -> Self {
        Self { in_list, ..self }
    }

    /// The error for an item that a list would lose because `term` is ignored.
    #[cold]
    pub(super) fn lost_item(term: &str) -> Halt {
        Halt::code(Code::InvalidIriMapping, term)
    }

    /// Note the index `name`, which no statement will have.
    pub(super) fn ignore_index(&self, name: &Key) {
        if let Some(indexes) = self.indexes {
            indexes.add(name);
        }
    }

    /// Expand one element. A `Null` result means the element vanished.
    pub(crate) fn expand(
        &self,
        active: &ActiveContext,
        property: Option<&str>,
        element: &JsonValue,
        base_url: Option<&Arc<Iri<String>>>,
        from_map: bool,
    ) -> Expanded<JsonValue> {
        match element {
            JsonValue::Null => Ok(JsonValue::Null),
            JsonValue::Array(items) => {
                Stack::with_room(|| self.array(active, property, items, base_url, from_map))
            }
            JsonValue::Object(object) => {
                Stack::with_room(|| self.object(active, property, object, base_url, from_map))
            }
            scalar => {
                if property.is_none() || property == Some("@graph") {
                    let text = scalar.canonical();
                    self.contexts.losses.lose(LossKind::FreeFloating, &text)?;
                    return Ok(JsonValue::Null);
                }
                let scoped;
                let mut active = active;
                if let Some(definition) = property.and_then(|name| active.term(name))
                    && let Some(context) = &definition.context
                {
                    scoped = self.contexts.process_scoped(
                        active,
                        context,
                        definition.base_url.as_ref(),
                        ProcessFlags::DEFAULT,
                    )?;
                    active = &scoped;
                }
                self.value(active, property, scalar)
            }
        }
    }

    pub(super) fn array(
        &self,
        active: &ActiveContext,
        property: Option<&str>,
        items: &[JsonValue],
        base_url: Option<&Arc<Iri<String>>>,
        from_map: bool,
    ) -> Expanded<JsonValue> {
        let mut result = Vec::new();
        self.extend(&mut result, active, property, items, base_url, from_map)?;
        Ok(JsonValue::array(result))
    }

    /// Add the expanded `items` to `result`. Items of arrays in arrays go
    /// straight to the outermost one, unless these are lists of lists.
    fn extend(
        &self,
        result: &mut Vec<JsonValue>,
        active: &ActiveContext,
        property: Option<&str>,
        items: &[JsonValue],
        base_url: Option<&Arc<Iri<String>>>,
        from_map: bool,
    ) -> Expanded<()> {
        let list = property
            .and_then(|name| active.term(name))
            .is_some_and(|definition| definition.container.has(Container::LIST));
        for item in items {
            if let JsonValue::Array(inner) = item
                && !list
            {
                Stack::with_room(|| {
                    self.extend(result, active, property, inner, base_url, from_map)
                })?;
                continue;
            }
            let mut expanded = self.expand(active, property, item, base_url, from_map)?;
            if list
                && active.is_1_0()
                && expanded
                    .as_object()
                    .is_some_and(|object| object.contains_key("@list"))
            {
                return Err(Halt::code(Code::ListOfLists, property.unwrap_or_default()));
            }
            if list && matches!(expanded, JsonValue::Array(_)) {
                if active.is_1_0() {
                    return Err(Halt::code(Code::ListOfLists, property.unwrap_or_default()));
                }
                expanded = list_object(expanded.into_array());
            }
            match expanded {
                JsonValue::Array(inner) => result.extend(inner),
                JsonValue::Null => {}
                other => result.push(other),
            }
        }
        Ok(())
    }
}

pub(crate) fn list_object(items: Vec<JsonValue>) -> JsonValue {
    JsonValue::Object([(Key::from("@list"), JsonValue::array(items))].into())
}
