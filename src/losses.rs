//! [`LossLog`] — what a reader left out and has not told yet.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::RandomState;
use std::collections::{HashSet, VecDeque};
use std::hash::BuildHasher;

use crate::error::JsonLdErrorCode as Code;
use crate::expand::{Expanded, Halt};
use crate::json::Key;
use crate::loss::{DataLoss, LossKind, LostData};

/// The losses that wait for the caller to ask. One that never asks pays for
/// a bounded number of them, and a document without losses for none.
#[derive(Debug, Default)]
pub(crate) struct LossLog {
    data_loss: DataLoss,
    waiting: Option<Box<Waiting>>,
}

#[derive(Debug, Default)]
struct Waiting {
    /// The first loss that stops the reader. It is apart from the others, so
    /// that it is found at once and always has room.
    refused: Option<LostData>,
    // bounded: by `LossLog::MOST`.
    bases: VecDeque<LostData>,
    /// All kinds but [`LossKind::InvalidBase`].
    // bounded: by `LossLog::MOST`.
    others: VecDeque<LostData>,
    omitted: Omitted,
    /// Losses of contexts, which are processed more than once.
    seen: Option<Seen>,
}

/// How many losses there was no room for.
#[derive(Debug, Clone, Copy, Default)]
struct Omitted {
    /// Of the kind [`LossKind::UnmappedMember`].
    unmapped_members: u64,
    others: u64,
}

impl LossLog {
    /// How many losses of each sort may wait.
    const MOST: usize = 1024;

    /// A log that keeps apart what `data_loss` refuses.
    pub(crate) fn new(data_loss: DataLoss) -> Self {
        Self {
            data_loss,
            waiting: None,
        }
    }

    /// Note that `text` is left out. Without room it is only counted.
    pub(crate) fn note(&mut self, kind: LossKind, text: impl AsRef<str>) {
        self.note_with(kind, || LostData::new(kind, text));
    }

    /// Note the loss of a reference that is not an absolute IRI.
    pub(crate) fn note_reference(&mut self, text: &str) {
        self.push(LostData::reference(text));
    }

    pub(crate) fn push(&mut self, lost: LostData) {
        self.note_with(lost.kind(), || lost);
    }

    fn note_with(&mut self, kind: LossKind, lost: impl FnOnce() -> LostData) {
        let refuses = self.data_loss.refuses(kind);
        let waiting = self.waiting.get_or_insert_default();
        if refuses && waiting.refused.is_none() {
            waiting.refused = Some(lost());
            return;
        }
        let list = match kind {
            LossKind::InvalidBase => &mut waiting.bases,
            _ => &mut waiting.others,
        };
        if list.len() < Self::MOST {
            list.push_back(lost());
        } else {
            match kind {
                LossKind::UnmappedMember => waiting.omitted.unmapped_members += 1,
                _ => waiting.omitted.others += 1,
            }
        }
    }

    /// The loss that stops the reader, if there is one.
    pub(crate) fn take_refused(&mut self) -> Option<LostData> {
        self.waiting.as_mut()?.refused.take()
    }

    /// The next loss to tell: an invalid base IRI first, as it can be the
    /// cause of others.
    pub(crate) fn take(&mut self) -> Option<LostData> {
        let waiting = self.waiting.as_mut()?;
        let base = waiting.bases.pop_front();
        base.or_else(|| waiting.others.pop_front())
    }

    /// How many losses there was no room for.
    pub(crate) const fn omitted(&self) -> u64 {
        match &self.waiting {
            Some(waiting) => waiting.omitted.unmapped_members + waiting.omitted.others,
            None => 0,
        }
    }

    /// Of those, how many are members that the context does not map.
    #[cfg(feature = "format")]
    pub(crate) const fn omitted_unmapped_members(&self) -> u64 {
        match &self.waiting {
            Some(waiting) => waiting.omitted.unmapped_members,
            None => 0,
        }
    }

    /// What was noted so far, which this log then no longer has.
    #[inline]
    pub(crate) fn take_all(&mut self) -> Self {
        Self {
            data_loss: self.data_loss,
            waiting: self.waiting.take(),
        }
    }

    /// Add what `attempt` noted.
    pub(crate) fn absorb(&mut self, attempt: Self) {
        if let Some(attempt) = attempt.waiting {
            self.add(*attempt);
        }
    }

