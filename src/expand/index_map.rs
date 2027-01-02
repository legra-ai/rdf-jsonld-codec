//! Values in a map by index, node identifier or type (Expansion algorithm
//! step 13.8).

use super::context::{ActiveContext, Container};
use super::expander::Expander;
use super::halt::{Expanded, Halt};
use super::object::Entries;
use crate::error::JsonLdErrorCode as Code;
use crate::expand::iri::TRIPLE;
use crate::json::{JsonObject, JsonValue, Key};
use crate::loss::LossKind;
use crate::memory::ItemMemory;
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
        // The context for a node in the map.
        let node = match self.rdflib_scoped_contexts {
            true => Some(self.scope(active, Some(key), &JsonObject::new(), false)?),
            false => None,
        };
        let mut result = Vec::new();
        for (index, values) in map {
            let (map_context, is_scoped) =
                self.index_scope(active, node.as_ref(), container, index)?;
            let none = active.is_alias_of(index, "@none");
            let items = Stack::with_room(|| {
                self.array(
                    &map_context,
                    Some(key),
                    values.items(),
                    entries.base_url,
                    is_scoped,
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
                self.index_entry(
                    node.as_deref().unwrap_or(active),
                    container,
                    index_key,
                    index,
                )?
            };
            let places = items.capacity() * size_of::<JsonValue>();
            for mut item in items {
                if container.has(Container::GRAPH) && !is_graph_object(&item) {
                    item = self.graph_object(item, index)?;
                }
                match &mut item {
                    JsonValue::Object(object) => entry.add_to(object, index_key, self.memory)?,
                    _ => entry.check_value(index_key)?,
                }
                self.memory.grow(&mut result, 1)?;
                result.push(item);
            }
            self.memory.release(places);
        }
        Ok(JsonValue::array(result))
    }

    /// The graph that the member `name` implies around `value`.
    pub(super) fn graph_object(&self, value: JsonValue, name: &Key) -> Expanded<JsonValue> {
        self.memory.imply_graph();
        let name = Key::from("@graph").in_place_of(name);
        self.memory.hold(name.place_bytes())?;
        let items = JsonValue::array(value.into_items(self.memory)?);
        let graph = JsonObject::of([(name, items)], self.memory)?;
        Ok(JsonValue::Object(graph))
    }

    fn index_entry(
        &self,
        active: &ActiveContext,
        container: Container,
        index_key: &str,
        index: &Key,
    ) -> Expanded<IndexEntry> {
        let expand = |vocab| {
            let iri = active.expand_value(index, false, vocab, self.added)?;
            let iri = iri.map(|iri| iri.into_held_text(self.memory));
            Expanded::Ok(iri.transpose()?)
        };
        Ok(
            if container.has(Container::INDEX) && index_key != "@index" {
                let property = active.expand_value(index_key, false, true, self.added)?;
                let property = property.map(|property| property.into_held_text(self.memory));
                match property.transpose()? {
                    Some(JsonValue::Shared(property)) => IndexEntry::Property(
                        property,
                        self.value(active, Some(index_key), &JsonValue::Shared(index.clone()))?,
                    ),
                    _ => {
                        if active.is_ignored(index_key) {
                            self.contexts.losses.lose(LossKind::InvalidIri, index_key)?;
                        }
                        IndexEntry::Nothing
                    }
                }
            } else if container.has(Container::INDEX) {
                IndexEntry::Index(index.clone())
            } else if container.has(Container::ID) {
                IndexEntry::Id(
                    self.reference(active, index, false)?
                        .into_held_text(self.memory)?,
                )
            } else if container.has(Container::TYPE) {
                match expand(true)? {
                    Some(kind) => IndexEntry::Type(kind),
                    None if active.is_ignored(index) => {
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
    /// Check that this entry may be at a value, where only a property says
    /// something.
    fn check_value(&self, index_key: &str) -> Expanded<()> {
        match self {
            Self::Property(..) => Err(Halt::code(Code::InvalidValueObject, index_key)),
            Self::Nothing | Self::Index(_) | Self::Id(_) | Self::Type(_) => Ok(()),
        }
    }

    /// Add this entry to `item`, for the key `index_key` of a property-valued
    /// index.
    fn add_to(&self, item: &mut JsonObject, index_key: &str, memory: &ItemMemory) -> Expanded<()> {
        match self {
            Self::Nothing => {}
            Self::Property(property, value) => {
                if item.contains_key("@value") {
                    return self.check_value(index_key);
                }
                if item.contains_key(TRIPLE) {
                    return Err(Halt::code(Code::InvalidTripleTerm, index_key));
                }
                let first = value.held_copy(memory)?;
                Self::put_first(item, property.clone(), first, memory)?;
            }
            Self::Index(index) => {
                if !item.contains_key("@index") {
                    item.put("@index".into(), JsonValue::Shared(index.clone()), memory)?;
                }
            }
            Self::Id(id) => {
                if !item.contains_key("@id") {
                    item.put("@id".into(), id.clone(), memory)?;
                }
            }
            Self::Type(kind) => {
                Self::put_first(item, "@type".into(), kind.clone(), memory)?;
            }
        }
        Ok(())
    }

    /// Give the member `name` of `item` the value `first` before those it has.
    fn put_first(
        item: &mut JsonObject,
        name: Key,
        first: JsonValue,
        memory: &ItemMemory,
    ) -> Expanded<()> {
        let existing = item.remove(name.as_str());
        let existing = existing.map(|value| value.into_items(memory)).transpose()?;
        let existing = existing.unwrap_or_default();
        let count = 1 + existing.len();
        memory.hold(count * size_of::<JsonValue>())?;
        // bounded: by the item, which has these values already.
        let mut values = Vec::with_capacity(count);
        values.push(first);
        memory.release_list(&existing);
        values.extend(existing);
        item.put(name, JsonValue::array(values), memory)?;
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
