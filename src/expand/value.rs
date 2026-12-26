//! The Value Expansion algorithm.

use super::context::{ActiveContext, Mapping};
use super::expander::Expander;
use crate::json::{JsonObject, JsonValue, Key};

impl Expander<'_> {
    pub(crate) fn value(
        &self,
        active: &ActiveContext,
        property: Option<&str>,
        value: &JsonValue,
    ) -> JsonValue {
        let definition = property.and_then(|name| active.term(name));
        let type_mapping = definition.and_then(|def| def.type_mapping.as_deref());
        if let JsonValue::String(text) = value {
            match type_mapping {
                Some("@id") => return id_object(active.expand_iri(text, true, false)),
                Some("@vocab") => return id_object(active.expand_iri(text, true, true)),
                _ => {}
            }
        }
        let typed = type_mapping.filter(|kind| !matches!(*kind, "@id" | "@vocab" | "@none"));
        let (language, direction) = match (typed, value) {
            (None, JsonValue::String(_)) => (
                match definition.map(|def| &def.language) {
                    Some(Mapping::Value(language)) => Some(language.as_str()),
                    Some(Mapping::Null) => None,
                    _ => active.language.as_deref(),
                },
                match definition.map(|def| &def.direction) {
                    Some(Mapping::Value(direction)) => Some(*direction),
                    Some(Mapping::Null) => None,
                    _ => active.direction,
                },
            ),
            _ => (None, None),
        };
        let count = 1
            + usize::from(typed.is_some())
            + usize::from(language.is_some())
            + usize::from(direction.is_some());
        // bounded: a value object has at most three of its four members.
        let mut members = Vec::with_capacity(count);
        if let Some(kind) = typed {
            members.push((Key::from("@type"), JsonValue::String(kind.to_owned())));
        }
        if let Some(language) = language {
            members.push((
                Key::from("@language"),
                JsonValue::String(language.to_owned()),
            ));
        }
        if let Some(direction) = direction {
            members.push((
                Key::from("@direction"),
                JsonValue::String(direction.as_str().into()),
            ));
        }
        members.push((Key::from("@value"), value.clone()));
        JsonValue::object(members)
    }
}

fn id_object(iri: Option<String>) -> JsonValue {
    JsonValue::Object(JsonObject::from([(
        Key::from("@id"),
        iri.map_or(JsonValue::Null, JsonValue::String),
    )]))
}
