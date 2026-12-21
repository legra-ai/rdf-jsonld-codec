//! The division of the caller's memory budget, and what reuse retains.

use memory_budget::reader::{MemoryBudget, MemoryBudgetError};

/// How a reader sizes its input window, in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct MemoryPlan {
    /// The window before the source has filled it.
    pub(crate) first_window: usize,
    /// The size up to which reads that fill the window double it: the
    /// budget.
    pub(crate) max_window: usize,
}

impl MemoryPlan {
    /// The smallest budget.
    pub(crate) const MINIMUM: MemoryBudget = MemoryBudget::new(512);
    /// 2 KiB keeps the window, and so the reader's peak heap, below
    /// oxjsonld's.
    pub(crate) const DEFAULT: MemoryBudget = MemoryBudget::new(Self::FIRST_WINDOW);
    /// The division of [`Self::DEFAULT`].
    pub(crate) const DEFAULT_PLAN: Self = Self::of(Self::DEFAULT);

    const FIRST_WINDOW: usize = 2 * 1024;

    /// Divide `budget`, refused below [`Self::MINIMUM`].
    pub(crate) fn try_new(budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        budget.at_least(Self::MINIMUM).map(Self::of)
    }

    const fn of(budget: MemoryBudget) -> Self {
        let max_window = budget.bytes();
        Self {
            first_window: if max_window < Self::FIRST_WINDOW {
                max_window
            } else {
                Self::FIRST_WINDOW
            },
            max_window,
        }
    }
}

/// What one table or scratch buffer may carry to the next document.
pub(crate) struct Retained;

impl Retained {
    /// Entries of a scratch buffer.
    pub(crate) const SCRATCH: usize = 256;
    /// Text of a name table or of a remembered context, in bytes.
    pub(crate) const TEXT: usize = 8 * 1024;
    /// Room of a hash table, in entries.
    const ENTRIES: usize = 112;

    /// Whether a table with room for `capacity` entries and holding `text`
    /// bytes may stay; a larger one is released.
    pub(crate) const fn allows(capacity: usize, text: usize) -> bool {
        capacity <= Self::ENTRIES && text <= Self::TEXT
    }
}

#[cfg(test)]
mod tests {
    use super::{MemoryBudget, MemoryPlan};

    fn plan(bytes: usize) -> (usize, usize) {
        let plan = MemoryPlan::try_new(MemoryBudget::new(bytes)).unwrap();
        (plan.first_window, plan.max_window)
    }

    #[test]
    fn a_budget_below_the_minimum_is_refused() {
        let error = MemoryPlan::try_new(MemoryBudget::new(511)).unwrap_err();
        assert_eq!(error.requested().bytes(), 511);
        assert_eq!(error.minimum(), MemoryPlan::MINIMUM);
    }

    #[test]
    fn the_window_starts_at_two_kibibytes_and_may_grow_to_the_budget() {
        assert_eq!(plan(512), (512, 512));
        assert_eq!(plan(2048), (2048, 2048));
        assert_eq!(plan(64 * 1024), (2048, 64 * 1024));
        assert_eq!(
            MemoryPlan::try_new(MemoryPlan::DEFAULT),
            Ok(MemoryPlan::DEFAULT_PLAN)
        );
    }
}
