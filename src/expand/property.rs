//! Property entries of a map element (Expansion algorithm steps 13.5 to 14).

use super::context::{ActiveContext, Container, Mapping, ProcessFlags};
use super::expander::Expander;
use super::halt::{Expanded, Halt};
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
            let members = [
                (Key::from("@value"), self.json_value(value)?),
                (Key::from("@type"), JsonValue::Shared("@json".into())),
            ];
            JsonValue::Object(JsonObject::of(members, self.memory)?)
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
            let list = container.has(Container::LIST);
            let waiting = list.then(|| self.memory.begin_list());
            let expanded =
                self.in_list(list)
                    .expand(active, Some(key), value, entries.base_url, false)?;
            if let Some(waiting) = waiting {
                self.memory.end_list(waiting, expanded.items());
            }
            expanded
        };
        if expanded == JsonValue::Null {
            return Ok(());
        }
        let is_list = expanded
            .as_object()
            .is_some_and(|o| o.contains_key("@list"));
        if container.has(Container::LIST) && !is_list {
            expanded = self.list_object(expanded)?;
        }
        if container.has(Container::GRAPH)
            && !container.has(Container::ID)
            && !container.has(Container::INDEX)
        {
            let mut items = expanded.into_items(self.memory)?;
            for item in &mut items {
                *item = self.graph_object(std::mem::replace(item, JsonValue::Null), key)?;
            }
            expanded = JsonValue::array(items);
        }
        if definition.is_some_and(|def| def.reverse) {
            let mut map = match entries.result.remove("@reverse") {
                Some(JsonValue::Object(map)) => map,
                _ => JsonObject::new(),
            };
            for item in expanded.items() {
                if item.is_only_object() {
                    return Err(Halt::code(Code::InvalidReversePropertyValue, key));
                }
            }
            self.append(&mut map, property, expanded)?;
            entries
                .result
                .put("@reverse".into(), JsonValue::Object(map), self.memory)?;
        } else {
            self.append(&mut entries.result, property, expanded)?;
        }
        Ok(())
    }

    /// A copy of `value`, which becomes a JSON literal.
    pub(super) fn json_value(&self, value: &JsonValue) -> Expanded<JsonValue> {
        self.memory
            .expect_literal(value.literal_bytes(self.json_literals));
        Ok(value.held_copy(self.memory)?)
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
            let none = active.is_alias_of(language, "@none");
            for item in values.items() {
                let JsonValue::String(_) = item else {
                    if *item == JsonValue::Null {
                        continue;
                    }
                    return Err(Halt::code(Code::InvalidLanguageMapValue, key));
                };
                let text = item.held_copy(self.memory)?;
                if none && direction.is_none() {
                    self.memory.grow(&mut result, 1)?;
                    result.push(text);
                    continue;
                }
                let mut value = JsonObject::of([(Key::from("@value"), text)], self.memory)?;
                if !none {
                    let language = JsonValue::Shared(language.clone());
                    value.put("@language".into(), language, self.memory)?;
                }
                if let Some(direction) = direction {
                    let direction = JsonValue::Shared(direction.as_str().into());
                    value.put("@direction".into(), direction, self.memory)?;
                }
                self.memory.grow(&mut result, 1)?;
                result.push(JsonValue::Object(value));
            }
        }
        Ok(JsonValue::array(result))
    }

    pub(super) fn nested(&self, entries: &mut Entries<'_>, element: &JsonObject) -> Expanded<()> {
        let nests = std::mem::take(&mut entries.nests);
        let bytes = nests.iter().map(|nest| Self::nest_bytes(nest)).sum();
        self.memory.release(bytes);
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

    /// What it takes to remember the name of a nest.
    pub(super) const fn nest_bytes(name: &str) -> usize {
        const PLACE: usize = 300;
        PLACE + name.len()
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
