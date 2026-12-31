//! Expansion of a map element (Expansion algorithm steps 7 to 20).

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::context::{ActiveContext, ProcessFlags};
use super::expander::Expander;
use super::halt::{Expanded, Halt};
use crate::error::JsonLdErrorCode as Code;
use crate::expand::iri::{KeywordSet, TRIPLE, is_absolute};
use crate::json::{JsonObject, JsonValue};
use crate::loss::LossKind;
use crate::stack::Stack;

/// The contexts and accumulators shared by the entries of one map.
pub(super) struct Entries<'c> {
    pub(super) active: &'c ActiveContext,
    pub(super) type_scoped: &'c ActiveContext,
    pub(super) property: Option<&'c str>,
    pub(super) base_url: Option<&'c Arc<Iri<String>>>,
    /// Whether the map's first type expands to `@json`.
    pub(super) json_type: bool,
    pub(super) result: JsonObject,
    pub(super) nests: BTreeSet<String>,
}

impl<'c> Entries<'c> {
    /// These entries, for a map in `@nest` with the context `active`. The
    /// caller moves the result back.
    pub(super) fn within<'n>(&mut self, active: &'n ActiveContext) -> Entries<'n>
    where
        'c: 'n,
    {
        Entries {
            active,
            type_scoped: self.type_scoped,
            property: self.property,
            base_url: self.base_url,
            json_type: self.json_type,
            result: std::mem::take(&mut self.result),
            nests: BTreeSet::new(),
        }
    }
}

