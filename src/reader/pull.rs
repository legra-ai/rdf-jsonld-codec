//! The public Tokio pull reader.

#[cfg(test)]
mod counting;
#[cfg(test)]
mod memory_tests;

use std::borrow::Cow;
use std::sync::Arc;

use borrow_or_share::Bos;
use rdf_structural_model::{
    BlankNodeId, BlankNodeLabel, BlankNodeOrigin, DatatypeOrigin, DocumentPosition,
    GeneralizedQuad, Quad,
};
use tokio::io::AsyncRead;

use super::document::{Document, Next};
use super::input::EventSource;
use super::lent::LentQuad;
use super::unit::{Outcome, Unit};
use super::{DecodeError, ExpandContext, ReadOptions, ReaderBuffers};
use crate::context::{
    ContextResolver, DocumentLoader, DocumentRequest, NoDocumentLoader, RequestProfile,
};
use crate::error::{JsonLdError, JsonLdErrorCode};
use crate::expand::Halt;
use crate::expand::context::{ActiveContext, RemoteDocumentBody};
use crate::expand::iri::KeywordSet;
use crate::indexes::IgnoredIndexes;
use crate::json::{JsonValue, LexerLimits};
use crate::limit::LimitedInput;
use crate::loss::{LossKind, LostData};
use crate::losses::LossTally;
use crate::rdf::{Identities, NodeOrdinal, RdfWalker};
use crate::writer::RdfDirection;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ready,
    Reading,
    Done,
    Failed,
}

/// Read JSON-LD over Tokio and expose RDF quads on demand.
///
/// Each call pulls only the input needed for the next statement. Top-level
/// array elements and members of a top-level `@graph` in streaming form are
/// expanded one at a time; a top-level object that is itself a node is
/// retained whole within [`crate::ReadLimits::max_item_bytes`]. Statements
/// of an expanded item are produced one per call, not collected.
///
/// One byte order mark at the very start of the source, or of a context
/// document, is skipped. It counts in positions, which are those in the
/// source.
pub struct JsonLdReader<R: AsyncRead + Unpin, L = NoDocumentLoader> {
    source: EventSource<R>,
    document: Document,
    resolver: Option<ContextResolver<L>>,
    pub(super) identities: Identities,
    walker: RdfWalker,
    walking: bool,
    pending: Option<Unit>,
    options: ReadOptions,
    loads: usize,
    emitted: usize,
    state: State,
    /// Where reading failed on the document itself.
    failed_at: Option<DocumentPosition>,
}

impl<R: AsyncRead + Unpin> JsonLdReader<R> {
    /// A reader that refuses every remote context.
    pub fn new(input: R, options: ReadOptions) -> Result<Self, DecodeError> {
        Self::build(input, options, None, ReaderBuffers::new())
    }

    /// As [`JsonLdReader::new`], in the buffers of an earlier reader.
    pub fn with_buffers(
        input: R,
        options: ReadOptions,
        buffers: ReaderBuffers,
    ) -> Result<Self, DecodeError> {
        Self::build(input, options, None, buffers)
    }
}

impl<R: AsyncRead + Unpin, L> JsonLdReader<R, L> {
    /// The prefixes in force at the top level of the document, in label
    /// order: each term of its context that may begin a compact IRI, with the
    /// IRI it stands for.
    ///
    /// After the last quad these are the prefixes the document declares. A
    /// reader stopped by an error reports those processed before it. Contexts
    /// of embedded nodes, and of the elements of a top-level array, are not
    /// included.
    pub fn prefixes(&self) -> impl Iterator<Item = (&str, &str)> {
        self.document.context().prefixes()
    }

