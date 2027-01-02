//! The Value Expansion algorithm.

use super::context::{ActiveContext, Mapping};
use super::expander::Expander;
use super::halt::Expanded;
use crate::json::{JsonObject, JsonValue, Key};
use crate::loss::LossKind;

impl Expander<'_> {
    /// The node identifier that `text` expands to. For text without a meaning
    /// it is null, and the node then has no statements.
    pub(super) fn reference(
        &self,
        active: &ActiveContext,
        text: &str,
        vocab: bool,
    ) -> Expanded<JsonValue> {
        if let Some(iri) = active.expand_value(text, true, vocab, self.added)? {
            return Ok(iri);
        }
        let kind = match active.is_ignored(text) {
            true if self.in_list => return Err(Self::lost_item(text)),
            true => LossKind::InvalidIri,
            false => LossKind::Keyword,
        };
        self.contexts.losses.lose(kind, text)?;
        Ok(JsonValue::Null)
    }

    /// The value object of the scalar `value`. Without a datatype, a language or a
    /// direction that is the scalar itself: see [`JsonValue::is_only_object`].
    pub(crate) fn value(
        &self,
        active: &ActiveContext,
        property: Option<&str>,
        value: &JsonValue,
    ) -> Expanded<JsonValue> {
        let definition = property.and_then(|name| active.term(name));
        let type_mapping = definition.and_then(|def| def.type_mapping.as_ref());
        let vocab = match type_mapping.map(Key::as_str) {
            Some("@id") => Some(false),
            Some("@vocab") => Some(true),
            _ => None,
        };
        if let (Some(vocab), Some(text)) = (vocab, value.as_str()) {
            let id = (Key::from("@id"), self.reference(active, text, vocab)?);
            return Ok(JsonValue::Object(JsonObject::of([id], self.memory)?));
        }
        let typed =
            type_mapping.filter(|kind| !matches!(kind.as_str(), "@id" | "@vocab" | "@none"));
        let (language, direction) = if typed.is_none() && value.is_string() {
            (
                match definition.map(|def| &def.language) {
                    Some(Mapping::Value(language)) => Some(language.clone()),
                    Some(Mapping::Null) => None,
                    _ => active.language.clone().map(Key::from),
                },
                match definition.map(|def| &def.direction) {
                    Some(Mapping::Value(direction)) => Some(*direction),
                    Some(Mapping::Null) => None,
                    _ => active.direction,
                },
            )
        } else {
            (None, None)
        };
        let count = 1
            + usize::from(typed.is_some())
            + usize::from(language.is_some())
            + usize::from(direction.is_some());
        if count == 1 {
            return Ok(value.held_copy(self.memory)?);
        }
        self.memory.hold(JsonObject::list_bytes(count))?;
        // bounded: a value object has at most three of its four members.
        let mut members = Vec::with_capacity(count);
        if let Some(kind) = typed {
            // The value does not write its datatype: the term has it.
            active.resolved.check(kind.len(), 0)?;
            members.push((Key::from("@type"), JsonValue::Shared(kind.clone())));
        }
        if let Some(language) = language {
            members.push((Key::from("@language"), JsonValue::Shared(language)));
        }
        if let Some(direction) = direction {
            let direction = Key::from(direction.as_str());
            members.push((Key::from("@direction"), JsonValue::Shared(direction)));
        }
        members.push((Key::from("@value"), value.held_copy(self.memory)?));
        Ok(JsonValue::object(members))
    }
}
