//! JSON-LD for a program that takes any ontology format.

use owl_structural_model::{
    DocumentBytes, DocumentSyntax, FormatError, FormatInput, LeftOut, PassedOver, TripleFormat,
    TripleReader,
};
use rdf_structural_model::{GraphName, Triple};
use tokio::io::{AsyncRead, BufReader};

use crate::{
    DataLoss, DecodeError, IntegerForm, JsonLdReader, JsonSyntaxError, LossKind, LossKinds,
    LostData, ReadOptions,
};

/// Reads the triples of JSON-LD documents, for a loader or a tool that takes
/// any [`TripleFormat`].
///
/// The triples are those of the default graph. [`PassedOver`] says how many
/// statements in named graphs there were, which values of the document no
/// statement has as they are written, and which members the context does not
/// map, with the line of the first one. It does not count named graphs without
/// statements.
///
/// JSON-LD processors round an integer that a double cannot hold, such as
/// 9007199254740993; this format keeps its digits.
///
/// A context from elsewhere is never fetched: a document that refers to one is
/// an error. A blank node is scoped to its document, and a relative IRI is
/// resolved against its location. The document has at most as many bytes as the
/// caller lets a codec hold ([`FormatInput::held_bytes`]); the other limits are
/// those of [`ReadLimits`](crate::ReadLimits).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JsonLdFormat;

/// The triples of the default graph of one JSON-LD document.
pub struct JsonLdTriples<R: AsyncRead + Unpin> {
    // Boxed, because its state is large.
    reader: Box<JsonLdReader<BufReader<R>>>,
    in_named_graphs: u64,
    losses: LeftOut,
    unmapped_members: LeftOut,
}

impl TripleFormat for JsonLdFormat {
    type Triples<S>
        = JsonLdTriples<S::Reader>
    where
        S: DocumentBytes + 'static;

    fn reads(&self, syntax: DocumentSyntax) -> bool {
        syntax == DocumentSyntax::JsonLd
    }

    async fn triples<S: DocumentBytes + 'static>(
        &self,
        input: &mut FormatInput<'_, S>,
    ) -> Result<Self::Triples<S>, FormatError> {
        let iri = input.location().iri().clone();
        let options = ReadOptions {
            base: Some(iri.clone()),
            max_bytes: input.held_bytes().get(),
            integers: IntegerForm::Digits,
            // Nothing is refused, but the reader then keeps the places of the
            // members, which it does not with `Allow`.
            data_loss: DataLoss::RefuseExcept(LossKinds::from(LossKind::ALL)),
            ..ReadOptions::new(iri)
        };
        let bytes = BufReader::new(input.read().await?);
        let reader = JsonLdReader::new(bytes, options).map_err(DecodeError::into_format_error)?;
        Ok(JsonLdTriples {
            reader: Box::new(reader),
            in_named_graphs: 0,
            losses: LeftOut::NONE,
            unmapped_members: LeftOut::NONE,
        })
    }
}

impl<R: AsyncRead + Send + Unpin> TripleReader for JsonLdTriples<R> {
    async fn next_triple(&mut self) -> Result<Option<Triple>, FormatError> {
        loop {
            let quad = self.reader.next_quad().await;
            while let Some(lost) = self.reader.next_loss() {
                self.count(&lost);
            }
            match quad {
                Ok(Some(quad)) => match quad.into_parts() {
                    (triple, GraphName::Default) => return Ok(Some(triple)),
                    _ => self.in_named_graphs += 1,
                },
                Ok(None) => return Ok(None),
                Err(error) => {
                    return Err(error.into_format_error().at(self.reader.error_position()));
                }
            }
        }
    }

    fn passed_over(&self) -> PassedOver {
        let (mut losses, mut unmapped_members) = (self.losses, self.unmapped_members);
        let more_members = self.reader.unreported_unmapped_members();
        losses.add_unknown(self.reader.unreported_losses() - more_members);
        unmapped_members.add_unknown(more_members);
        PassedOver::NOTHING
            .with_named_graph_statements(self.in_named_graphs)
            .with_json_ld_losses(losses)
            .with_json_ld_unmapped_members(unmapped_members)
    }
}

impl<R: AsyncRead + Unpin> JsonLdTriples<R> {
    #[cold]
    fn count(&mut self, lost: &LostData) {
        let sort = match lost.kind() {
            LossKind::UnmappedMember => &mut self.unmapped_members,
            _ => &mut self.losses,
        };
        sort.add(lost.kind().noun(), lost.position());
    }
}

impl LossKind {
    /// What was lost, for a message that has no room for its text.
    const fn noun(self) -> &'static str {
        match self {
            Self::Keyword => "a keyword that JSON-LD 1.1 does not support here",
            Self::RelativeIri => "a relative IRI without a base IRI",
            Self::InvalidIri => "an invalid IRI",
            Self::InvalidBase => "an invalid base IRI",
            Self::InvalidTerm => "a term without a valid IRI",
            Self::InvalidLanguage => "an invalid language tag",
            Self::MissingLanguage => "a language-tagged string without a language",
            Self::Direction => "a base direction",
            Self::BlankPredicate => "a statement with a blank node as its predicate",
            Self::FreeFloating => "a value that belongs to no property",
            Self::RoundedInteger => "an integer that was rounded",
            Self::RepeatedMember => "a value that a later member with the same name replaces",
            Self::UnmappedMember => "a member that the context does not map",
            Self::EmptyGraph => "a named graph without statements",
        }
    }
}

impl DecodeError {
    fn into_format_error(self) -> FormatError {
        match self {
            Self::Io(error) => FormatError::read_failed(error),
            Self::InputLimit { .. }
            | Self::QuadLimit { .. }
            | Self::ResourceLimit(_)
            | Self::Json(JsonSyntaxError::ValueLimit { .. } | JsonSyntaxError::DepthLimit { .. }) => {
                FormatError::limit(self)
            }
            Self::Json(JsonSyntaxError::Invalid { .. } | JsonSyntaxError::UnexpectedEof)
            | Self::Syntax(_)
            | Self::DataLoss(_)
            | Self::StreamingOrder { .. }
            | Self::RemoteContext(_)
            | Self::ContextLoad { .. }
            | Self::UnsupportedTerm
            | Self::Interrupted
            | Self::Stopped => FormatError::decode(self),
        }
    }
}

impl<R: AsyncRead + Unpin> std::fmt::Debug for JsonLdTriples<R> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JsonLdTriples")
            .finish_non_exhaustive()
    }
}
