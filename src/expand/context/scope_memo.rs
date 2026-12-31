//! [`ScopeMemo`] — what contexts of terms and of other documents resulted in.

use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, BuildHasherDefault, Hasher};
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::term::Direction;
use super::{ActiveContext, ContextProcessor, ProcessFlags, RemoteDocumentBody};
use crate::expand::halt::Expanded;
use crate::json::JsonValue;

impl ContextProcessor<'_> {
    /// Process the context of a term, the same each time the term is used.
    pub(crate) fn process_scoped(
        &self,
        active: &ActiveContext,
        scope: &Arc<JsonValue>,
        base_url: Option<&Arc<Iri<String>>>,
        flags: ProcessFlags,
    ) -> Expanded<ActiveContext> {
        let source = Source::Term(Arc::clone(scope));
        self.remember(active, source, base_url, flags, || {
            self.process_with(active, scope, base_url, &mut Vec::new(), flags)
        })
    }

    /// The result of `process`, which applies the context of `source` to
    /// `active` and depends on nothing else, or an earlier one.
    pub(super) fn remember(
        &self,
        active: &ActiveContext,
        source: Source,
        base_url: Option<&Arc<Iri<String>>>,
        flags: ProcessFlags,
        process: impl FnOnce() -> Expanded<ActiveContext>,
    ) -> Expanded<ActiveContext> {
        let key = ScopeKey {
            input: Identity::of(active),
            source: source.address(),
            base_url: address(base_url),
            flags,
        };
        let known = self.memo.scopes.borrow().get(&key, active);
        if let Some(output) = known
            && output.bytes <= self.max_bytes
        {
            self.memo.leave_room_for(output.bytes, self.max_bytes);
            return Ok(output);
        }
        let (output, steps) = self.steps.of(process);
        let output = output?;
        if steps < ScopeMemo::MANY && !self.memo.scopes.borrow_mut().repeats(&key) {
            return Ok(output);
        }
        let entry = Entry {
            input: active.clone(),
            _source: source,
            _base_url: base_url.cloned(),
            output: output.clone(),
        };
        let most = self
            .max_bytes
            .saturating_sub(output.bytes)
            .saturating_sub(self.memo.local_bytes());
        self.memo.scopes.borrow_mut().put(key, entry, most);
        Ok(output)
    }
}

/// Where shared data is, or 0 for none.
fn address<T: ?Sized>(shared: Option<&Arc<T>>) -> usize {
    shared.map_or(0, |shared| Arc::as_ptr(shared).addr())
}

/// The parts that active contexts of one document can differ in, by address.
/// While a context is held, no other one with its identity says anything else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Identity {
    terms: usize,
    base: usize,
    vocab: usize,
    language: usize,
    direction: Option<Direction>,
    previous: usize,
}

