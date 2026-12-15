use std::io;

use iri_rfc3987::Iri;
use oxjsonld::{
    JsonLdErrorCode, JsonLdParseError, JsonLdParser, JsonLdProcessingMode, JsonLdProfile,
    JsonLdSyntaxError, TokioAsyncReaderJsonLdParser,
};
use rdf_structural_model::{
    BlankNodeId, GraphName, LanguageTag, Literal, Quad, Subject, Term, Triple,
};
use tokio::io::AsyncRead;

use crate::limit::{LimitReached, LimitedInput};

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
    JsonLd1_0,
    JsonLd1_1,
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
}

/// Failure to produce the next complete RDF quad.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("JSON-LD input exceeds {limit} bytes")]
    InputLimit { limit: usize },
    #[error("JSON-LD output exceeds {limit} quads")]
    QuadLimit { limit: usize },
    #[error("JSON-LD input I/O failed: {0}")]
    Io(#[source] io::Error),
    #[error("JSON-LD syntax or expansion failed: {0}")]
    Syntax(#[source] JsonLdSyntaxError),
    #[error("remote context loading is disabled: {0}")]
    RemoteContext(#[source] JsonLdSyntaxError),
    #[error("invalid JSON-LD base IRI: {0}")]
    InvalidBase(String),
    #[error("the expanded value is incompatible with the shared RDF model")]
    Model,
    #[error("RDF 1.2 terms are outside this reader's RDF 1.1 conversion mode")]
    UnsupportedTerm,
    #[error("the previous read was cancelled before reaching a record boundary")]
    Interrupted,
    #[error("the reader stopped after an earlier failure")]
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    Reading,
    Done,
    Failed,
}

/// Read JSON-LD over Tokio and expose RDF 1.1 quads on demand.
///
/// Remote context loading is disabled. The input byte cap limits the bytes
/// available to the expansion engine. It does not bound expanded state in
/// bytes. General form may buffer object data to handle later members.
pub struct JsonLdReader<R: AsyncRead + Unpin> {
    parser: TokioAsyncReaderJsonLdParser<LimitedInput<R>>,
    options: ReadOptions,
    emitted: usize,
    state: State,
}

impl<R: AsyncRead + Unpin> JsonLdReader<R> {
    pub fn new(input: R, options: ReadOptions) -> Result<Self, DecodeError> {
        let mode = match options.processing_mode {
            ProcessingMode::JsonLd1_0 => JsonLdProcessingMode::JsonLd1_0,
            ProcessingMode::JsonLd1_1 => JsonLdProcessingMode::JsonLd1_1,
        };
        let mut parser = JsonLdParser::new().with_processing_mode(mode);
        if let Some(base) = &options.base {
            parser = parser
                .with_base_iri(base.as_str())
                .map_err(|error| DecodeError::InvalidBase(error.to_string()))?;
        }
        if options.form == InputForm::Streaming {
            parser = parser.with_profile(JsonLdProfile::Streaming);
        }
        let input = LimitedInput::new(input, options.max_bytes);
        Ok(Self {
            parser: parser.for_tokio_async_reader(input),
            options,
            emitted: 0,
            state: State::Ready,
        })
    }

    /// Return a quad or end of input. A late failure can follow earlier
    /// successful emissions. Commit an atomic import only after successful EOF.
    ///
    /// Cancelling an in-progress call invalidates the reader. No source reads
    /// are scheduled without a pending call.
    pub async fn next_quad(&mut self) -> Result<Option<Quad>, DecodeError> {
        match self.state {
            State::Ready => {}
            State::Done => return Ok(None),
            State::Failed => return Err(DecodeError::Stopped),
            State::Reading => {
                self.state = State::Failed;
                return Err(DecodeError::Interrupted);
            }
        }
        self.state = State::Reading;
        let Some(result) = self.parser.next().await else {
            self.state = State::Done;
            return Ok(None);
        };
        self.state = State::Failed;
        let quad = result.map_err(map_parse_error)?;
        if self.emitted == self.options.max_quads {
            return Err(DecodeError::QuadLimit {
                limit: self.options.max_quads,
            });
        }
        let quad = convert_quad(quad, &self.options.scope)?;
        self.emitted += 1;
        self.state = State::Ready;
        Ok(Some(quad))
    }
}

fn map_parse_error(error: JsonLdParseError) -> DecodeError {
    match error {
        JsonLdParseError::Io(error) => {
            if let Some(limit) = error
                .get_ref()
                .and_then(|cause| cause.downcast_ref::<LimitReached>())
            {
                DecodeError::InputLimit { limit: limit.0 }
            } else {
                DecodeError::Io(error)
            }
        }
        JsonLdParseError::Syntax(error) => {
            if matches!(
                error.code(),
                Some(
                    JsonLdErrorCode::LoadingDocumentFailed
                        | JsonLdErrorCode::LoadingRemoteContextFailed
                )
            ) {
                DecodeError::RemoteContext(error)
            } else {
                DecodeError::Syntax(error)
            }
        }
    }
}

fn convert_quad(quad: oxrdf::Quad, scope: &Iri<String>) -> Result<Quad, DecodeError> {
    let graph = match quad.graph_name {
        oxrdf::GraphName::DefaultGraph => GraphName::Default,
        oxrdf::GraphName::NamedNode(node) => GraphName::Iri(iri(node)?),
        oxrdf::GraphName::BlankNode(node) => GraphName::BlankNode(blank(node, scope)?),
    };
    let subject = match quad.subject {
        oxrdf::NamedOrBlankNode::NamedNode(node) => Subject::Iri(iri(node)?),
        oxrdf::NamedOrBlankNode::BlankNode(node) => Subject::BlankNode(blank(node, scope)?),
    };
    let object = match quad.object {
        oxrdf::Term::NamedNode(node) => Term::Iri(iri(node)?),
        oxrdf::Term::BlankNode(node) => Term::BlankNode(blank(node, scope)?),
        oxrdf::Term::Literal(value) => {
            if value.direction().is_some() {
                return Err(DecodeError::UnsupportedTerm);
            }
            let literal = if let Some(tag) = value.language() {
                let tag = LanguageTag::try_new(tag.to_owned()).map_err(|_| DecodeError::Model)?;
                Literal::language_tagged(value.value(), tag)
            } else {
                Literal::typed(value.value(), iri(value.datatype().into_owned())?)
                    .map_err(|_| DecodeError::Model)?
            };
            Term::Literal(literal)
        }
        oxrdf::Term::Triple(_) => return Err(DecodeError::UnsupportedTerm),
    };
    Ok(Quad::new(
        Triple::new(subject, iri(quad.predicate)?, object),
        graph,
    ))
}

fn iri(node: oxrdf::NamedNode) -> Result<Iri<String>, DecodeError> {
    Iri::parse_owned(node.into_string()).map_err(|_| DecodeError::Model)
}

fn blank(node: oxrdf::BlankNode, scope: &Iri<String>) -> Result<BlankNodeId, DecodeError> {
    BlankNodeId::try_new(scope.clone(), node.as_str().to_owned()).map_err(|_| DecodeError::Model)
}
