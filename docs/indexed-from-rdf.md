# Indexed JSON-LD collection projection

`JsonLdWriter::write_indexed_dataset` consumes a fresh writer and serializes
a supplied immutable dataset snapshot. `IndexedDataset` implements enumeration
and exact, demand-driven blank-node subject, object, and graph-name probes.
The graph-name probe includes empty graph declarations. Blank-node identity
is global to the selected dataset and its scope.

A fold replaces the anchor object and the two statements of each proven
cell with one JSON-LD list object. An anchor can be a property other than
`rdf:rest` or `rdf:type` on an IRI subject, or an `rdf:rest` or
`rdf:first` edge on a blank subject. Each cell belongs to
the anchor graph, has exactly one `rdf:first` and one `rdf:rest`, has only the
incoming edge from its predecessor, and has no graph-name use anywhere in
the dataset. The tail ends in `rdf:nil`. If an anchor lies on a closed cycle, traversal
detects the return to the initial cell. Any cycle reached from outside
would give the first repeated cell two distinct incoming edges. A cycle
through a first edge may still contain finite rest chains. Before folding
a blank subject's first edge, the writer checks its chain of unique first
and rest parents with two pointers. If that chain cycles, the first edge
stays explicit so suppressing individually finite lists cannot erase all
their anchors. Eliminated blank nodes are private to this occurrence,
so reading the list back reconstructs their statements with fresh blanks.
Writer options that project literal values apply the same way to list members
as to ordinary property values.

The outer scan tests each candidate cell's immediate incoming edge before
suppressing the cell's statements. If that edge is itself suppressed,
an enclosing proven list already covers the entire suffix. If it is retained,
it emits the suffix directly. A shared list head can therefore remain
explicit while its private tail becomes a list object. Retained `rdf:rest`
edges to `rdf:nil` emit empty list objects.

This makes suppression independent of scan order. It requires no visited
set or spill ledger. The tradeoff is quadratic index work for an admitted
chain. The caller sets a global budget for cursor opens and pulls, including
pulls that establish EOF. Exhausting this budget returns a typed error.
The writer holds the outer cursor, at most one probe cursor, and a constant
number of cursor-delivered items. A backend should bound the size of those
items if its input may contain oversized terms.

The writer rereads proven cells, using a stack capped at 32 nested lists,
and stages one expanded list item under
`WriteOptions::max_item_bytes`, the same budget used for other output
items. A list can fit the input graph limits and still exceed the
encoded item limit. An oversized item fails before any of its bytes reach
the sink. Earlier accepted items can already be in the sink. The writer
awaits the sink before pulling the next outer item.

The [FromRDF algorithm](https://www.w3.org/TR/json-ld11-api/#serialize-rdf-as-json-ld-algorithm)
also permits an explicit `rdf:type rdf:List` statement on a list cell. By
default this projection keeps those statements and their subjects in explicit
RDF form. `IndexedWriteOptions::fold_list_cell_types` selects
`ListCellTypes::Fold`: a cell whose only statements besides its first and
rest edges are `rdf:type rdf:List` in the anchor graph is proven like any
other cell, and those type statements are suppressed with it. Reading the
output back then yields the list without them, as in W3C FromRDF `t0016`.
Full FromRDF output also requires typed cell conversion and whole-dataset
node grouping. Replacing repeated indexed proofs with amortized work
would also require caller-owned indexed state for completed folds and
suppression. The existing per-quad writer remains available for sources
without exact snapshot probes.
