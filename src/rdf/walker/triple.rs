//! Triple terms, which add no statements.

use super::RdfWalker;
use crate::expand::iri::TRIPLE;
use crate::json::JsonValue;
use crate::rdf::blank::BlankTableFull;
use crate::rdf::identities::Identities;
use crate::rdf::literal::Converted;
use crate::rdf::{Node, ObjectTerm, TripleTerm};

impl RdfWalker {
    /// The term of a `@triple` node. Expansion has checked that the node
    /// stands for one triple. `None` when a part of it is not well formed,
    /// such as a relative IRI: as elsewhere, its statement is then dropped.
    ///
    /// Recursion is bounded: expansion limits how deep triple terms nest.
    pub(super) fn triple_term(
        &mut self,
        node: JsonValue,
        ids: &mut Identities,
    ) -> Result<Option<ObjectTerm>, BlankTableFull> {
        let JsonValue::Object(node) = node else {
            return Ok(None);
        };
        let (mut id, mut edge) = (None, None);
        for (key, value) in node {
            match key.as_str() {
                "@id" => id = Some(value),
                "@type" => {
                    edge = Some((Some(self.policy.constants.vocabulary.kind.clone()), value))
                }
                keyword if keyword.starts_with('@') => {}
                _ => edge = Some((ids.predicate(&key)?, value)),
            }
        }
        let subject = Self::identify(id, ids)?;
        let Some((predicate, values)) = edge else {
            return Ok(None);
        };
        let object = match values.into_array().into_iter().next() {
            Some(value) => self.triple_object(value, ids)?,
            None => None,
        };
        let (Some(subject), Some(predicate), Some(object)) = (subject, predicate, object) else {
            return Ok(None);
        };
        Ok(Some(ObjectTerm::Triple(Box::new(TripleTerm {
            subject,
            predicate,
            object,
        }))))
    }

    fn triple_object(
        &mut self,
        value: JsonValue,
        ids: &mut Identities,
    ) -> Result<Option<ObjectTerm>, BlankTableFull> {
        let mut object = match value {
            JsonValue::Object(object) => object,
            // A type value: an IRI or blank node reference.
            JsonValue::String(text) => return Ok(ids.owned_node(text)?.map(ObjectTerm::Node)),
            _ => return Ok(None),
        };
        if let Some(node) = object.remove(TRIPLE) {
            return self.triple_term(node, ids);
        }
        if object.contains_key("@value") {
            return Ok(match self.policy.convert(object) {
                Converted::Literal(literal) => Some(ObjectTerm::Literal(literal)),
                // Expansion refuses a compound literal here.
                Converted::Compound { .. } => None,
                Converted::Lost(lost) => {
                    ids.lose(lost);
                    None
                }
            });
        }
        if object.contains_key("@list") {
            let nil: Node = self.policy.constants.vocabulary.nil.clone();
            return Ok(Some(ObjectTerm::Node(nil)));
        }
        Ok(Self::identify(object.remove("@id"), ids)?.map(ObjectTerm::Node))
    }
}
