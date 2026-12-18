//! Options of the indexed writer.

use std::num::NonZeroUsize;

/// How the indexed writer treats `rdf:type rdf:List` statements on list cells.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ListCellTypes {
    /// A cell with a type statement stays explicit, so no asserted statement
    /// is lost. This is the default.
    #[default]
    Keep,
    /// Fold a cell whose only other statements are `rdf:type rdf:List` and
    /// drop those statements, as the JSON-LD FromRDF algorithm does
    /// (JSON-LD 1.1 API §8.4.2 step 6.4.3). The output then reads back
    /// without them.
    Fold,
}

/// Resource bounds and projection choices of one indexed serialization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexedWriteOptions {
    /// Global budget of cursor opens and reads, including EOF.
    pub max_probe_steps: NonZeroUsize,
    /// Treatment of `rdf:type rdf:List` statements on list cells.
    pub list_cell_types: ListCellTypes,
}

impl IndexedWriteOptions {
    /// Options with `budget` probe steps that keep every asserted statement.
    #[must_use]
    pub const fn new(max_probe_steps: NonZeroUsize) -> Self {
        Self {
            max_probe_steps,
            list_cell_types: ListCellTypes::Keep,
        }
    }

    /// Fold typed list cells as the W3C FromRDF algorithm does.
    #[must_use]
    pub const fn fold_list_cell_types(mut self) -> Self {
        self.list_cell_types = ListCellTypes::Fold;
        self
    }
}
