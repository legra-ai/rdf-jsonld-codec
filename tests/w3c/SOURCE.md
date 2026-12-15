# W3C JSON-LD ToRDF qualification

This batch comes from the W3C JSON-LD API test suite at revision
[fd4f7eb41f679fb73a54923143c473c3a1d06093](https://github.com/w3c/json-ld-api/blob/fd4f7eb41f679fb73a54923143c473c3a1d06093/tests/toRdf-manifest.jsonld).
The source manifest SHA-256 is
`c4e56f9ae28916d4981584f14faaddd8c163040e3d72f5748f4540998db9600f`.
The fixture files are byte-for-byte upstream inputs and expected outputs.
Their distribution terms are in [LICENSE.md](LICENSE.md).

The selected manifest retains original order and unmodified records. It
contains the first 64 entries, the first 16 negative evaluation entries,
every positive syntax entry, every entry with `rdfDirection` or
`expandContext`, and the first entry with each of `base` and `useJCS`.
This selects 104 of 468 upstream entries. The other 364 entries are outside
this batch.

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
| Pass | 92 |
| Unsupported option | 8 |
| Dataset mismatch | 2 |
| Unexpected acceptance | 2 |

The dataset mismatches are IRI resolution cases `t0122` and `t0123`.
Cases `te115` and `te116` expect invalid vocabulary mapping errors for
JSON-LD 1.0 specification cases that omit an explicit processing mode.
The reader reaches EOF with the suite's default 1.1 mode. The checked-in
[to-rdf.tsv](to-rdf.tsv) records these four failures and the eight
unsupported option cases individually.

Run the locked qualification with `cargo test --locked --test to_rdf`.
The tests read local fixtures only.
