use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::io::AsyncReadExt;

use super::cache::{ContextCache, ResolvedContext};
use super::{ContextCacheLimits, ContextLimits, ContextLoadError, DocumentLoader, DocumentRequest};
use crate::limit::{LimitReached, LimitedInput};

/// A caller's loader with bounded per-document and shared cache budgets.
///
/// Clones share the loader and the cache, so independent readers reuse
/// contexts without exceeding the aggregate cache limits. The cache lock is
/// never held across an await.
pub struct ContextResolver<L> {
    loader: Arc<L>,
    cache: Arc<Mutex<ContextCache>>,
    limits: ContextLimits,
}

impl<L> Clone for ContextResolver<L> {
    fn clone(&self) -> Self {
        Self {
            loader: Arc::clone(&self.loader),
            cache: Arc::clone(&self.cache),
            limits: self.limits,
        }
    }
}

impl<L> fmt::Debug for ContextResolver<L> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ContextResolver")
            .field("limits", &self.limits)
            .finish_non_exhaustive()
    }
}

impl<L: DocumentLoader> ContextResolver<L> {
    pub fn new(loader: L, limits: ContextLimits, cache: ContextCacheLimits) -> Self {
        Self {
            loader: Arc::new(loader),
            cache: Arc::new(Mutex::new(ContextCache::new(cache))),
            limits,
        }
    }

    pub fn limits(&self) -> ContextLimits {
        self.limits
    }

    /// Number of shared cache entries and their accounted bytes.
    pub fn cache_usage(&self) -> (usize, usize) {
        let cache = self.lock();
        (cache.len(), cache.bytes())
    }

    pub(crate) async fn resolve(
        &self,
        request: &DocumentRequest,
    ) -> Result<Arc<ResolvedContext>, ContextLoadError> {
        if let Some(context) = self.lock().get(request.url().as_str()) {
            return Ok(context);
        }
        let response = self
            .loader
            .load(request)
            .await
            .map_err(ContextLoadError::Refused)?;
        let (document_url, body) = response.into_parts();
        let limit = self.limits.max_context_bytes().get();
        let mut bytes = Vec::new();
        LimitedInput::new(body, limit)
            .read_to_end(&mut bytes)
            .await
            .map_err(|error| {
                if error
                    .get_ref()
                    .is_some_and(|cause| cause.is::<LimitReached>())
                {
                    ContextLoadError::TooLarge { limit }
                } else {
                    ContextLoadError::Io(error)
                }
            })?;
        let context = Arc::new(ResolvedContext::new(document_url, bytes));
        self.lock()
            .insert(request.url().as_str().to_owned(), Arc::clone(&context));
        Ok(context)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, ContextCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
