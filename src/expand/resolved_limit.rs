//! [`ResolvedLimit`] — how long an IRI may be that is longer than it is
//! written.

use iri_rfc3987::Iri;

use super::halt::{Expanded, Halt};
use super::iri::{has_scheme, resolve};
use crate::reader::ResourceLimit;

/// The most bytes of an IRI that a term, a prefix, `@vocab` or a base makes
/// longer than what the document has in that place.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ResolvedLimit(Option<usize>);

impl ResolvedLimit {
    pub(crate) const fn new(bytes: usize) -> Self {
        Self(Some(bytes))
    }

    /// `None` when there is no such limit.
    pub(crate) const fn bytes(self) -> Option<usize> {
        self.0
    }

    /// Fail for an IRI of `length` bytes that is written as `written` ones, if
    /// that makes it too long.
    #[inline]
    pub(crate) fn check(self, length: usize, written: usize) -> Expanded<()> {
        match self.0 {
            Some(limit) if length > limit && length > written => {
                Err(Halt::Limit(ResourceLimit::ResolvedIri { limit }))
            }
            _ => Ok(()),
        }
    }

    /// `reference` against `base`, as [`resolve`] has it.
    ///
    /// Nothing is resolved against a base that is itself longer than the limit:
    /// each reference would read all of it again, also one that leaves most of
    /// it out.
    pub(crate) fn resolve(self, reference: &str, base: Option<&Iri<String>>) -> Expanded<String> {
        if let (Some(limit), Some(base)) = (self.0, base)
            && base.as_str().len() > limit
            && !has_scheme(reference)
        {
            return Err(Halt::Limit(ResourceLimit::BaseIri { limit }));
        }
        let resolved = resolve(reference, base);
        self.check(resolved.len(), reference.len())?;
        Ok(resolved)
    }

    /// [`Self::resolve`], or `None` when the result is not absolute.
    pub(crate) fn resolve_absolute(
        self,
        reference: &str,
        base: Option<&Iri<String>>,
    ) -> Expanded<Option<Iri<String>>> {
        Ok(Iri::parse_owned(self.resolve(reference, base)?).ok())
    }
}
