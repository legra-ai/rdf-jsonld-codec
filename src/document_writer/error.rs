//! What the document writer cannot say.

/// The graph says something that the document has no way to say.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DocumentError {
    /// JSON-LD 1.1 has no triple terms.
    #[error("JSON-LD 1.1 cannot write a triple term, here as a value of <{predicate}>")]
    TripleTerm {
        /// The property that has it.
        predicate: String,
    },
    /// A named graph without statements, which JSON-LD does not have.
    #[error("JSON-LD cannot say that the graph {graph} has no statements")]
    EmptyGraph {
        /// Its name: an IRI in `<` and `>`, or a label such as `_:b1`.
        graph: String,
    },
    /// An IRI whose scheme is the label of a prefix would be read as a name
    /// with that prefix. [`DocumentPrefixes::observe`] prevents it for almost
    /// every document: it gives such a prefix another label.
    ///
    /// It keeps at most 4096 schemes, of at most 256 bytes each. So this error
    /// can still occur in a document with more schemes, or with a longer one.
    ///
    /// [`DocumentPrefixes::observe`]: crate::DocumentPrefixes::observe
    #[error("<{iri}> would be read as a name with the prefix {prefix:?}")]
    SchemeIsPrefix {
        /// The IRI.
        iri: String,
        /// The label of the prefix.
        prefix: String,
    },
    /// Blank nodes or lists nest deeper than a reader can be told to accept.
    #[error("the JSON nests deeper than {limit} levels")]
    Nesting {
        /// [`ReadLimits::MAX_DEPTH`](crate::ReadLimits::MAX_DEPTH).
        limit: usize,
    },
}
