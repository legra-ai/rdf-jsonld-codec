//! Values in a map by index, node identifier or type (Expansion algorithm
//! step 13.8).

use super::context::{ActiveContext, Container, ProcessFlags};
use super::expander::Expander;
use super::halt::{Expanded, Halt};
use super::object::Entries;
use crate::error::JsonLdErrorCode as Code;
use crate::expand::iri::TRIPLE;
use crate::json::{JsonObject, JsonValue, Key};
use crate::loss::LossKind;
use crate::stack::Stack;

/// What a key of the map adds to each of its items. They share its text, for
/// one key can have many items.
enum IndexEntry {
    Nothing,
    /// The property of a property-valued index, and its value.
    Property(Key, JsonValue),
    Index(Key),
    Id(JsonValue),
    Type(JsonValue),
}

impl Expander<'_> {
    pub(super) fn index_map(
        &self,
        entries: &Entries<'_>,
        key: &str,
        container: Container,
        map: &JsonObject,
    ) -> Expanded<JsonValue> {
        let active = entries.active;
        let index_key = active
            .term(key)
            .and_then(|def| def.index.as_deref())
            .unwrap_or("@index");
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
                map_context = self.contexts.process_scoped(
                    &map_context,
                    &context,
                    base.as_ref(),
                    ProcessFlags::DEFAULT,
                )?;
            }
            let none = active
                .expand_iri_borrowed(index, false, true)
                .is_some_and(|name| name == "@none");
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
            if items.is_empty() {
                continue;
            }
            let entry = if none {
                IndexEntry::Nothing
            } else {
                self.index_entry(active, container, index_key, index)?
            };
            for mut item in items {
                if container.has(Container::GRAPH) && !is_graph_object(&item) {
                    item = graph_object(item, index);
                }
                if let JsonValue::Object(object) = &mut item {
                    entry.add_to(object, index_key)?;
                }
                result.push(item);
            }
        }
        Ok(JsonValue::array(result))
    }

    fn index_entry(
        &self,
        active: &ActiveContext,
        container: Container,
        index_key: &str,
        index: &Key,
    ) -> Expanded<IndexEntry> {
        Ok(
            if container.has(Container::INDEX) && index_key != "@index" {
                let property = active.expand_value(index_key, false, true, self.added)?;
                match property.and_then(JsonValue::into_text) {
                    Some(property) => IndexEntry::Property(
                        property.into(),
                        self.value(active, Some(index_key), &JsonValue::Shared(index.clone()))?,
                    ),
                    None => {
                        if active.is_ignored(index_key, true) {
                            self.contexts.losses.lose(LossKind::InvalidIri, index_key)?;
                        }
                        IndexEntry::Nothing
                    }
                }
            } else if container.has(Container::INDEX) {
                IndexEntry::Index(index.clone())
            } else if container.has(Container::ID) {
                IndexEntry::Id(self.reference(active, index, false)?.into_shared_text())
            } else if container.has(Container::TYPE) {
                match active.expand_value(index, false, true, self.added)? {
                    Some(kind) => IndexEntry::Type(kind.into_shared_text()),
                    None if active.is_ignored(index, true) => {
                        self.contexts.losses.lose(LossKind::InvalidIri, index)?;
                        IndexEntry::Nothing
                    }
                    None => IndexEntry::Type(JsonValue::Shared("".into())),
                }
            } else {
                IndexEntry::Nothing
            },
        )
    }
}

impl IndexEntry {
    /// Add this entry to `item`, for the key `index_key` of a property-valued
    /// index.
    fn add_to(&self, item: &mut JsonObject, index_key: &str) -> Expanded<()> {
        match self {
            Self::Nothing => {}
            Self::Property(property, value) => {
                if item.contains_key("@value") {
                    return Err(Halt::code(Code::InvalidValueObject, index_key));
                }
                if item.contains_key(TRIPLE) {
                    return Err(Halt::code(Code::InvalidTripleTerm, index_key));
                }
                let mut values = vec![value.clone()];
                if let Some(existing) = item.remove(property.as_str()) {
                    values.extend(existing.into_array());
                }
                item.insert(property.clone(), JsonValue::array(values));
            }
            Self::Index(index) => {
                if !item.contains_key("@index") {
                    item.insert("@index".into(), JsonValue::Shared(index.clone()));
                }
            }
            Self::Id(id) => {
                if !item.contains_key("@id") {
                    item.insert("@id".into(), id.clone());
                }
            }
            Self::Type(kind) => {
                let mut types = vec![kind.clone()];
                if let Some(existing) = item.remove("@type") {
                    types.extend(existing.into_array());
                }
                item.insert("@type".into(), JsonValue::array(types));
            }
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
pub(super) fn graph_object(value: JsonValue, name: &Key) -> JsonValue {
    JsonValue::Object(JsonObject::from([(
        Key::from("@graph").in_place_of(name),
        JsonValue::array(value.into_array()),
    )]))
}
