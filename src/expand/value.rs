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
        // A value object has at most `@value`, `@direction`, `@language`
        // and `@type`; three members at once.
        let mut result = JsonObject::with_capacity(3);
        result.insert(Key::from("@value"), value.clone());
        match type_mapping {
            Some(kind) if !matches!(kind, "@id" | "@vocab" | "@none") => {
                result.insert("@type".into(), JsonValue::String(kind.to_owned()));
            }
            _ => {
                if matches!(value, JsonValue::String(_)) {
                    let language = match definition.map(|def| &def.language) {
                        Some(Mapping::Value(language)) => Some(language.clone()),
                        Some(Mapping::Null) => None,
                        _ => active.language.clone(),
                    };
                    let direction = match definition.map(|def| &def.direction) {
                        Some(Mapping::Value(direction)) => Some(*direction),
                        Some(Mapping::Null) => None,
                        _ => active.direction,
                    };
                    if let Some(language) = language {
                        result.insert("@language".into(), JsonValue::String(language));
                    }
                    if let Some(direction) = direction {
                        result.insert(
                            "@direction".into(),
                            JsonValue::String(direction.as_str().into()),
                        );
                    }
                }
            }
        }
        JsonValue::Object(result)
    }
}

fn id_object(iri: Option<String>) -> JsonValue {
    JsonValue::Object(JsonObject::from([(
        Key::from("@id"),
        iri.map_or(JsonValue::Null, JsonValue::String),
    )]))
}