impl Expander<'_> {
    pub(super) fn object(
        &self,
        active: &ActiveContext,
        property: Option<&str>,
        element: &JsonObject,
        base_url: Option<&Arc<Iri<String>>>,
        from_map: bool,
    ) -> Expanded<JsonValue> {
        let mut current = self.scope(active, property, element, from_map)?;
        let ended = match current {
            // RDFLib finds the types where the node is, also if a context ends.
            Cow::Borrowed(_) if self.rdflib_scoped_contexts => Some(active),
            _ => None,
        };
        if let Some(context) = element.get("@context") {
            current = Cow::Owned(self.contexts.process(
                &current,
                context,
                base_url,
                ProcessFlags::DEFAULT,
            )?);
        }
        let type_scoped = current.clone();
        let types = match ended {
            Some(active) if !element.contains_key("@context") => active,
            _ => &*type_scoped,
        };
        let mut json_type = false;
        let mut first_type = true;
        for (key, value) in element {
            if !type_scoped.is_alias_of(key, "@type") {
                continue;
            }
            current = self.type_scoped(current, types, value)?;
            if first_type {
                first_type = false;
                json_type = value
                    .items()
                    .last()
                    .and_then(JsonValue::as_str)
                    .is_some_and(|last| current.is_alias_of(last, "@json"));
            }
        }
        let mut entries = Entries {
            active: &current,
            type_scoped: &type_scoped,
            property,
            base_url,
            json_type,
            result: JsonObject::with_room(element.len(), self.memory)?,
            nests: BTreeSet::new(),
        };
        self.entries(&mut entries, element)?;
        self.nested(&mut entries, element)?;
        let result = entries.result;
        if result.contains_key("@value")
            && result.get("@type") == Some(&JsonValue::Null)
            && let Some(name) = Self::ignored_datatype(&type_scoped, element)
        {
            // Without its datatype it would be another value.
            return if self.in_list {
                Err(Self::lost_item(name))
            } else {
                Ok(JsonValue::Null)
            };
        }
        let finished = self.finish(&current, property, result)?;
        if self.in_list
            && finished == JsonValue::Null
            && let Some(term) = Self::ignored_member(&current, element)
        {
            return Err(Self::lost_item(term));
        }
        Ok(finished)
    }

    /// The name of a member of `element` that is an ignored term.
    #[cold]
    fn ignored_member<'e>(active: &ActiveContext, element: &'e JsonObject) -> Option<&'e str> {
        element.iter().find_map(|(key, value)| {
            if active.is_ignored(key) {
                return Some(key.as_str());
            }
            let nested = value.items().iter().filter_map(JsonValue::as_object);
            let mut nested = nested.filter(|_| active.is_alias_of(key, "@nest"));
            nested.find_map(|map| Stack::with_room(|| Self::ignored_member(active, map)))
        })
    }

    /// The datatype in the value object `element` that is a compact IRI with an
    /// ignored prefix.
    #[cold]
    fn ignored_datatype<'e>(active: &ActiveContext, element: &'e JsonObject) -> Option<&'e str> {
        let mut types = element
            .iter()
            .filter(|(key, _)| active.is_alias_of(key, "@type"));
        types
            .find_map(|(_, value)| value.as_str())
            .filter(|name| active.has_ignored_prefix(name))
    }

    /// Apply the scoped contexts of the type names in `value`, in
    /// lexicographic order of the names.
    pub(super) fn type_scoped<'c>(
        &self,
        mut current: Cow<'c, ActiveContext>,
        type_scoped: &ActiveContext,
        value: &JsonValue,
    ) -> Expanded<Cow<'c, ActiveContext>> {
        let scoped = |term: &&str| {
            type_scoped
                .term(term)
                .is_some_and(|definition| definition.context.is_some())
        };
        let names = || value.items().iter().filter_map(JsonValue::as_str);
        if !names().any(|term| scoped(&term)) {
            return Ok(current);
        }
        // bounded: the type names of one bounded map entry.
        let mut terms: Vec<&str> = names().filter(scoped).collect();
        terms.sort_unstable();
        for term in terms {
            if let Some(definition) = type_scoped.term(term)
                && let Some(context) = &definition.context
            {
                let flags = ProcessFlags {
                    propagate: false,
                    ..ProcessFlags::DEFAULT
                };
                current = Cow::Owned(self.contexts.process_scoped(
                    &current,
                    context,
                    definition.base_url.as_ref(),
                    flags,
                )?);
            }
        }
        Ok(current)
    }

    fn finish(
        &self,
        active: &ActiveContext,
        property: Option<&str>,
        mut result: JsonObject,
    ) -> Expanded<JsonValue> {
        if result.get("@type") == Some(&JsonValue::Null) && !result.contains_key("@value") {
            result.remove("@type");
        }
        if active.keywords == KeywordSet::WithTriple && result.contains_key(TRIPLE) {
            if result.len() > 1 {
                return Err(Halt::code(
                    Code::InvalidTripleTerm,
                    "@triple with another entry",
                ));
            }
        } else if let Some(value) = result.get("@value") {
            Self::check_value_object(&result, value)?;
            let json = result.get("@type").and_then(JsonValue::as_str) == Some("@json");
            if *value == JsonValue::Null && !json {
                return Ok(JsonValue::Null);
            }
        } else if let Some(kind) = result.get_mut("@type") {
            if !matches!(kind, JsonValue::Array(_)) {
                let first = std::mem::replace(kind, JsonValue::Null);
                *kind = JsonValue::single(first, self.memory)?;
            }
        } else if result.contains_key("@set") || result.contains_key("@list") {
            if result
                .keys()
                .any(|key| !matches!(key.as_str(), "@set" | "@list" | "@index"))
                || (result.contains_key("@set") && result.contains_key("@list"))
            {
                return Err(Halt::code(Code::InvalidSetOrListObject, "@set or @list"));
            }
            if let Some(set) = result.remove("@set") {
                self.memory.release(result.place_bytes());
                return Ok(set);
            }
        }
        if result.len() == 1 && result.contains_key("@language") {
            return Ok(JsonValue::Null);
        }
        if property.is_none() || property == Some("@graph") {
            let floating = result.is_empty()
                || result.contains_key("@value")
                || result.contains_key("@list")
                || result.contains_key(TRIPLE)
                || (result.len() == 1 && result.contains_key("@id"));
            if floating {
                if result
                    .keys()
                    .any(|key| matches!(key.as_str(), "@value" | "@list") || *key == TRIPLE)
                {
                    self.contexts
                        .losses
                        .lose(LossKind::FreeFloating, property.unwrap_or("@value"))?;
                }
                return Ok(JsonValue::Null);
            }
        }
        Ok(JsonValue::Object(result))
    }

    fn check_value_object(result: &JsonObject, value: &JsonValue) -> Expanded<()> {
        let invalid = |detail: &str| Err(Halt::code(Code::InvalidValueObject, detail));
        if result.keys().any(|key| {
            !matches!(
                key.as_str(),
                "@direction" | "@index" | "@language" | "@type" | "@value"
            )
        }) {
            return invalid("unexpected entry");
        }
        let kind = result.get("@type");
        if kind.is_some() && (result.contains_key("@language") || result.contains_key("@direction"))
        {
            return invalid("@type with @language or @direction");
        }
        if kind.and_then(JsonValue::as_str) == Some("@json") {
            return Ok(());
        }
        if *value == JsonValue::Null {
            return Ok(());
        }
        if !value.is_scalar() {
            return Err(Halt::code(Code::InvalidValueObjectValue, "@value"));
        }
        if result.contains_key("@language") && !value.is_string() {
            return Err(Halt::code(Code::InvalidLanguageTaggedValue, "@language"));
        }
        if let Some(kind) = kind
            && !kind.as_str().is_some_and(is_absolute)
        {
            return Err(Halt::code(Code::InvalidTypedValue, "@type"));
        }
        Ok(())
    }
}
