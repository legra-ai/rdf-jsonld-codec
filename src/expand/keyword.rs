//! Keyword entries of a map element (Expansion algorithm step 13.4).

use super::context::ActiveContext;
use super::expander::Expander;
use super::halt::{Expanded, Halt};
use super::object::Entries;
use crate::error::JsonLdErrorCode as Code;
use crate::expand::iri::{TRIPLE, has_keyword_form};
use crate::json::{JsonObject, JsonValue, Key};
use crate::loss::LossKind;

impl Expander<'_> {
    pub(super) fn entries(&self, entries: &mut Entries<'_>, element: &JsonObject) -> Expanded<()> {
        for (key, value) in element {
            if key == "@context" {
                continue;
            }
            let Some(expanded) = entries.active.expand_key(key, self.names, self.added)? else {
                if has_keyword_form(key) {
                    self.contexts
                        .losses
                        .lose_member(LossKind::Keyword, key, key)?;
                } else if entries.active.is_ignored(key) {
                    self.contexts
                        .losses
                        .lose_member(LossKind::UnmappedMember, key, key)?;
                }
                continue;
            };
            self.added.check()?;
            if entries.active.is_keyword(&expanded) {
                self.keyword(entries, key, &expanded, value)?;
            } else if expanded.contains(':') {
                self.property_entry(entries, key, expanded, value)?;
            } else if entries.active.vocab.is_some() {
                self.contexts
                    .losses
                    .lose_member(LossKind::RelativeIri, &expanded, key)?;
            } else {
                self.contexts
                    .losses
                    .lose_member(LossKind::UnmappedMember, key, key)?;
            }
        }
        Ok(())
    }

    fn keyword(
        &self,
        entries: &mut Entries<'_>,
        key: &Key,
        keyword: &str,
        value: &JsonValue,
    ) -> Expanded<()> {
        let active = entries.active;
        if entries.property == Some("@reverse") {
            return Err(Halt::code(Code::InvalidReversePropertyMap, key));
        }
        let merges = !active.is_1_0() && matches!(keyword, "@included" | "@type");
        if entries.result.contains_key(keyword) && !merges {
            return Err(Halt::code(Code::CollidingKeywords, keyword));
        }
        let expanded = match keyword {
            "@id" => {
                let JsonValue::String(id) = value else {
                    return Err(Halt::code(Code::InvalidIdValue, key));
                };
                let id = self.reference(active, id, false)?;
                entries.result.insert("@id".into(), id);
                return Ok(());
            }
            "@type" => self.types(entries, key, value)?,
            "@graph" => JsonValue::array(
                self.in_list(false)
                    .expand(active, Some("@graph"), value, entries.base_url, false)?
                    .into_array(),
            ),
            "@included" => {
                if active.is_1_0() {
                    return Ok(());
                }
                self.included(entries, value)?
            }
            "@value" => {
                if entries.json_type {
                    if active.is_1_0() {
                        return Err(Halt::code(Code::InvalidValueObjectValue, key));
                    }
                    entries.result.insert("@value".into(), value.clone());
                    return Ok(());
                } else if value.is_scalar() || *value == JsonValue::Null {
                    if *value == JsonValue::Null {
                        entries.result.insert("@value".into(), JsonValue::Null);
                        return Ok(());
                    }
                    value.clone()
                } else {
                    return Err(Halt::code(Code::InvalidValueObjectValue, key));
                }
            }
            "@language" => match value {
                JsonValue::String(_) => value.clone(),
                _ => return Err(Halt::code(Code::InvalidLanguageTaggedString, key)),
            },
            "@direction" => {
                if active.is_1_0() {
                    return Ok(());
                }
                match value.as_str() {
                    Some("ltr" | "rtl") => value.clone(),
                    _ => return Err(Halt::code(Code::InvalidBaseDirection, key)),
                }
            }
            "@index" => match value {
                JsonValue::String(_) => {
                    self.ignore_index(key);
                    value.clone()
                }
                _ => return Err(Halt::code(Code::InvalidIndexValue, key)),
            },
            "@list" => {
                if entries.property.is_none() || entries.property == Some("@graph") {
                    return self.contexts.losses.lose(LossKind::FreeFloating, key);
                }
                let items = self
                    .in_list(true)
                    .expand(active, entries.property, value, entries.base_url, false)?
                    .into_array();
                if active.is_1_0()
                    && items
                        .iter()
                        .any(|item| item.as_object().is_some_and(|o| o.contains_key("@list")))
                {
                    return Err(Halt::code(Code::ListOfLists, key));
                }
                JsonValue::array(items)
            }
            "@set" => self.expand(active, entries.property, value, entries.base_url, false)?,
            "@reverse" => return self.reverse(entries, key, value),
            "@nest" => {
                entries.nests.insert(key.as_str().to_owned());
                return Ok(());
            }
            TRIPLE => {
                let node = self.triple_node(entries, value)?;
                entries.result.insert(TRIPLE.into(), node);
                return Ok(());
            }
            _ => {
                return self
                    .contexts
                    .losses
                    .lose_member(LossKind::Keyword, key, key);
            }
        };
        // A value whose type is null is an error, which is found at its end.
        let is_null_type = || {
            keyword == "@type"
                && !(self.ignore_null_datatypes && Self::is_null_term(entries.type_scoped, value))
        };
        if expanded != JsonValue::Null || is_null_type() {
            let name = Key::new(keyword).in_place_of(key);
            entries.result.insert(name, expanded);
        }
        Ok(())
    }

    /// Whether `value` is a term that the document itself maps to null.
    fn is_null_term(active: &ActiveContext, value: &JsonValue) -> bool {
        let definition = value.as_str().and_then(|name| active.term(name));
        definition.is_some_and(|definition| definition.iri.is_none() && !definition.is_ignored)
    }

    fn types(
        &self,
        entries: &mut Entries<'_>,
        key: &str,
        value: &JsonValue,
    ) -> Expanded<JsonValue> {
        let strings = match value {
            JsonValue::String(_) => true,
            JsonValue::Array(items) => items
                .iter()
                .all(|item| matches!(item, JsonValue::String(_))),
            _ => false,
        };
        if !strings {
            return Err(Halt::code(Code::InvalidTypeValue, key));
        }
        for text in value.items().iter().filter_map(JsonValue::as_str) {
            if has_keyword_form(text) && !entries.type_scoped.is_keyword(text) {
                self.contexts.losses.lose(LossKind::Keyword, text)?;
            }
        }
        let expand = |text: &str| {
            let types = entries.type_scoped;
            let expanded = types.expand_value(text, true, true, self.added)?;
            if expanded.is_none() && types.is_ignored(text) {
                self.contexts.losses.lose(LossKind::InvalidIri, text)?;
            }
            Expanded::Ok(expanded)
        };
        let mut expanded = match value {
            JsonValue::String(text) => expand(text)?.unwrap_or(JsonValue::Null),
            items => JsonValue::array(
                items
                    .items()
                    .iter()
                    .filter_map(JsonValue::as_str)
                    .filter_map(|text| expand(text).transpose())
                    .collect::<Expanded<_>>()?,
            ),
        };
        if let Some(existing) = entries.result.remove("@type")
            && existing != JsonValue::Null
        {
            let mut merged = existing.into_array();
            merged.extend(expanded.into_array());
            expanded = JsonValue::array(merged);
        }
        Ok(expanded)
    }

    fn included(&self, entries: &mut Entries<'_>, value: &JsonValue) -> Expanded<JsonValue> {
        let mut items = self
            .in_list(false)
            .expand(entries.active, None, value, entries.base_url, false)?
            .into_array();
        for item in &items {
            let node = item.as_object().is_some_and(|object| {
                !object.contains_key("@value")
                    && !object.contains_key("@list")
                    && !object.contains_key("@set")
            });
            if !node {
                return Err(Halt::code(Code::InvalidIncludedValue, "@included"));
            }
        }
        if let Some(existing) = entries.result.remove("@included") {
            let mut merged = existing.into_array();
            merged.append(&mut items);
            items = merged;
        }
        Ok(JsonValue::array(items))
    }

    fn reverse(&self, entries: &mut Entries<'_>, key: &str, value: &JsonValue) -> Expanded<()> {
        if !matches!(value, JsonValue::Object(_)) {
            return Err(Halt::code(Code::InvalidReverseValue, key));
        }
        let expanded = self.in_list(false).expand(
            entries.active,
            Some("@reverse"),
            value,
            entries.base_url,
            // Else the map leaves the context of the type, as any object does.
            self.rdflib_scoped_contexts,
        )?;
        let JsonValue::Object(mut expanded) = expanded else {
            return Ok(());
        };
        if let Some(JsonValue::Object(forward)) = expanded.remove("@reverse") {
            for (property, items) in forward {
                append(&mut entries.result, property, items);
            }
        }
        if expanded.is_empty() {
            return Ok(());
        }
        let mut map = match entries.result.remove("@reverse") {
            Some(JsonValue::Object(map)) => map,
            _ => JsonObject::new(),
        };
        for (property, items) in expanded {
            for item in items.items() {
                if item.as_object().is_some_and(JsonObject::is_only_object) {
                    return Err(Halt::code(
                        Code::InvalidReversePropertyValue,
                        property.as_str(),
                    ));
                }
            }
            append(&mut map, property, items);
        }
        entries
            .result
            .insert("@reverse".into(), JsonValue::Object(map));
        Ok(())
    }
}

/// Append values to a property, always keeping an array. A new property
/// takes an array value as it is.
pub(super) fn append(object: &mut JsonObject, property: Key, values: JsonValue) {
    let mut values = Some(values);
    let slot = object.slot(property, || {
        JsonValue::array(values.take().map_or_else(Vec::new, JsonValue::into_array))
    });
    let Some(values) = values else {
        return;
    };
    if !matches!(slot, JsonValue::Array(_)) {
        *slot = JsonValue::array(vec![std::mem::replace(slot, JsonValue::Null)]);
    }
    if let JsonValue::Array(items) = slot {
        match values {
            JsonValue::Array(more) => items.extend(more),
            one => items.push(one),
        }
    }
}
