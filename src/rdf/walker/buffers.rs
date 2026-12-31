//! [`WalkerBuffers`] — what a walker leaves to the next one.

use std::collections::VecDeque;

use super::draft::Draft;
use super::{NodeFrame, RdfWalker, Task};
use crate::budget::Retained;
use crate::rdf::literal::Constants;

/// The allocations of a walker between two documents.
#[derive(Default)]
pub(crate) struct WalkerBuffers {
    pub(super) tasks: Vec<Task>,
    pub(super) frames: Vec<NodeFrame>,
    pub(super) ready: VecDeque<Draft>,
    pub(super) constants: Option<Constants>,
}

impl RdfWalker {
    /// The emptied buffers and the constant terms.
    pub(crate) fn into_buffers(mut self) -> WalkerBuffers {
        self.clear();
        self.tasks.shrink_to(Retained::SCRATCH);
        self.frames.shrink_to(Retained::SCRATCH);
        WalkerBuffers {
            tasks: self.tasks,
            frames: self.frames,
            ready: self.ready,
            constants: Some(self.policy.into_constants()),
        }
    }
}
