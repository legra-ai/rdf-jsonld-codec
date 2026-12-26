//! The properties of the nodes being walked.

use std::sync::Arc;

use crate::expand::iri::is_blank;
use crate::json::Key;
use crate::rdf::Node;
use crate::rdf::identities::Identities;

/// The property of values still to walk. Nodes that nest repeat it, so its text
/// is not copied for each.
pub(in crate::rdf) enum Predicate {
    Shared(Arc<Node>),
    /// The identifier of a blank node (generalized RDF only).
    Blank(Key),
    Type,
}

impl Predicate {
    pub(super) fn of(key: Key, ids: &mut Identities) -> Option<Self> {
        if is_blank(&key) {
            return Some(Self::Blank(key));
        }
        ids.predicate(&key).map(Self::Shared)
    }
}
