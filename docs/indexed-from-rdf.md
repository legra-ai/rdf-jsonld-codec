# Indexed JSON-LD collection projection

`JsonLdWriter::write_indexed_dataset` consumes a fresh writer and serializes
a supplied immutable dataset snapshot. `IndexedDataset` implements enumeration
and exact, demand-driven blank-node subject, object, and graph-name probes.
The graph-name probe includes empty graph declarations. Blank-node identity
is global to the selected dataset and its scope.

A fold replaces the anchor object and the two statements of each proven
cell with one JSON-LD list object. The anchor has an IRI subject and an
ordinary property other than `rdf:rest` or `rdf:type`. Each cell belongs to
the anchor graph, has exactly one `rdf:first` and one `rdf:rest`, has only the
incoming edge from its predecessor, and has no graph-name use anywhere in
the dataset. The tail ends in `rdf:nil`. A cycle reached from the anchor
would give the first repeated cell two incoming edges and fails the
singleton check. Eliminated blank nodes are private to this occurrence,
so reading the list back reconstructs their statements with fresh blanks.

For each candidate cell statement in the outer scan, the writer walks
backwards to the anchor and repeats the forward proof before suppressing
the statement. This makes suppression independent of scan order without an
in-memory visited set or a spill ledger. The tradeoff is quadratic index
work for an admitted chain. The caller sets a global budget for cursor
opens and pulls, including pulls that establish EOF. Exhausting this
budget returns a typed error. The writer holds the outer cursor and at
most one probe cursor and a constant number of cursor-delivered items.
A backend should bound the size of those items if its input may contain
oversized terms.

The writer rereads proven cells and stages one expanded list item under
`WriteOptions::max_item_bytes`, the same budget used for other output
items. A list can fit the input graph limits and still exceed the
encoded item limit. An oversized item fails before any of its bytes reach
the sink. Earlier accepted items can already be in the sink. The writer
awaits the sink before pulling the next outer item.

The [FromRDF algorithm](https://www.w3.org/TR/json-ld11-api/#serialize-rdf-as-json-ld-algorithm)
also folds some list tails reached from blank-node anchors and permits
an explicit `rdf:type rdf:List` statement on a list cell. This projection
keeps those statements and cells in explicit RDF form. Full folding would
require handling those cases, nested list projections, and whole-dataset
node grouping. Replacing repeated indexed proofs with amortized work
would also require caller-owned indexed state for completed folds and
suppression. The existing per-quad writer remains available for sources
without exact snapshot probes.
