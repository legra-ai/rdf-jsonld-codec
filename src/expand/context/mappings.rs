//! Container and value mappings of the Create Term Definition algorithm.

use super::term::{Container, Direction, Mapping, TermDefinition};
use super::{ActiveContext, ContextProcessor};
use crate::error::JsonLdErrorCode as Code;
use crate::expand::halt::{Expanded, Halt};
use crate::json::{JsonObject, JsonValue};

impl ContextProcessor<'_> {
    pub(super) fn container(
        active: &ActiveContext,
        term: &str,
        value: &JsonValue,
    ) -> Expanded<Container> {
        let invalid = || Halt::code(Code::InvalidContainerMapping, term);
        if active.is_1_0() {
            let JsonValue::String(text) = value else {
                return Err(invalid());
            };
            return match text.as_str() {
                "@list" | "@set" | "@index" | "@language" => {
                    Container::keyword(text).ok_or_else(invalid)
                }
                _ => Err(invalid()),
            };
        }
        let mut container = Container::default();
        for item in value.items() {
            let keyword = item
                .as_str()
                .and_then(Container::keyword)
                .ok_or_else(invalid)?;
            container = container.with(keyword);
        }
        let rest = container.without(Container::SET);
        let valid = match value {
            JsonValue::String(_) => true,
            JsonValue::Array(items) if items.len() == 1 => true,
            JsonValue::Array(_) => {
                if container.has(Container::LIST) {
                    false
                } else if rest.has(Container::GRAPH) {
                    rest.without(Container::GRAPH)
                        .without(Container::ID)
                        .without(Container::INDEX)
                        .is_empty()
                        && !(rest.has(Container::ID) && rest.has(Container::INDEX))
                } else {
                    [
                        Container::INDEX,
                        Container::ID,
                        Container::TYPE,
                        Container::LANGUAGE,
                    ]
                    .contains(&rest)
                        || rest.is_empty()
                }
            }
            _ => false,
        };
        if !valid {
            return Err(invalid());
        }
        Ok(container)
    }

    pub(super) fn value_mappings(
        &self,
        active: &ActiveContext,
        term: &str,
        map: &JsonObject,
        definition: &mut TermDefinition,
    ) -> Expanded<()> {
        if let Some(language) = map.get("@language")
            && !map.contains_key("@type")
        {
            definition.language = match language {
                JsonValue::Null => Mapping::Null,
                JsonValue::String(text) => Mapping::Value(text.to_ascii_lowercase().into()),
                _ => return Err(Halt::code(Code::InvalidLanguageMapping, term)),
            };
        }
        if let Some(direction) = map.get("@direction")
            && !map.contains_key("@type")
        {
            definition.direction = match direction {
                JsonValue::Null => Mapping::Null,
                JsonValue::String(text) => Mapping::Value(
                    Direction::parse(text)
                        .ok_or_else(|| Halt::code(Code::InvalidBaseDirection, term))?,
                ),
                _ => return Err(Halt::code(Code::InvalidBaseDirection, term)),
            };
        }
        if let Some(nest) = map.get("@nest") {
            if active.is_1_0() {
                return Err(Halt::code(Code::InvalidTermDefinition, term));
            }
            match nest {
                JsonValue::String(text) if text == "@nest" || !active.is_keyword(text) => {
                    definition.nest = Some(text.clone());
                }
                _ => return Err(Halt::code(Code::InvalidNestValue, term)),
            }
        }
        if let Some(prefix) = map.get("@prefix") {
            if active.is_1_0() || term.contains(':') || term.contains('/') {
                return Err(Halt::code(Code::InvalidTermDefinition, term));
            }
            let JsonValue::Boolean(prefix) = prefix else {
                return Err(Halt::code(Code::InvalidPrefixValue, term));
            };
            if *prefix
                && definition
                    .iri
                    .as_deref()
                    .is_some_and(|iri| active.is_keyword(iri))
            {
                return Err(Halt::code(Code::InvalidTermDefinition, term));
            }
            definition.prefix = *prefix;
        }
        Ok(())
    }
}