    #[cold]
    fn add(&mut self, attempt: Waiting) {
        for lost in attempt.bases.into_iter().chain(attempt.others) {
            self.push(lost);
        }
        let waiting = self.waiting.get_or_insert_default();
        waiting.omitted.unmapped_members += attempt.omitted.unmapped_members;
        waiting.omitted.others += attempt.omitted.others;
        match (&mut waiting.seen, attempt.seen) {
            (Some(seen), Some(more)) => more.hashes.into_iter().for_each(|hash| {
                seen.add(hash);
            }),
            (seen @ None, more) => *seen = more,
            (Some(_), None) => {}
        }
    }

    fn seen(&self) -> Option<&Seen> {
        self.waiting.as_ref()?.seen.as_ref()
    }

    /// Note a loss of a context that `self` and `known` have not seen.
    fn note_once(&mut self, known: &Self, lost: LostData) {
        let known = known.seen();
        let seen = &mut self.waiting.get_or_insert_default().seen;
        let seen = seen.get_or_insert_with(|| known.map(Seen::empty).unwrap_or_default());
        let hash = seen.hash(&lost);
        if !known.is_some_and(|known| known.hashes.contains(&hash)) && seen.add(hash) {
            self.push(lost);
        }
    }
}

/// Keyed hashes of losses.
#[derive(Debug, Default)]
struct Seen {
    hasher: RandomState,
    // bounded: by `LossLog::MOST`.
    hashes: HashSet<u64>,
}

impl Seen {
    /// Another one that gives the same hashes.
    fn empty(&self) -> Self {
        Self {
            hasher: self.hasher.clone(),
            hashes: HashSet::new(),
        }
    }

    fn hash(&self, lost: &LostData) -> u64 {
        let place = lost.position().map(|place| place.byte_offset());
        self.hasher.hash_one((lost.kind(), lost.text(), place))
    }

    /// Whether `hash` is new, as far as there was room to remember.
    fn add(&mut self, hash: u64) -> bool {
        if self.hashes.len() < LossLog::MOST {
            return self.hashes.insert(hash);
        }
        !self.hashes.contains(&hash)
    }
}

/// Takes the losses of one attempt to expand a part of the document. A part
/// that has to wait for a remote context is expanded again, so they count
/// only once an attempt is the last.
pub(crate) struct LossTally<'a> {
    data_loss: DataLoss,
    /// Whether the contexts come from the caller and not from the document.
    is_callers: bool,
    /// Whether a term without a valid IRI is a loss and not an error.
    ignores_terms: bool,
    known: &'a LossLog,
    noted: RefCell<LossLog>,
    /// Losses that each place in the document tells, also where the context
    /// is one that was processed before.
    placed: Cell<usize>,
    in_contexts: Cell<usize>,
}

impl<'a> LossTally<'a> {
    pub(crate) fn new(data_loss: DataLoss, is_callers: bool, known: &'a LossLog) -> Self {
        Self {
            data_loss,
            is_callers,
            ignores_terms: false,
            known,
            noted: RefCell::default(),
            placed: Cell::new(0),
            in_contexts: Cell::new(0),
        }
    }

    /// Ignore terms without a valid IRI if `ignores`.
    pub(crate) const fn ignoring_terms(mut self, ignores: bool) -> Self {
        self.ignores_terms = ignores;
        self
    }

    /// `result`, from the definition of a term, or `None` if that has no valid
    /// IRI and such terms are ignored.
    pub(crate) fn or_ignored<T>(&self, result: Expanded<T>) -> Expanded<Option<T>> {
        match result {
            Err(Halt::Term(_)) if self.ignores_terms => Ok(None),
            Err(Halt::Term(error)) => Err(Halt::Error(error)),
            other => other.map(Some),
        }
    }

    pub(crate) fn finish(self) -> LossLog {
        self.noted.into_inner()
    }

    /// Note that `text` is left out, or stop if that is not allowed.
    #[cold]
    pub(crate) fn lose(&self, kind: LossKind, text: &str) -> Expanded<()> {
        if self.data_loss.refuses(kind) {
            return Err(Halt::Lost(LostData::new(kind, text)));
        }
        self.noted.borrow_mut().note(kind, text);
        Ok(())
    }

