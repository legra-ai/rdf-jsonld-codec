use iri_rfc3987::Iri;

use crate::jcs::JsonLiteralForm;
use crate::limits::ReadLimits;
use crate::writer::RdfDirection;

/// Whether incoming objects follow the streaming profile's ordering rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputForm {
    /// Accept general JSON-LD with local contexts in any permitted order.
    General,
    /// Require streaming document form to allow earlier emission.
    Streaming,
}

/// JSON-LD expansion processing mode, independent of the input form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessingMode {
    /// JSON-LD 1.0, with its keyword set and error semantics.
    JsonLd1_0,
    /// JSON-LD 1.1.
    JsonLd1_1,
}

/// The JSON-LD API `expandContext` option: an initial context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExpandContext {
    /// A remote context document, loaded through the reader's resolver.
    Iri(Iri<String>),
    /// A JSON text: a context, or a document whose `@context` is used.
    Json(String),
}

/// Caller-selected identity, interpretation, and resource policy for a document.
#[derive(Debug, Clone)]
pub struct ReadOptions {
    pub form: InputForm,
    /// Select the context and expansion rules for the document.
    pub processing_mode: ProcessingMode,
    /// Use a distinct scope for each independently sourced document.
    pub scope: Iri<String>,
    pub base: Option<Iri<String>>,
    /// Input bytes, including whitespace. At the cap the reader probes one byte
    /// to distinguish EOF from overflow.
    pub max_bytes: usize,
    /// Maximum number of emitted quads, including duplicates.
    pub max_quads: usize,
    /// Lexical form of RDF JSON literals. `Jcs` implements `useJCS`.
    pub json_literals: JsonLiteralForm,
    /// The `rdfDirection` option. `None` drops the base direction.
    pub rdf_direction: Option<RdfDirection>,
    /// The `expandContext` option.
    pub expand_context: Option<ExpandContext>,
    /// The `produceGeneralizedRdf` option: keep blank-node predicates.
    /// Read such statements with [`crate::JsonLdReader::next_generalized_quad`].
    pub produce_generalized_rdf: bool,
    /// Bounds on retained state.
    pub limits: ReadLimits,
}

impl ReadOptions {
    /// General-form JSON-LD 1.1 with no base, no output conversion options,
    /// default [`ReadLimits`] and no input or output count limits.
    #[must_use]
    pub fn new(scope: Iri<String>) -> Self {
        Self {
            form: InputForm::General,
            processing_mode: ProcessingMode::JsonLd1_1,
            scope,
            base: None,
            max_bytes: usize::MAX,
            max_quads: usize::MAX,
            json_literals: JsonLiteralForm::Engine,
            rdf_direction: None,
            expand_context: None,
            produce_generalized_rdf: false,
            limits: ReadLimits::default(),
        }
    }
}
