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
renaming. The comparison includes graph names. Negative evaluation
results must carry the exact expected JSON-LD error code. The harness
uses the manifest's per-document base IRI and its explicit processing
mode when supplied. The suite's test vocabulary specifies JSON-LD 1.1
as the default processing mode, and `specVersion` identifies the
specification used by a case. An unsupported option or document feature
has its own outcome. A broken fixture or unexpected infrastructure failure
fails the qualification run.

| Result | Cases |
| --- | ---: |
| Pass | 406 |
| Unsupported option | 31 |
| Unsupported remote context | 16 |
| Dataset mismatch | 5 |
| Unexpected acceptance | 4 |
| Unexpected syntax error | 6 |

The IRI resolution cases `t0122` and `t0123` retain dot segments from
the active base path in relative resolutions. For example, `t0123`
produces `http://a/bb/ccc/../g` where the expected object is
`http://a/bb/g`. One other dataset mismatch is scoped-context case
`tc013`. Scoped-context case `tc034` reports an invalid scoped context
instead of producing its expected RDF dataset.

Cases `te115` and `te116` expect invalid vocabulary mapping errors for
JSON-LD 1.0 specification cases that omit an explicit processing mode.
A separate regression forces JSON-LD 1.0 mode and observes the same
unexpected acceptance. These failures remain visible in
[to-rdf.tsv](to-rdf.tsv).

The 16 remote-context cases are blocked at the public async engine boundary.
In [oxjsonld 0.2.8](https://docs.rs/oxjsonld/0.2.8/oxjsonld/), the slice and
blocking reader variants expose `with_load_document_callback`. The Tokio
variant exposes no document-loader configuration. The
`remote_context_requires_a_loader_on_the_tokio_parser` regression feeds
identical document bytes to the slice engine with a memory-only context
and to the codec's Tokio reader. The control resolves the predicate, while
the codec reports `loading remote context failed` and stops. The Tokio
implementation at [upstream revision 8ee0d5f](https://github.com/oxigraph/oxigraph/blob/8ee0d5fe4fb3437290222a558c31b70b5fe49f30/lib/oxjsonld/src/to_rdf.rs#L517)
also lacks loader configuration. Those W3C cases require a loader exposed
through the async engine, with context resolution still under caller control.

The offline blocking-backend control replays 19 of those context-related
cases, using 16 additional byte-pinned context files and the existing
fixtures. It gets 17 exact graph or error matches. `ter02` and `ter03`
report `context overflow`, including in forced JSON-LD 1.0 mode.
The control also exercises redirect-relative context resolution and 32
sequential distinct cached contexts. See the [async loader boundary](../../docs/remote-context-loader.md)
for the engine and budget implications. The blocking control leaves the
Tokio ToRDF outcomes unchanged.

The reader also lacks an engine setting for `rdfDirection`. The published
engine's optional RDF 1.2 conversion only preserves direction when a
language is present and represents it as a native directional literal.
The JSON-LD 1.1 i18n-datatype and compound-literal modes need the original
direction even without a language, as in `tdi09` and `tdi11`. Postprocessing
the default quads cannot reconstruct that information. Generalized RDF
requires blank-node predicates, which the public quad and shared triple
types cannot represent. For `useJCS`, the engine's JSON serializer orders
object names by Rust string order, while JCS requires UTF-16 code-unit
order. The quad output also does not distinguish a JSON native value from
an explicit typed RDF JSON lexical form.

Run the locked qualification with `cargo test --locked --test to_rdf`.
The tests read local fixtures only.

## FromRDF projections

The [pinned FromRDF source manifest](https://github.com/w3c/json-ld-api/blob/fd4f7eb41f679fb73a54923143c473c3a1d06093/tests/fromRdf-manifest.jsonld)
and all 50 selected input and expected-output files retain their upstream bytes.
The manifest SHA-256 is
`c0bcca085187a15c0b869c3902ea130922f837634486724cec38f16bab26b283`.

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
| Default/native types and language/datatype distinction | 5 | 0 | 1 |
| Named graphs, type projection, IRI references and empty lists | 5 | 0 | 0 |
| i18n datatypes with and without direction projection | 4 | 0 | 0 |
| RDF JSON literals | 9 | 2 | 0 |

In `t0027`, the fixture expects native `false` and `true` for the two
`xsd:boolean` lexical forms `0` and `1`. The writer retains the typed
lexical strings as required by the
[JSON-LD 1.1 RDF to Object Conversion algorithm](https://www.w3.org/TR/json-ld11-api/#rdf-to-object-conversion).
The test asserts exactly those two value differences. All other
`t0027` projections match.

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
