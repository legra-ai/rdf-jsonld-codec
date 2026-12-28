//! What a reader left out of the statements.

use tokio::io::AsyncRead;

use super::JsonLdReader;
use crate::loss::LostData;

impl<R: AsyncRead + Unpin, L> JsonLdReader<R, L> {
    /// The next part of the document that no statement will have, as
    /// [`crate::DataLoss::Allow`] leaves out, and
    /// [`crate::DataLoss::RefuseExcept`] of the kinds it allows. `None` when there is no other
    /// one so far.
    ///
    /// Ask after each statement, before using it, and also after the end of
    /// the document or an error: a loss waits before the first statement that
    /// it matters to is returned. At most 1,024 losses wait, and as many with
    /// [`crate::LossKind::InvalidBase`], which come first;
    /// [`Self::unreported_losses`] counts the others. The same loss in a
    /// context counts once, however often the context applies.
    ///
    /// **No loss here does not mean that nothing was lost.** Three kinds take
    /// extra work in every document, and are only found where they are
    /// refused: [`RepeatedMember`](crate::LossKind::RepeatedMember),
    /// [`RoundedInteger`](crate::LossKind::RoundedInteger) and
    /// [`EmptyGraph`](crate::LossKind::EmptyGraph).
    ///
    /// ```
    /// # async fn read() -> Result<(), Box<dyn std::error::Error>> {
    /// use iri_rfc3987::Iri;
    /// use rdf_jsonld_codec::{JsonLdReader, LossKind, ReadOptions};
    ///
    /// let document = br#"{"@context": {"@base": "http://example.org/a b/"},
    ///     "@id": "x", "http://example.org/p": "v"}"#;
    /// let options = ReadOptions::new(Iri::parse("urn:example:scope")?.to_owned());
    /// let mut reader = JsonLdReader::new(document.as_slice(), options)?;
    /// let mut invalid = None;
    /// while invalid.is_none() {
    ///     let quad = reader.next_quad().await?;
    ///     while let Some(lost) = reader.next_loss() {
    ///         if lost.kind() == LossKind::InvalidBase {
    ///             invalid = Some(lost);
    ///             break;
    ///         }
    ///     }
    ///     if quad.is_none() {
    ///         break;
    ///     }
    /// }
    /// // A program that wants an error for this kind alone stops here.
    /// assert_eq!(invalid.unwrap().text(), "http://example.org/a b/");
    /// # Ok(())
    /// # }
    /// # let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
    /// # runtime.block_on(read()).unwrap();
    /// ```
    pub fn next_loss(&mut self) -> Option<LostData> {
        self.identities.losses.take()
    }

    /// How many losses [`Self::next_loss`] will not give, because too many
    /// were waiting. It does not count the kinds that `next_loss` never
    /// gives.
    #[must_use]
    pub const fn unreported_losses(&self) -> u64 {
        self.identities.losses.omitted()
    }
}