    /// Whether the document labelled `blank`, a node that this reader
    /// returned, or its syntax implied it.
    ///
    /// `"@id": "_:x"` and every other use of a `_:x` identifier is
    /// [`BlankNodeOrigin::Labelled`]. A node object without `@id`, a cell of
    /// a `@list`, a graph object without `@id` and the node of a compound
    /// literal give [`BlankNodeOrigin::Anonymous`]. The answer has no
    /// meaning for a node of another reader or one that was relabelled.
    pub fn blank_node_origin<T>(&self, blank: &BlankNodeId<T>) -> BlankNodeOrigin
    where
        T: Bos<str> + AsRef<str>,
    {
        BlankNodeLabel::origin(blank.label())
    }

    /// The label `x` that the document gave `blank`, a node that this reader
    /// returned, as `_:x`. `None` if the syntax implied the node.
    ///
    /// The label of the node itself is the same if Turtle, TriG, N-Triples and
    /// N-Quads can write it. RDF/XML can write it too, unless it starts with a
    /// digit, such as `0`. The reader changes only a label that those syntaxes
    /// can't write, and one that starts with `_-`, as the labels of implied
    /// nodes do (see [`BlankNodeLabel`]). Two nodes of a document never share
    /// this label either, but a consumer that uses it has to keep it apart
    /// from the labels it gives to other nodes.
    ///
    /// The answer follows from the node alone, so it is there for every
    /// occurrence and nothing is kept for it. Most labels are borrowed; one
    /// that Turtle can't write is decoded. It has no meaning for a node of
    /// another reader or one that was relabelled.
    pub fn document_label<'b, T>(&self, blank: &'b BlankNodeId<T>) -> Option<Cow<'b, str>>
    where
        T: Bos<str> + AsRef<str>,
    {
        BlankNodeLabel::document_label(blank.label())
    }

    /// Whether the document gave the datatype of the literal in the quad
    /// returned last, or its syntax implied it. `None` without a literal.
    ///
    /// A `@type` is [`DatatypeOrigin::Written`], also `@json`, also with a
    /// native number or Boolean, and no matter whether it stands in the value
    /// object or in the context, as the type of the term. Everything else is
    /// [`DatatypeOrigin::Implied`]: a string, number or Boolean without
    /// `@type`, a language, a base direction in any form, and the parts of a
    /// compound literal. RDF counts a plain string and one of type
    /// `xsd:string` as one term, so the quad itself cannot tell.
    ///
    /// The literal is the object, or the object of the innermost triple term.
    /// A quad has no other: also in generalized RDF, where JSON-LD adds only
    /// predicates that are blank nodes.
    #[must_use]
    pub fn datatype_origin(&self) -> Option<DatatypeOrigin> {
        self.walker.datatype_origin()
    }

    /// The indexes that were left out so far; all of them once the reader has
    /// returned `None`. `None` unless [`ReadOptions::ignored_indexes`] asked
    /// for it.
    #[must_use]
    pub const fn ignored_indexes(&self) -> Option<IgnoredIndexes> {
        self.document.indexes()
    }

    /// Which node object of the document the last statement came from.
    ///
    /// A blank node without a label is mentioned only in statements of one
    /// ordinal, so once the ordinal changes, everything about the unlabelled
    /// nodes before it has been read.
    pub const fn node_ordinal(&self) -> NodeOrdinal {
        self.walker.ordinal()
    }

    /// Where the document could not be read further, as a byte offset and a
    /// line.
    ///
    /// For text that is not JSON this is the offending byte or token. A
    /// JSON-LD error is found once a whole item is read, so for that it is
    /// where reading had got to: the end of the item, which is a top-level
    /// object, a member of a top-level array or, in streaming form, of a
    /// top-level `@graph`. An error or a loss of data that knows its place
    /// gives that: [`JsonLdError::position`] and [`LostData::position`].
    ///
    /// `None` until reading fails, and also when that says nothing about the
    /// document: the source failed or a read was cancelled.
    pub const fn error_position(&self) -> Option<DocumentPosition> {
        self.failed_at
    }

    /// Up to where the document has been read: the end of the item that the
    /// last statement came from. For a consumer that refuses a statement and
    /// has to say where it is.
    #[must_use]
    pub fn position(&self) -> DocumentPosition {
        self.source.position()
    }

    /// The reader's buffers, for reading another document. The reader may
    /// have finished, failed, or stopped anywhere; its source is dropped.
    pub fn into_buffers(self) -> ReaderBuffers {
        let (contexts, names, tree) = self.document.into_parts();
        ReaderBuffers {
            lexer: self.source.into_buffers(),
            tree,
            contexts,
            names,
            identities: self.identities.into_tables(),
            walker: self.walker.into_buffers(),
        }
    }
}

