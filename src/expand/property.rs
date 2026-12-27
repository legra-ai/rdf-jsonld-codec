//! Property entries of a map element (Expansion algorithm steps 13.5 to 14).

use super::context::{ActiveContext, Container, Mapping, ProcessFlags};
use super::expander::{Expander, list_object};
use super::halt::{Expanded, Halt};
use super::index_map::graph_object;
use super::keyword::append;
use super::object::Entries;
use crate::error::JsonLdErrorCode as Code;
use crate::json::{JsonObject, JsonValue, Key};
use crate::stack::Stack;

impl Expander<'_> {
    pub(super) fn property_entry(
        &self,
        entries: &mut Entries<'_>,
        key: &Key,
        property: Key,
        value: &JsonValue,
    ) -> Expanded<()> {
        let active = entries.active;
        let definition = active.term(key);
        let container = definition.map(|def| def.container).unwrap_or_default();
        let mut expanded = if definition.and_then(|def| def.type_mapping.as_deref())
            == Some("@json")
        {
            JsonValue::Object(JsonObject::from([
                (Key::from("@value"), value.clone()),
                (Key::from("@type"), JsonValue::Shared("@json".into())),
            ]))
        } else if let (true, JsonValue::Object(map)) = (container.has(Container::LANGUAGE), value) {
            self.language_map(active, key, map)?
        } else if let (true, JsonValue::Object(map)) = (
            container.has(Container::INDEX)
                || container.has(Container::TYPE)
                || container.has(Container::ID),
            value,
        ) {
            self.in_list(false)
                .index_map(entries, key, container, map)?
        } else {
            self.in_list(container.has(Container::LIST)).expand(
                active,
                Some(key),
                value,
                entries.base_url,
                false,
            )?
        };
        if expanded == JsonValue::Null {
            return Ok(());
        }
        let is_list = expanded
            .as_object()
            .is_some_and(|o| o.contains_key("@list"));
        if container.has(Container::LIST) && !is_list {
            expanded = list_object(expanded.into_array());
        }
        if container.has(Container::GRAPH)
            && !container.has(Container::ID)
            && !container.has(Container::INDEX)
        {
            expanded = JsonValue::array(
                expanded
                    .into_array()
                    .into_iter()
                    .map(|item| graph_object(item, key))
                    .collect(),
            );
        }
        if definition.is_some_and(|def| def.reverse) {
            let mut map = match entries.result.remove("@reverse") {
                Some(JsonValue::Object(map)) => map,
                _ => JsonObject::new(),
            };
            for item in expanded.items() {
                if item.as_object().is_some_and(JsonObject::is_only_object) {
                    return Err(Halt::code(Code::InvalidReversePropertyValue, key));
                }
            }
            append(&mut map, property, expanded);
            entries
                .result
                .insert("@reverse".into(), JsonValue::Object(map));
        } else {
            append(&mut entries.result, property, expanded);
        }
        Ok(())
    }

    fn language_map(
        &self,
        active: &ActiveContext,
        key: &str,
        map: &JsonObject,
    ) -> Expanded<JsonValue> {
        let definition = active.term(key);
        let direction = match definition.map(|def| &def.direction) {
            Some(Mapping::Value(direction)) => Some(*direction),
            Some(Mapping::Null) => None,
            _ => active.direction,
        };
        let mut result = Vec::new();
        for (language, values) in map {
            let none = language == "@none"
                || active
                    .expand_iri_borrowed(language, false, true)
                    .is_some_and(|name| name == "@none");
            for item in values.items() {
                let JsonValue::String(_) = item else {
                    if *item == JsonValue::Null {
                        continue;
                    }
                    return Err(Halt::code(Code::InvalidLanguageMapValue, key));
                };
                let mut value = JsonObject::from([(Key::from("@value"), item.clone())]);
                if !none {
                    value.insert("@language".into(), JsonValue::Shared(language.clone()));
                }
                if let Some(direction) = direction {
                    let direction = JsonValue::Shared(direction.as_str().into());
                    value.insert("@direction".into(), direction);
                }
                result.push(JsonValue::Object(value));
            }
        }
        Ok(JsonValue::array(result))
    }

    pub(super) fn nested(&self, entries: &mut Entries<'_>, element: &JsonObject) -> Expanded<()> {
        let nests = std::mem::take(&mut entries.nests);
        for nest in nests {
            let Some(values) = element.get(nest.as_str()) else {
                continue;
            };
            if !self.rdflib_scoped_contexts
                && let Some(definition) = entries.active.term(&nest)
                && let Some(context) = &definition.context
            {
                let flags = ProcessFlags {
                    override_protected: true,
                    ..ProcessFlags::DEFAULT
                };
                let scoped = self.contexts.process_scoped(
                    entries.active,
                    context,
                    definition.base_url.as_ref(),
                    flags,
                )?;
                let mut inner = entries.within(&scoped);
                let outcome = self.nest_values(&mut inner, &nest, values);
                entries.result = inner.result;
                outcome?;
                continue;
            }
            self.nest_values(entries, &nest, values)?;
        }
        Ok(())
    }

    fn nest_values(
        &self,
        entries: &mut Entries<'_>,
        nest: &str,
        values: &JsonValue,
    ) -> Expanded<()> {
        for value in values.items() {
            let JsonValue::Object(nested) = value else {
                return Err(Halt::code(Code::InvalidNestValue, nest));
            };
            if nested
                .keys()
                .any(|key| entries.active.is_alias_of(key, "@value"))
            {
                return Err(Halt::code(Code::InvalidNestValue, nest));
            }
            Stack::with_room(|| {
                if !self.rdflib_scoped_contexts {
                    self.entries(entries, nested)?;
                    return self.nested(entries, nested);
                }
                let scoped = self.rdflib_nest_scope(entries.active, nested)?;
                let mut inner = entries.within(&scoped);
                let outcome = self
                    .entries(&mut inner, nested)
                    .and_then(|()| self.nested(&mut inner, nested));
                entries.result = inner.result;
                outcome
            })?;
        }
        Ok(())
    }
}
