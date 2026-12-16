use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use iri_rfc3987::Iri;

use super::ContextCacheLimits;

/// A context response accepted within the per-context size limit.
#[derive(Debug)]
pub(crate) struct ResolvedContext {
    document_url: Iri<String>,
    body: Vec<u8>,
}

impl ResolvedContext {
    pub(super) fn new(document_url: Iri<String>, body: Vec<u8>) -> Self {
        Self { document_url, body }
    }

    pub(crate) fn document_url(&self) -> &Iri<String> {
        &self.document_url
    }

    pub(crate) fn body(&self) -> &[u8] {
        &self.body
    }

    fn weight(&self, request: &str) -> usize {
        request.len() + self.document_url.as_str().len() + self.body.len()
    }
}

/// Least-recently-used context cache bounded by entry count and bytes.
///
/// The recency queue holds one slot per entry, so every operation is
/// bounded by the configured entry count.
#[derive(Debug)]
pub(super) struct ContextCache {
    limits: ContextCacheLimits,
    entries: HashMap<String, Arc<ResolvedContext>>,
    recency: VecDeque<String>,
    bytes: usize,
}

impl ContextCache {
    pub(super) fn new(limits: ContextCacheLimits) -> Self {
        Self {
            limits,
            entries: HashMap::new(),
            recency: VecDeque::new(),
            bytes: 0,
        }
    }

    pub(super) fn get(&mut self, request: &str) -> Option<Arc<ResolvedContext>> {
        let context = Arc::clone(self.entries.get(request)?);
        self.touch(request);
        Some(context)
    }

    /// Insert unless the entry alone exceeds the byte budget.
    pub(super) fn insert(&mut self, request: String, context: Arc<ResolvedContext>) {
        let weight = context.weight(&request);
        if weight > self.limits.max_bytes().get() {
            return;
        }
        self.remove(&request);
        while self.entries.len() >= self.limits.max_entries().get()
            || self.bytes + weight > self.limits.max_bytes().get()
        {
            let Some(oldest) = self.recency.pop_front() else {
                break;
            };
            self.forget(&oldest);
        }
        self.bytes += weight;
        self.recency.push_back(request.clone());
        self.entries.insert(request, context);
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    fn touch(&mut self, request: &str) {
        if let Some(position) = self.recency.iter().position(|entry| entry == request)
            && let Some(entry) = self.recency.remove(position)
        {
            self.recency.push_back(entry);
        }
    }

    fn remove(&mut self, request: &str) {
        if let Some(position) = self.recency.iter().position(|entry| entry == request) {
            self.recency.remove(position);
            self.forget(request);
        }
    }

    fn forget(&mut self, request: &str) {
        if let Some(context) = self.entries.remove(request) {
            self.bytes -= context.weight(request);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::*;

    fn context(body: &str) -> Arc<ResolvedContext> {
        let url = Iri::parse_owned("urn:c".to_owned()).unwrap();
        Arc::new(ResolvedContext::new(url, body.as_bytes().to_vec()))
    }

    fn cache(entries: usize, bytes: usize) -> ContextCache {
        ContextCache::new(ContextCacheLimits::new(
            NonZeroUsize::new(entries).unwrap(),
            NonZeroUsize::new(bytes).unwrap(),
        ))
    }

    #[test]
    fn evicts_the_least_recently_used_entry_at_the_count_limit() {
        let mut cache = cache(2, 1024);
        cache.insert("a".into(), context("{}"));
        cache.insert("b".into(), context("{}"));
        assert!(cache.get("a").is_some());
        cache.insert("c".into(), context("{}"));
        assert!(cache.get("b").is_none());
        assert!(cache.get("a").is_some() && cache.get("c").is_some());
        assert_eq!(cache.len(), 2);
    }

    #[test]
    fn keeps_the_byte_total_within_the_limit() {
        let mut cache = cache(8, 20);
        cache.insert("a".into(), context("0123456"));
        cache.insert("b".into(), context("0123456"));
        assert_eq!(cache.len(), 1);
        assert!(cache.get("b").is_some());
        assert!(cache.bytes() <= 20);
        cache.insert("huge".into(), context(&"x".repeat(64)));
        assert!(cache.get("huge").is_none());
        assert!(cache.get("b").is_some());
    }

    #[test]
    fn replacing_an_entry_does_not_double_count_it() {
        let mut cache = cache(2, 1024);
        cache.insert("a".into(), context("{}"));
        cache.insert("a".into(), context("{}"));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.bytes(), 1 + 5 + 2);
    }
}