impl<R: AsyncRead + Unpin, L: DocumentLoader> JsonLdReader<R, L> {
    /// Resolve remote contexts through `resolver`. Its per-document load
    /// budget applies to this reader; its cache is shared with its clones.
    pub fn with_resolver(
        input: R,
        options: ReadOptions,
        resolver: ContextResolver<L>,
    ) -> Result<Self, DecodeError> {
        Self::build(input, options, Some(resolver), ReaderBuffers::new())
    }

    /// As [`JsonLdReader::with_resolver`], in the buffers of an earlier
    /// reader. Contexts loaded for that reader's document are loaded again,
    /// through `resolver` and its cache.
    pub fn with_resolver_and_buffers(
        input: R,
        options: ReadOptions,
        resolver: ContextResolver<L>,
        buffers: ReaderBuffers,
    ) -> Result<Self, DecodeError> {
        Self::build(input, options, Some(resolver), buffers)
    }

    fn build(
        input: R,
        options: ReadOptions,
        resolver: Option<ContextResolver<L>>,
        buffers: ReaderBuffers,
    ) -> Result<Self, DecodeError> {
        let lexer = LexerLimits {
            max_value_bytes: options.limits.max_value_bytes,
            max_depth: options.limits.max_depth,
        };
        let active = ActiveContext::new(
            options.base.clone().map(Arc::new),
            options.processing_mode,
            if options.triple_terms {
                KeywordSet::WithTriple
            } else {
                KeywordSet::JsonLd1_1
            },
            options.data_loss,
            options.expanded_term_prefixes,
        )
        .within(options.limits.max_resolved_iri_bytes);
        let pending = match &options.expand_context {
            None => None,
            Some(ExpandContext::Iri(iri)) => Some(Unit::CallerContext(JsonValue::String(
                iri.as_str().to_owned(),
            ))),
            Some(ExpandContext::Json(text)) => {
                let value =
                    JsonValue::parse_document(text.as_bytes(), lexer).map_err(DecodeError::Json)?;
                let context = match value {
                    JsonValue::Object(mut object) if object.contains_key("@context") => {
                        object.remove("@context").unwrap_or(JsonValue::Null)
                    }
                    other => other,
                };
                Some(Unit::CallerContext(context.into_shared_context()))
            }
        };
        let mut document = Document::new(
            options.form,
            options.limits,
            options.rdf_direction == Some(RdfDirection::CompoundLiteral),
            active,
            buffers.contexts,
            buffers.names,
            buffers.tree,
        );
        document.rdflib_scoped_contexts = options.rdflib_scoped_contexts;
        document.ignore_null_datatypes = options.ignore_null_datatypes;
        document.json_literals = options.json_literals;
        if let Some(ExpandContext::Json(text)) = &options.expand_context {
            document.count_loaded(text.len());
        }
        if options.ignored_indexes {
            document = document.counting_indexes();
        }
        Ok(Self {
            source: EventSource::new(
                LimitedInput::new(input, options.max_bytes),
                lexer,
                options.limits.memory,
                options.data_loss,
                options.integers,
                options.data_loss.may_refuse()
                    || options.ignored_indexes
                    || options.ignore_invalid_terms,
                buffers.lexer,
            ),
            document,
            resolver,
            identities: Identities::new(
                options.scope.clone(),
                options.data_loss,
                buffers.identities,
            ),
            walker: RdfWalker::new(
                options.rdf_direction,
                options.json_literals,
                options.triple_terms,
                options.data_loss,
                buffers.walker,
            ),
            walking: false,
            pending,
            options,
            loads: 0,
            emitted: 0,
            state: State::Ready,
            failed_at: None,
        })
    }

