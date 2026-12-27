//! The value of `@triple`: a node object that stands for one triple.

use rdf_structural_model::{MAX_TRIPLE_TERM_DEPTH, NestingDepth};

use super::expander::Expander;
use super::halt::{Expanded, Halt};
use super::object::Entries;
use crate::error::JsonLdErrorCode as Code;
use crate::expand::iri::TRIPLE;
use crate::json::{JsonObject, JsonValue};

impl Expander<'_> {
    /// The expanded node object of a triple term. It is checked here to
    /// stand for exactly one triple, so conversion to RDF cannot fail.
    pub(super) fn triple_node(
        &self,
        entries: &Entries<'_>,
        value: &JsonValue,
    ) -> Expanded<JsonValue> {
        if !matches!(value, JsonValue::Object(_)) {
            return Err(invalid("the value is not a node object"));
        }
        let node =
            self.in_list(false)
                .expand(entries.active, None, value, entries.base_url, false)?;
        // An object without properties, or with only `@id`, vanishes.
        let JsonValue::Object(object) = &node else {
            return Err(invalid("the node has no property"));
        };
        self.check_triple(object)?;
        Ok(node)
    }

    fn check_triple(&self, node: &JsonObject) -> Expanded<()> {
        let mut object = None;
        let mut triples = 0;
        for (key, values) in node {
            match key.as_str() {
                "@id" | "@index" => {}
                "@type" => triples += values.items().len(),
                keyword if keyword.starts_with('@') => return Err(invalid(keyword)),
                _ => {
                    triples += values.items().len();
                    object = values.items().first();
                }
            }
        }
        if triples != 1 {
            return Err(invalid("the node does not stand for exactly one triple"));
        }
        match object.and_then(JsonValue::as_object) {
            Some(object) => self.check_object(object),
            None => Ok(()),
        }
    }

    /// The object of the triple must add no triples of its own.
    fn check_object(&self, object: &JsonObject) -> Expanded<()> {
        if let Some(nested) = object.get(TRIPLE) {
            return check_depth(nested);
        }
        if object.contains_key("@value") {
            return if self.compound_literals && object.contains_key("@direction") {
                Err(invalid("a compound literal needs triples of its own"))
            } else {
                Ok(())
            };
        }
        if let Some(items) = object.get("@list") {
            return if items.items().is_empty() {
                Ok(())
            } else {
                Err(invalid("a list needs triples of its own"))
            };
        }
        if object
            .keys()
            .all(|key| matches!(key.as_str(), "@id" | "@index"))
        {
            Ok(())
        } else {
            Err(invalid("the object has properties of its own"))
        }
    }
}

/// Refuse a term around `nested`, the checked node of another triple term,
/// when it nests deeper than the RDF model reads back.
fn check_depth(nested: &JsonValue) -> Expanded<()> {
    // `nested` is within this triple term, which is within a statement.
    let mut depth = NestingDepth::new(1);
    let mut node = Some(nested);
    while let Some(term) = node {
        depth = depth
            .descend()
            .map_err(|_| invalid(&format!("nested deeper than {MAX_TRIPLE_TERM_DEPTH}")))?;
        node = term
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| !key.starts_with('@'))
            .find_map(|(_, values)| values.items().first()?.as_object()?.get(TRIPLE));
    }
    Ok(())
}

fn invalid(detail: &str) -> Halt {
    Halt::code(Code::InvalidTripleTerm, detail)
}
