//! Triple terms, which add no statements.

use std::sync::Arc;

use super::RdfWalker;
use crate::expand::iri::{TRIPLE, is_blank};
use crate::json::JsonValue;
use crate::rdf::identities::Identities;
use crate::rdf::literal::{Converted, Word};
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
    ) -> Option<Box<TripleTerm>> {
        let JsonValue::Object(node) = node else {
            return None;
        };
        let (mut id, mut edge, mut is_type) = (None, None, false);
        for (key, value) in node {
            match key.as_str() {
                "@id" => id = Some(value),
                "@type" => {
                    is_type = true;
                    let kind = self.policy.constants.vocabulary.node(Word::Type);
                    edge = Some((Some(kind.clone()), value));
                }
                keyword if keyword.starts_with('@') => {}
                blank if is_blank(blank) => edge = Some((ids.node(blank), value)),
                _ => {
                    let predicate = ids.predicate(&key).map(Arc::unwrap_or_clone);
                    edge = Some((predicate, value));
                }
            }
        }
        let subject = Self::identify(id, ids);
        let (predicate, values) = edge?;
        let object = match values.into_array().into_iter().next() {
            Some(kind) if is_type => Self::type_node(kind, ids).map(ObjectTerm::Node),
            Some(value) => self.triple_object(value, ids),
            None => None,
        };
        let (Some(subject), Some(predicate), Some(object)) = (subject, predicate, object) else {
            return None;
        };
        Some(Box::new(TripleTerm {
            subject,
            predicate,
            object,
        }))
    }

    fn triple_object(&mut self, value: JsonValue, ids: &mut Identities) -> Option<ObjectTerm> {
        let mut object = match value {
            JsonValue::Object(object) => object,
            plain => {
                let literal = self.policy.convert_plain(plain, &mut ids.losses)?;
                let origin = literal.datatype_origin();
                return Some(ObjectTerm::Literal(self.policy.own(literal), origin));
            }
        };
        if let Some(node) = object.remove(TRIPLE) {
            return self.triple_term(node, ids).map(ObjectTerm::Triple);
        }
        if object.contains_key("@value") {
            return match self.policy.convert(object, &mut ids.losses) {
                Converted::Literal(literal) => {
                    let origin = literal.datatype_origin();
                    Some(ObjectTerm::Literal(self.policy.own(literal), origin))
                }
                // Expansion refuses a compound literal here.
                Converted::Compound { .. } => None,
                Converted::Lost(lost) => {
                    ids.losses.push(lost);
                    None
                }
            };
        }
        if object.contains_key("@list") {
            let nil: Node = self.policy.constants.vocabulary.node(Word::Nil).clone();
            return Some(ObjectTerm::Node(nil));
        }
        Self::identify(object.remove("@id"), ids).map(ObjectTerm::Node)
    }
}