    /// Return a standard RDF quad or end of input. A statement with a
    /// blank-node predicate, possible only with `produce_generalized_rdf`,
    /// fails with [`DecodeError::UnsupportedTerm`].
    ///
    /// A late failure can follow earlier successful emissions. Commit an
    /// atomic import only after successful EOF. Cancelling an in-progress
    /// call invalidates the reader.
    pub async fn next_quad(&mut self) -> Result<Option<Quad>, DecodeError> {
        self.pull(|walker| {
            let quad = walker.take().into_quad();
            quad.ok_or(DecodeError::UnsupportedTerm)
        })
        .await
    }

    /// Lend the next quad, borrowed from the reader until the next pull, or
    /// `None` at the end of input.
    ///
    /// The terms stay where the reader has them, so a quad costs fewer
    /// allocations than with [`Self::next_quad`]. Both give the same quads
    /// and errors, can be mixed, and treat a cancelled call the same.
    pub async fn lend_quad(&mut self) -> Result<Option<LentQuad<'_>>, DecodeError> {
        let held = self
            .pull(|walker| {
                if walker.is_generalized() {
                    return Err(DecodeError::UnsupportedTerm);
                }
                walker.hold();
                Ok(())
            })
            .await?;
        Ok(held.map(|()| LentQuad::new(&self.walker)))
    }

    /// Return the next statement in the generalized model, including
    /// blank-node predicates when `produce_generalized_rdf` is set.
    pub async fn next_generalized_quad(&mut self) -> Result<Option<GeneralizedQuad>, DecodeError> {
        self.pull(|walker| Ok(walker.take().into_generalized()))
            .await
    }

    /// What `take` makes of the next statement, which waits in the walker.
    /// Statements are taken without awaiting; only refilling the walker
    /// awaits, so a statement is moved once, from the walker into the result.
    async fn pull<T>(
        &mut self,
        take: impl Fn(&mut RdfWalker) -> Result<T, DecodeError>,
    ) -> Result<Option<T>, DecodeError> {
        self.walker.release();
        match self.state {
            State::Ready => {}
            State::Done => return Ok(None),
            State::Failed => return Err(DecodeError::Stopped),
            State::Reading => return Err(self.fail(DecodeError::Interrupted)),
        }
        self.state = State::Reading;
        loop {
            let taken = match self.ready() {
                Ok(true) => take(&mut self.walker).map(Some),
                Ok(false) => Ok(None),
                Err(error) => Err(error),
            };
            match taken {
                Ok(Some(item)) => {
                    self.state = State::Ready;
                    return Ok(Some(item));
                }
                Ok(None) => {}
                Err(error) => return Err(self.fail(error)),
            }
            match self.refill().await {
                Ok(true) => {}
                Ok(false) => {
                    self.state = State::Done;
                    return Ok(None);
                }
                Err(error) => return Err(self.fail(error)),
            }
        }
    }

    fn fail(&mut self, error: DecodeError) -> DecodeError {
        self.failed_at = self.source.position_of(&error);
        self.state = State::Failed;
        error
    }

    /// Whether a statement of the walked item waits in the walker. It has
    /// been counted against the quad limit. `false` when the walker needs
    /// another item.
    fn ready(&mut self) -> Result<bool, DecodeError> {
        while self.walking {
            let waits = self
                .walker
                .advance(&mut self.identities)
                .map_err(DecodeError::DataLoss)?;
            if !waits {
                self.walking = false;
            } else if !self.options.produce_generalized_rdf && self.walker.is_generalized() {
                if self.options.data_loss.refuses(LossKind::BlankPredicate) {
                    return Err(DecodeError::DataLoss(LostData::new(
                        LossKind::BlankPredicate,
                        "_:",
                    )));
                }
                self.identities.losses.note(LossKind::BlankPredicate, "_:");
                self.walker.skip();
            } else if self.emitted == self.options.max_quads {
                return Err(DecodeError::QuadLimit {
                    limit: self.options.max_quads,
                });
            } else {
                self.emitted += 1;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Expand the next unit; `false` at the end of the document.
    async fn refill(&mut self) -> Result<bool, DecodeError> {
        let unit = match self.pending.take() {
            Some(unit) => unit,
            None => match self.next_unit().await? {
                Next::Unit(unit) => unit,
                Next::End => {
                    return match self.identities.graphs.take_first_empty() {
                        Some(lost) => Err(DecodeError::DataLoss(lost)),
                        None => Ok(false),
                    };
                }
            },
        };
        let result = self.run(&unit);
        match result {
            Ok(Outcome::Context(active)) => self.document.active = active,
            Ok(Outcome::Expanded(expanded)) => {
                self.walker.walk(expanded);
                self.walking = true;
            }
            Err(Halt::Error(error) | Halt::Term(error)) => return Err(DecodeError::Syntax(error)),
            Err(Halt::Lost(lost)) => return Err(DecodeError::DataLoss(lost)),
            Err(Halt::Limit(limit)) => return Err(DecodeError::ResourceLimit(limit)),
            Err(Halt::Load(url)) => {
                self.load(url).await?;
                self.pending = Some(unit);
            }
        }
        Ok(true)
    }

    /// Pull the next unit, and keep what was lost when its JSON was read.
    async fn next_unit(&mut self) -> Result<Next, DecodeError> {
        let next = self.document.next_unit(&mut self.source).await;
        let losses = &mut self.identities.losses;
        losses.absorb(self.document.take_losses());
        losses.absorb(self.source.take_losses());
        next
    }

    /// Run `unit`, and keep what it lost unless it has to run again. Apart from
    /// [`Self::refill`], whose state would grow with it.
    #[inline(never)]
    fn run(&mut self, unit: &Unit) -> Result<Outcome, Halt> {
        let known = &self.identities.losses;
        let losses = LossTally::new(self.options.data_loss, unit.is_callers(), known)
            .ignoring_terms(self.options.ignore_invalid_terms);
        self.source.count();
        let result = self.document.run(unit, self.source.bytes_read(), &losses);
        if !matches!(result, Err(Halt::Load(_))) {
            let noted = losses.finish();
            self.identities.losses.absorb(noted);
        }
        result
    }

    async fn load(&mut self, url: iri_rfc3987::Iri<String>) -> Result<(), DecodeError> {
        let Some(resolver) = &self.resolver else {
            return Err(DecodeError::RemoteContext(JsonLdError::new(
                JsonLdErrorCode::LoadingRemoteContextFailed,
                url.as_str(),
            )));
        };
        let limit = resolver.limits().max_loads_per_document().get();
        let failure = |source| DecodeError::ContextLoad {
            url: url.as_str().to_owned(),
            source,
        };
        if self.loads == limit {
            return Err(failure(crate::context::ContextLoadError::LoadLimit {
                limit,
            }));
        }
        self.loads += 1;
        let request = DocumentRequest::new(url.clone(), RequestProfile::Context);
        let resolved = resolver.resolve(&request).await.map_err(failure)?;
        let lexer = LexerLimits {
            max_value_bytes: self.options.limits.max_value_bytes,
            max_depth: self.options.limits.max_depth,
        };
        let body = JsonValue::parse_document(resolved.body(), lexer).ok();
        self.document.load(
            &url,
            resolved.body().len(),
            RemoteDocumentBody {
                document_url: Arc::new(resolved.document_url().clone()),
                body,
            },
        );
        Ok(())
    }
}