impl Identity {
    fn of(context: &ActiveContext) -> Self {
        Self {
            terms: context.terms.address(),
            base: address(context.base.as_ref()),
            vocab: address(context.vocab.as_ref()),
            language: address(context.language.as_ref()),
            direction: context.direction,
            previous: address(context.previous.get()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ScopeKey {
    input: Identity,
    source: usize,
    base_url: usize,
    flags: ProcessFlags,
}

/// Hashes addresses, which a document does not choose.
#[derive(Default)]
struct AddressHasher(u64);

impl Hasher for AddressHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(byte.into());
        }
    }

    fn write_u8(&mut self, value: u8) {
        self.write_u64(value.into());
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = (self.0.rotate_left(5) ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn write_usize(&mut self, value: usize) {
        self.write_u64(value as u64);
    }

    fn write_isize(&mut self, value: isize) {
        self.write_u64(value as u64);
    }

    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 32
    }
}

type ByAddress = BuildHasherDefault<AddressHasher>;

/// Where a context is that may apply many times.
pub(super) enum Source {
    /// In the definition of a term.
    Term(Arc<JsonValue>),
    /// In another document.
    Remote(Arc<RemoteDocumentBody>),
}

impl Source {
    fn address(&self) -> usize {
        match self {
            Self::Term(context) => address(Some(context)),
            Self::Remote(document) => address(Some(document)),
        }
    }
}

/// One result. It holds everything that the addresses in its key are of.
struct Entry {
    input: ActiveContext,
    _source: Source,
    _base_url: Option<Arc<Iri<String>>>,
    output: ActiveContext,
}

impl Entry {
    /// What an entry takes without the contexts that it shares.
    const SIZE: usize = size_of::<(ScopeKey, Self)>() + 2 * size_of::<Identity>();

    /// What the output has that the input does not.
    fn added(&self) -> usize {
        self.output.bytes.saturating_sub(self.input.bytes)
    }
}

/// Results of processing contexts of terms and of other documents, for the uses
/// that follow.
///
/// Processing is pure, so a result can be used again wherever the same context
/// is applied to the same active context. When there is no room for one more,
/// all are dropped.
#[derive(Default)]
pub(super) struct ScopeMemo {
    // bounded: by `bytes`.
    entries: HashMap<ScopeKey, Entry, ByAddress>,
    /// The contexts that the entries hold, which count once.
    // bounded: two for each entry.
    held: HashSet<Identity, ByAddress>,
    /// About the memory of the entries.
    // bounded: by what `ReadLimits::max_context_bytes` leaves.
    bytes: usize,
    /// Whether there are entries from the item being read.
    has_item: bool,
    /// The hashes of small contexts that were used.
    // bounded: by `ScopeMemo::USED`.
    used: HashSet<u64, ByAddress>,
}

impl ScopeMemo {
    /// About the most memory that a byte of JSON takes as a value.
    const BYTES_PER_BYTE: usize = 32;
    /// A context with this many steps takes longer to process than to keep.
    /// Most smaller ones are used once in a document that repeats few of them,
    /// so those are kept when they are used again.
    const MANY: usize = 32;
    const USED: usize = 1024;

    /// Whether a small context was used before, as far as is known.
    fn repeats(&mut self, key: &ScopeKey) -> bool {
        if self.used.len() == Self::USED {
            self.used.clear();
        }
        !self.used.insert(self.entries.hasher().hash_one(key))
    }

    fn get(&self, key: &ScopeKey, input: &ActiveContext) -> Option<ActiveContext> {
        let entry = self.entries.get(key)?;
        let mut output = entry.output.clone();
        output.bytes = input.bytes.saturating_add(entry.added());
        Some(output)
    }

    /// Keep `entry`, unless it needs more than `most` bytes by itself.
    fn put(&mut self, key: ScopeKey, entry: Entry, most: usize) {
        let needed = Entry::SIZE + entry.output.bytes.max(entry.input.bytes);
        if needed > most {
            return;
        }
        if self.bytes.saturating_add(needed) > most {
            self.clear();
        }
        if self.held.insert(key.input) {
            self.bytes += entry.input.bytes;
        }
        self.held.insert(Identity::of(&entry.output));
        self.bytes += Entry::SIZE + entry.added();
        self.entries.insert(key, entry);
        self.has_item = true;
    }

    /// Count the item of `bytes` of JSON that ends here. Its contexts can stay
    /// because of the entries.
    pub(super) fn finish_item(&mut self, bytes: usize, most: usize) {
        if self.has_item {
            self.has_item = false;
            self.bytes = self
                .bytes
                .saturating_add(bytes.saturating_mul(Self::BYTES_PER_BYTE));
            self.shrink_to(most);
        }
    }

    /// Drop the entries if they take more than `most` bytes.
    #[inline]
    pub(super) fn shrink_to(&mut self, most: usize) {
        if self.bytes > most {
            self.clear();
        }
    }

    #[cold]
    fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::expand::context::{ContextMemo, ContextSteps, RemoteStore};
    use crate::expand::iri::KeywordSet;
    use crate::json::{JsonObject, Key};
    use crate::limits::ReadLimits;
    use crate::loss::DataLoss;
    use crate::losses::{LossLog, LossTally};
    use crate::reader::ProcessingMode;

    const LIMIT: usize = 100_000;

    /// A context of `terms` terms that start with `name`.
    fn scope(name: &str, terms: usize) -> Arc<JsonValue> {
        let mut object = JsonObject::new();
        for index in 0..terms {
            let iri = JsonValue::String(format!("urn:{name}{index}"));
            object.insert(Key::new(&format!("{name}{index}")), iri);
        }
        Arc::new(JsonValue::Object(object))
    }

    fn empty() -> ActiveContext {
        ActiveContext::new(
            None,
            ProcessingMode::JsonLd1_1,
            KeywordSet::JsonLd1_1,
            DataLoss::Allow,
            false,
        )
    }

    fn with_processor(test: impl FnOnce(ContextProcessor<'_>)) {
        test(ContextProcessor {
            store: &RemoteStore::default(),
            memo: &ContextMemo::default(),
            steps: &ContextSteps::new(None),
            limits: &ReadLimits::default(),
            max_bytes: LIMIT,
            losses: &LossTally::new(DataLoss::Allow, false, &LossLog::default()),
        });
    }

    fn apply(
        processor: ContextProcessor<'_>,
        active: &ActiveContext,
        scope: &Arc<JsonValue>,
    ) -> ActiveContext {
        let result = processor.process_scoped(active, scope, None, ProcessFlags::DEFAULT);
        let Ok(output) = result else {
            panic!("the context is within the limit");
        };
        output
    }

    #[test]
    fn a_large_context_is_processed_once() {
        with_processor(|processor| {
            let scope = scope("t", ScopeMemo::MANY);
            let first = apply(processor, &empty(), &scope);
            assert!(
                apply(processor, &empty(), &scope)
                    .terms
                    .is_same(&first.terms)
            );
            // Another active context gives another result.
            let mut other = empty();
            other.vocab = Some("urn:v:".into());
            let other = apply(processor, &other, &scope);
            assert!(!other.terms.is_same(&first.terms));
            assert_eq!(other.vocab.as_deref(), Some("urn:v:"));
        });
    }

    #[test]
    fn a_small_context_is_processed_twice() {
        with_processor(|processor| {
            let scope = scope("t", 1);
            let first = apply(processor, &empty(), &scope);
            let second = apply(processor, &empty(), &scope);
            assert!(!second.terms.is_same(&first.terms));
            for _ in 0..3 {
                assert!(
                    apply(processor, &empty(), &scope)
                        .terms
                        .is_same(&second.terms)
                );
            }
        });
    }

    /// Many results, long texts and long documents never take more than the
    /// limit, together with the context in use.
    #[test]
    fn the_results_stay_within_the_limit() {
        with_processor(|processor| {
            let scopes: Vec<_> = (0..50)
                .map(|index| scope(&format!("s{index}-"), 40))
                .collect();
            let mut most = 0;
            for round in 0..200 {
                let mut active = empty();
                active.vocab = Some("v".repeat(1000).into());
                active.bytes = 1000;
                let output = apply(processor, &active, &scopes[round % 50]);
                let bytes = processor.memo.scopes.borrow().bytes;
                assert!(bytes + output.bytes <= LIMIT);
                most = most.max(bytes);
                if round % 10 == 0 {
                    processor.memo.finish_item(round, LIMIT);
                    assert!(processor.memo.scopes.borrow().bytes <= LIMIT);
                }
            }
            assert!(most > LIMIT / 2);
            processor.memo.finish_item(LIMIT, LIMIT);
            assert!(processor.memo.scopes.borrow().entries.is_empty());
        });
    }

    /// A context in use may need the room of the results.
    #[test]
    fn a_context_in_use_goes_first() {
        with_processor(|processor| {
            for index in 0..6 {
                apply(processor, &empty(), &scope(&format!("s{index}-"), 40));
            }
            assert!(processor.memo.scopes.borrow().bytes > LIMIT / 2);
            let mut active = empty();
            assert!(processor.keep(&mut active, LIMIT).is_ok());
            assert_eq!(processor.memo.scopes.borrow().bytes, 0);
        });
    }
}
