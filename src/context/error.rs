use std::error::Error;
use std::io;

/// A loader's refusal or failure to supply a requested document.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct LoadRefusal(Box<dyn Error + Send + Sync>);

impl LoadRefusal {
    pub fn new(cause: impl Into<Box<dyn Error + Send + Sync>>) -> Self {
        Self(cause.into())
    }

    pub fn cause(&self) -> &(dyn Error + Send + Sync + 'static) {
        self.0.as_ref()
    }
}

/// Why a remote context did not reach the expansion engine.
#[derive(Debug, thiserror::Error)]
pub enum ContextLoadError {
    #[error("the document loader refused the request: {0}")]
    Refused(#[source] LoadRefusal),
    #[error("reading the remote context body failed: {0}")]
    Io(#[source] io::Error),
    #[error("the remote context body exceeds {limit} bytes")]
    TooLarge { limit: usize },
    #[error("the document issued more than {limit} context requests")]
    LoadLimit { limit: usize },
    #[error("the engine requested an invalid context IRI")]
    InvalidRequest,
}
