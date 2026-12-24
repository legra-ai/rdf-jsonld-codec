//! The context that a context without propagation stands in for.

use std::sync::Arc;

use super::ActiveContext;

/// The previous context, if there is one. A list of `null` contexts makes a
/// chain as long as the list, so dropping one takes no stack per link.
#[derive(Debug, Clone, Default)]
pub(crate) struct Previous(Option<Arc<ActiveContext>>);

impl Previous {
    pub(crate) fn new(context: ActiveContext) -> Self {
        Self(Some(Arc::new(context)))
    }

    pub(crate) fn get(&self) -> Option<&Arc<ActiveContext>> {
        self.0.as_ref()
    }
}

impl Drop for Previous {
    fn drop(&mut self) {
        let mut next = self.0.take();
        while let Some(mut context) = next.and_then(Arc::into_inner) {
            next = context.previous.0.take();
        }
    }
}
