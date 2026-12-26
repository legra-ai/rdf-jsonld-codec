//! Property entries of a map element (Expansion algorithm steps 13.5 to 14).

use super::context::{ActiveContext, Container, Mapping, ProcessFlags};
use super::expander::{Expander, list_object};
use super::halt::{Expanded, Halt};
use super::keyword::append;
use super::object::Entries;
use crate::error::JsonLdErrorCode as Code;
use crate::expand::iri::TRIPLE;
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
                (Key::from("@type"), JsonValue::String("@json".into())),
            ]))
        } else if let (true, JsonValue::Object(map)) = (container.has(Container::LANGUAGE), value) {
            self.language_map(active, key, map)?
        } else if let (true, JsonValue::Object(map)) = (
            container.has(Container::INDEX)
                || container.has(Container::TYPE)
                || container.has(Container::ID),
            value,
        ) {
            self.index_map(entries, key, container, map)?
        } else {
            self.expand(active, Some(key), value, entries.base_url, false)?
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
            for item in values.items() {
                let JsonValue::String(_) = item else {
                    if *item == JsonValue::Null {
                        continue;
                    }
                    return Err(Halt::code(Code::InvalidLanguageMapValue, key));
                };
                let mut value = JsonObject::from([(Key::from("@value"), item.clone())]);
                let none = language == "@none"
                    || active.expand_iri(language, false, true).as_deref() == Some("@none");
                if !none {
                    value.insert("@language".into(), JsonValue::String(language.to_string()));
                }
                if let Some(direction) = direction {
                    value.insert(
                        "@direction".into(),
                        JsonValue::String(direction.as_str().into()),
                    );
                }
                result.push(JsonValue::Object(value));
            }
        }
        Ok(JsonValue::array(result))
    }

    fn index_map(
        &self,
        entries: &Entries<'_>,
        key: &str,
        container: Container,
        map: &JsonObject,
    ) -> Expanded<JsonValue> {
        let active = entries.active;
        let index_key = active
            .term(key)
            .and_then(|def| def.index.clone())
            .unwrap_or_else(|| "@index".into());
        let mut result = Vec::new();
        for (index, values) in map {
            let mut map_context = active.clone();
            if (container.has(Container::ID) || container.has(Container::TYPE))
                && let Some(previous) = active.previous.get()
            {
                map_context = (**previous).clone();
            }
            if container.has(Container::TYPE)
                && let Some(definition) = map_context.term(index)
                && let Some(context) = definition.context.clone()
            {
                let base = definition.base_url.clone();
                map_context = self.contexts.process(
                    &map_context,
                    &context,
                    base.as_ref(),
                    ProcessFlags::DEFAULT,
                )?;
            }
            let expanded_index = active.expand_iri(index, false, true);
            let none = expanded_index.as_deref() == Some("@none");
            let items = Stack::with_room(|| {
                self.array(
                    &map_context,
                    Some(key),
                    values.items(),
                    entries.base_url,
                    true,
                )
            })?
            .into_array();
            let is_kept = index_key != "@index" && !items.is_empty();
            if container.has(Container::INDEX) && !none && !is_kept {
                self.ignore_index(index);
            }
            for item in items {
                let item = self.index_item(active, container, &index_key, index, none, item)?;
                result.push(item);
            }
        }
        Ok(JsonValue::array(result))
    }

    fn index_item(
        &self,
        active: &ActiveContext,
        container: Container,
        index_key: &str,
        index: &Key,
        none: bool,
        item: JsonValue,
    ) -> Expanded<JsonValue> {
        let mut item = item;
        if container.has(Container::GRAPH) && !is_graph_object(&item) {
            item = graph_object(item, index);
        }
        let JsonValue::Object(object) = &mut item else {
            return Ok(item);
        };
        if container.has(Container::INDEX) && index_key != "@index" && !none {
            let reexpanded = self.value(
                active,
                Some(index_key),
                &JsonValue::String(index.as_str().into()),
            );
            let Some(property) = active.expand_iri(index_key, false, true) else {
                return Ok(item);
            };
            if object.contains_key("@value") {
                return Err(Halt::code(Code::InvalidValueObject, index_key));
            }
            if object.contains_key(TRIPLE) {
                return Err(Halt::code(Code::InvalidTripleTerm, index_key));
            }
            let mut values = vec![reexpanded];
            if let Some(existing) = object.remove(property.as_str()) {
                values.extend(existing.into_array());
            }
            object.insert(property.into(), JsonValue::array(values));
        } else if container.has(Container::INDEX) && !object.contains_key("@index") && !none {
            object.insert("@index".into(), JsonValue::String(index.as_str().into()));
        } else if container.has(Container::ID) && !object.contains_key("@id") && !none {
            let id = active.expand_iri(index, true, false);
            object.insert("@id".into(), id.map_or(JsonValue::Null, JsonValue::String));
        } else if container.has(Container::TYPE) && !none {
            let mut types = vec![JsonValue::String(
                active.expand_iri(index, false, true).unwrap_or_default(),
            )];
            if let Some(existing) = object.remove("@type") {
                types.extend(existing.into_array());
            }
            object.insert("@type".into(), JsonValue::array(types));
        }
        Ok(item)
    }

    pub(super) fn nested(&self, entries: &mut Entries<'_>, element: &JsonObject) -> Expanded<()> {
        let nests = std::mem::take(&mut entries.nests);
        for nest in nests {
            let Some(values) = element.get(nest.as_str()) else {
                continue;
            };
            if let Some(definition) = entries.active.term(&nest)
                && let Some(context) = &definition.context
            {
                let flags = ProcessFlags {
                    override_protected: true,
                    ..ProcessFlags::DEFAULT
                };
                let scoped = self.contexts.process(
                    entries.active,
                    context,
                    definition.base_url.as_ref(),
                    flags,
                )?;
                let mut inner = Entries {
                    active: &scoped,
                    type_scoped: entries.type_scoped,
                    property: entries.property,
                    base_url: entries.base_url,
                    json_type: entries.json_type,
                    result: std::mem::take(&mut entries.result),
                    nests: Default::default(),
                };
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
                self.entries(entries, nested)?;
                self.nested(entries, nested)
            })?;
        }
        Ok(())
    }
}

fn is_graph_object(value: &JsonValue) -> bool {
    value.as_object().is_some_and(|object| {
        object.contains_key("@graph")
            && object
                .keys()
                .all(|key| matches!(key.as_str(), "@graph" | "@id" | "@index" | "@context"))
    })
}

/// The graph that the member `name` implies around `value`.
fn graph_object(value: JsonValue, name: &Key) -> JsonValue {
    JsonValue::Object(JsonObject::from([(
        Key::from("@graph").in_place_of(name),
        JsonValue::array(value.into_array()),
    )]))
}
