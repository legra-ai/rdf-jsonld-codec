# W3C JSON-LD ToRDF qualification

This batch comes from the W3C JSON-LD API test suite at revision
[fd4f7eb41f679fb73a54923143c473c3a1d06093](https://github.com/w3c/json-ld-api/blob/fd4f7eb41f679fb73a54923143c473c3a1d06093/tests/toRdf-manifest.jsonld).
The source manifest SHA-256 is
`c4e56f9ae28916d4981584f14faaddd8c163040e3d72f5748f4540998db9600f`.
The fixture files are byte-for-byte upstream inputs and expected outputs.
Their distribution terms are in [LICENSE.md](LICENSE.md).

The runner covers all 468 entries in the pinned ToRDF manifest. The manifest
and its input and expected-output files retain their upstream bytes.

The public Tokio reader must reach EOF for a positive case. Positive
evaluation results are compared as RDF datasets up to blank-node
renaming. The comparison includes graph names and uses the crate's own
test helper: expected N-Quads are parsed with `rdf-line-codec`, and
isomorphism is decided by iterated blank-node colour refinement followed
by an exact backtracking bijection check. Language tags compare
case-insensitively. Negative evaluation results must carry the exact
expected JSON-LD error code. No Oxigraph crate takes part in the reader
or in the comparison.

The harness uses the manifest's per-document base IRI and maps every
manifest option to a reader option: `processingMode`, `useJCS` to
`JsonLiteralForm::Jcs`, `rdfDirection` to `RdfDirection::I18nDatatype` or
`RdfDirection::CompoundLiteral`, `expandContext` to `ExpandContext::Iri`
resolved against the manifest base, and `produceGeneralizedRdf` to
`ReadOptions::produce_generalized_rdf` with statements read through
`next_generalized_quad`. The suite's test vocabulary makes JSON-LD 1.1 the
default processing mode and states that `specVersion` names the
specification a case applies to; a case with `specVersion` `json-ld-1.0`
and no explicit `processingMode` therefore runs in JSON-LD 1.0 mode. An
infrastructure failure fails the run.

| Result | Cases |
| --- | ---: |
| Pass | 468 |

Every case passes; there are no exceptions. The generalized RDF cases
`t0118` and `te075` produce blank-node predicates as
`rdf_structural_model::GeneralizedQuad` values. The expected N-Quads of
those two cases carry blank-node predicates that N-Quads cannot express,
so the harness rewrites such a predicate to a marker IRI before parsing
and maps it back to a blank node for the comparison.

Remote contexts resolve through an offline fixture loader passed to the
public reader. It serves 22 byte-pinned context files from this revision
and refuses every other IRI, and the run checks the exact set of requested
IRIs. See the [async context loader](../../docs/remote-context-loader.md).

All 23 `tjs` cases pass. They do not discriminate the default JSON literal
form, which sorts members by UTF-8 bytes, from `Jcs`, which sorts by UTF-16
code units as RFC 8785 requires; a reader regression test covers that
difference.

Run the locked qualification with `cargo test --locked --test to_rdf`.
The tests read local fixtures only.

## FromRDF

The [pinned FromRDF source manifest](https://github.com/w3c/json-ld-api/blob/fd4f7eb41f679fb73a54923143c473c3a1d06093/tests/fromRdf-manifest.jsonld)
and all 106 input and expected-output files of its 54 cases retain their
upstream bytes.
The manifest SHA-256 is
`c0bcca085187a15c0b869c3902ea130922f837634486724cec38f16bab26b283`.

### Full suite as dataset equivalence

`tests/from_rdf_suite.rs` runs all 54 cases with their manifest options. Each
case writes the N-Quads input through the public Tokio writer and reads the
output back through the public reader. It then compares that dataset with the
dataset read from the expected document, up to blank-node renaming. The two
negative cases must fail with `EncodeError::InvalidJsonLiteral`.

| Cases | Pass | Exception |
| --- | ---: | ---: |
| All 54, streaming `write_quad` | 53 | 1 |
| All 54, indexed writer folding list cell types | 54 | 0 |

The writer streams. It does not build a node map, so the output shape differs
from the W3C output: nodes are not merged, duplicates are not removed, and
lists stay as `rdf:first`/`rdf:rest` cells. This check therefore covers what
the output means, not how it is shaped. One case fails by design:

- `t0016`: list folding drops `rdf:type rdf:List` from list cells. The
  streaming writer keeps the cells as nodes, so it also keeps those type
  statements and the datasets differ by exactly those statements.

  The per-quad writer cannot drop them. Folding a cell, and so dropping
  its type statement, is correct only when the cell is a blank node that
  is the object of exactly one statement in its graph, has exactly one
  `rdf:first` and one `rdf:rest`, and has no other property than
  `rdf:type rdf:List` (FromRDF step 6.4.3). A quad that arrives after the
  cell's own statements, in any order, can break each condition. A writer
  that emits each quad as it arrives must decide before it has seen those
  quads, and holding every candidate cell until the end of input is
  unbounded buffering.

  A bounded, spill-capable writer does pass it. The conditions are exact
  subject, object and graph-name probes, which `write_indexed_dataset`
  pulls from a caller-owned `IndexedDataset` through bounded cursors. A
  backend can serve them from spill storage, for example external runs
  sorted by subject, by object and by graph name. With
  `IndexedWriteOptions::fold_list_cell_types` the indexed writer folds
  typed cells and drops their type statements, and all 54 cases pass. The
  default keeps the statements because dropping them changes the dataset.

Run it with `cargo test --locked --test from_rdf_suite`.

### Output projections

The runner selects 26 of the 54 cases. It parses each N-Quads fixture
independently, writes shared RDF quads through the public Tokio writer, and
compares sorted records of graph, subject, property, and JSON value. This
accounts for ordering and grouping of top-level nodes, and for grouping
nodes inside a named graph. The comparison preserves the distinction between
`@type` and an explicit `rdf:type` predicate, reference and literal values,
and empty list objects. It retains graph boundaries and nested JSON value
structure. The selected cases use named graphs and named subjects where
applicable. They provide no qualification for nonempty list folding,
deduplication, blank-node projection, or full FromRDF output shape.

| Projection cases | Matches | Expected rejection | Fixture mismatch |
| --- | ---: | ---: | ---: |
| Default/native types and language/datatype distinction | 6 | 0 | 0 |
| Named graphs, type projection, IRI references and empty lists | 5 | 0 | 0 |
| i18n datatypes with and without direction projection | 4 | 0 | 0 |
| RDF JSON literals | 9 | 2 | 0 |

`t0027` expects native `true` and `false` for the `xsd:boolean` lexical
forms `1` and `0`. The current JSON-LD API editor's draft requires this in
RDF to Object Conversion step 2.4.2, after
[w3c/json-ld-api#656](https://github.com/w3c/json-ld-api/issues/656)
(commit `98d5f01fe5`). The 2020 JSON-LD 1.1 Recommendation keeps those forms
typed; the writer follows the draft and the fixture.

Run the locked check with `cargo test --locked --test from_rdf`. The ToRDF
baseline remains independent.


### Indexed collection projection

The indexed writer tests use the pinned input and expected output for
`t0004` and `t0005` to check nonempty list member order and graph placement.
The `t0020` and `t0021` checks compare retained list links and projected
tails with the pinned output, both in source order and reversed order.
In `t0020` a cross-graph tail reference prevents folding that tail.
In `t0021` a shared head remains explicit and its private tail folds.
The nested-list cases `tli01` through `tli03` match their expected ordered
lists in both source orders. All seven datasets round-trip up to blank-node
renaming. The pinned cycle input `t0012` and typed-cell input `t0016` also
round-trip with their cycle and type assertions preserved. The typed-cell
case does not claim the W3C projection that removes those type assertions.
These checks are separate from the 26 flat projections.

## Triple terms

`triple-terms` holds the cases for `@triple` from `tests/toRdf` of
[json-ld/json-ld-star#61](https://github.com/json-ld/json-ld-star/pull/61) at
commit `6142c6ff5cefbcf60577dded613a0e48f7075c29`, with their upstream names and
bytes. That pull request is a proposal and not part of the W3C JSON-LD 1.1 test
suite above. The files have the same license as that suite, in `LICENSE.md`.

`tests/triple_terms.rs` reads them with `ReadOptions::triple_terms`. `st04` to
`st10` and `st36` give the expected statement. `st11` to `st14`, whose node does
not stand for exactly one triple, fail with `invalid triple term`. The cases
that need `@reifies` or `@annotation` are not included.