    /// As [`Self::lose`], because of the member `name`.
    #[cold]
    pub(crate) fn lose_member(&self, kind: LossKind, text: &str, name: &Key) -> Expanded<()> {
        let lost = || LostData::new(kind, text).of_member(name);
        if self.data_loss.refuses(kind) {
            return Err(Halt::Lost(lost()));
        }
        self.noted.borrow_mut().note_with(kind, lost);
        Ok(())
    }

    /// As [`Self::lose`], for a part of a context. That is noted once, no
    /// matter how often the context is processed.
    #[cold]
    pub(crate) fn lose_in_context(&self, kind: LossKind, text: &str) -> Expanded<()> {
        self.lose_once(LostData::new(kind, text))
    }

    /// Leave out `term`, which its context has as `name`.
    #[cold]
    pub(crate) fn ignore_term(&self, term: &str, name: Option<&Key>) -> Expanded<()> {
        self.placed.set(self.placed.get() + 1);
        self.lose_once(LostData::new(LossKind::InvalidTerm, term).of(name))
    }

    fn lose_once(&self, lost: LostData) -> Expanded<()> {
        if self.data_loss.refuses(lost.kind()) {
            return Err(Halt::Lost(lost));
        }
        self.note_once(lost);
        Ok(())
    }

    /// The `@base` called `name` does not give an IRI with `text`.
    ///
    /// The specification has an error for it, and its test suite reads such a
    /// document. So it is a loss where losses are allowed, unless the caller
    /// gave the context.
    #[cold]
    pub(crate) fn invalid_base(&self, text: &str, name: Option<&Key>) -> Expanded<()> {
        if self.is_callers || self.data_loss.refuses(LossKind::InvalidBase) {
            return Err(Halt::code_at(Code::InvalidBaseIri, text, name));
        }
        self.placed.set(self.placed.get() + 1);
        self.note_once(LostData::new(LossKind::InvalidBase, text).of(name));
        Ok(())
    }

    fn note_once(&self, lost: LostData) {
        self.in_contexts.set(self.in_contexts.get() + 1);
        self.noted.borrow_mut().note_once(self.known, lost);
    }

    /// How many losses that each place tells, and how many in all, contexts
    /// have had so far, also those that were noted before.
    pub(crate) const fn of_contexts(&self) -> (usize, usize) {
        (self.placed.get(), self.in_contexts.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loss::LossKinds;

    #[test]
    fn a_full_log_counts_and_keeps_room_for_an_invalid_base() {
        let mut log = LossLog::default();
        for _ in 0..LossLog::MOST + 3 {
            log.note(LossKind::Keyword, "@x");
        }
        log.note(LossKind::InvalidBase, "a b");
        assert_eq!(log.omitted(), 3);
        assert_eq!(log.take().unwrap().kind(), LossKind::InvalidBase);
        let rest = std::iter::from_fn(|| log.take()).count();
        assert_eq!(rest, LossLog::MOST);
    }

    #[test]
    fn a_refused_loss_is_found_behind_a_full_log() {
        let allowed = LossKinds::from([LossKind::Keyword]);
        let mut log = LossLog::new(DataLoss::RefuseExcept(allowed));
        for _ in 0..LossLog::MOST + 3 {
            log.note(LossKind::Keyword, "@x");
        }
        assert_eq!(log.take_refused(), None);
        log.note(LossKind::InvalidLanguage, "e n");
        log.note(LossKind::FreeFloating, "v");
        let refused = log.take_refused().unwrap();
        assert_eq!(refused.kind(), LossKind::InvalidLanguage);
        assert_eq!(log.take().unwrap().kind(), LossKind::Keyword);
    }

    #[test]
    fn a_context_loses_something_once() {
        let mut log = LossLog::default();
        for _ in 0..3 {
            let tally = LossTally::new(DataLoss::Allow, false, &log);
            for _ in 0..2 {
                tally.lose_in_context(LossKind::Keyword, "@x").unwrap();
                tally.invalid_base("a b", None).unwrap();
            }
            assert_eq!(tally.of_contexts(), (2, 4));
            let noted = tally.finish();
            log.absorb(noted);
        }
        assert_eq!(std::iter::from_fn(|| log.take()).count(), 2);
    }

    #[test]
    fn a_base_from_the_caller_is_never_a_loss() {
        let log = LossLog::default();
        let tally = LossTally::new(DataLoss::Allow, true, &log);
        assert!(matches!(
            tally.invalid_base("a b", None),
            Err(Halt::Error(_))
        ));
    }
}
