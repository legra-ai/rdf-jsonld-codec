# rdf-jsonld-codec

Rust JSON-LD dataset codec. `JsonLdReader` is a native JSON-LD 1.1
processor: Context Processing, Expansion and Deserialize JSON-LD to RDF,
written over `rdf-structural-model` with no Oxigraph dependency. It is one
Tokio pull API that yields shared RDF quads through `next_quad`, one per
call, and reads input only when the next statement needs it. There is no
blocking pool and no synchronous variant. The caller supplies a
per-document blank-node scope, an optional base IRI, a JSON-LD 1.0 or 1.1
processing mode, a byte cap and a maximum number of output quads.

A bounded incremental tokenizer feeds the reader. `ReadLimits` bounds
nesting depth, the size of one JSON token, the size of one retained item,
the text that expansion adds to it, the term definitions of an active context,
the memory of all active contexts in use, the work of processing contexts and
the chain of remote contexts. Nesting depth is 256 by default; `with_max_depth` takes up to 10,000. Reading
takes no more than 2 MiB of a thread's stack at any depth; see
[what deep nesting costs](#deep-nesting).
Blank nodes take no memory. JSON-LD cannot always expand a
member before later members of its object are known, for example when
`@context` follows data, so the reader retains one item at a time: one
top-level array element, or one member of a top-level `@graph` in
streaming form, or a whole top-level object. A top-level object larger than
the item limit still streams in either form when it holds only an optional
`@context` followed by `@graph`; a member after such a `@graph` is then a
`DecodeError::StreamingOrder`. An item's
statements are then produced one per call from that item rather than
collected.

`InputForm::General` accepts any member order. `InputForm::Streaming`
enforces the key order of the [Streaming JSON-LD Working Group Note](https://www.w3.org/TR/json-ld11-streaming/):
`@context` first, then `@type`, then `@id`, and reports
`DecodeError::StreamingOrder` otherwise. In streaming form a top-level
object's `@graph` members are expanded and emitted one by one; a member
after such a `@graph` is an order error, because it would turn the
default graph into a named graph after statements were delivered.

The reader supports the JSON-LD API options `rdfDirection` (i18n datatype
and compound literal, and as an extension the directional language-tagged
strings of RDF 1.2), `expandContext`, `processingMode` with the JSON-LD
1.0 error semantics, and `produceGeneralizedRdf`. Generalized statements
with blank-node predicates are read with `next_generalized_quad`; `next_quad`
reports `DecodeError::UnsupportedTerm` for them. Set `json_literals` to
`JsonLiteralForm::Jcs` for the `useJCS` option, which writes each RDF JSON
literal in [RFC 8785](https://www.rfc-editor.org/rfc/rfc8785) form.
JSON-LD processing errors carry their specification code as a
`JsonLdErrorCode`.

A language tag keeps the spelling of the document, wherever it is written:
on a value, in a context, or as the key of a language map. JSON-LD allows a
processor to write it in lower case, which this reader only does where RDF
asks for it, in an i18n datatype and a compound literal.

`JsonLdReader::prefixes` reports the prefixes of the document's top-level
context: the terms that may begin a compact IRI, with their IRIs.

JSON-LD 1.1 counts a term with an expanded definition, such as
`"x": {"@id": "urn:x#"}`, as a prefix only with `"@prefix": true`. Set
`ReadOptions::expanded_term_prefixes` to count it as one whenever its IRI ends
in a gen-delim, as a simple definition `"x": "urn:x#"` does: `x:p` is then
`urn:x#p`, and `prefixes` reports `x`. An explicit `"@prefix": false` still
wins. Some applications read contexts that way, RDFLib among them. JSON-LD 1.0
expands a compact IRI with any term, so in that processing mode the option
changes only what `prefixes` reports.

Two more options read a document as RDFLib does where that deviates from JSON-LD 1.1:

- `ReadOptions::rdflib_scoped_contexts` applies the contexts of types and terms where
  RDFLib 7.6.0 applies them. A node of a type with a context can then have a term with a
  context of its own without losing the first one, and its terms also apply in `@reverse`,
  but not in `@nest` and `@index` maps. The documentation of the option has the exact rules
  and the differences that stay.
- `ReadOptions::ignore_null_datatypes` reads `{"@value": "v", "@type": "t"}` with
  `"t": null` in the context as the string `"v"` instead of an error.

## Losses

The JSON-LD algorithms leave out what they cannot express: a node with a
relative IRI but no base, a value with an ill-formed language tag, an unknown
keyword. `JsonLdReader::next_loss` tells what was left out. Set
`ReadOptions::data_loss` to `DataLoss::Refuse` to get `DecodeError::DataLoss`
instead, or to `DataLoss::RefuseExcept(kinds)` to get it for all but some kinds:

```rust
// Ordinary JSON may have members that are not data.
options.data_loss = DataLoss::RefuseExcept(LossKinds::from([LossKind::UnmappedMember]));
```

`DataLoss::refuse_only(kinds)` is the other way round: an error for these kinds alone.
`next_loss` then tells of the kinds that are left out. All hold the kind and the
text of what is lost, up to 256 bytes of it:

| `LossKind` | The document has |
| --- | --- |
| `Keyword` | a term in the form of a keyword that JSON-LD 1.1 does not define, such as `@annotation` |
| `RelativeIri` | an IRI that stays relative after expansion |
| `InvalidIri` | an IRI outside the grammar of RFC 3987 |
| `InvalidBase` | a `@base` that does not give an IRI; relative IRIs then have no base |
| `InvalidTerm` | a term without a valid IRI, which `ReadOptions::ignore_invalid_terms` reads as null |
| `InvalidLanguage` | an ill-formed language tag |
| `MissingLanguage` | a value of type `rdf:langString` or `rdf:dirLangString` without a language |
| `Direction` | a base direction that `rdf_direction` cannot write |
| `BlankPredicate` | a blank node as a property |
| `FreeFloating` | a value or list that belongs to no node |
| `RoundedInteger` | an integer that a double cannot hold exactly, unless `ReadOptions::integers` keeps it |
| `RepeatedMember` | the same member twice in one JSON object; only the last counts |
| `UnmappedMember` | a member that the context does not map to an IRI, such as a misspelt term |
| `EmptyGraph` | a named graph without a statement in any node object with its `@id` (only with `Refuse`) |

Ask `next_loss` after each statement and after the end or an error:

```rust
let quad = reader.next_quad().await?;
while let Some(lost) = reader.next_loss() {
    if lost.kind() == LossKind::InvalidBase {
        return Err(format!("{lost}, at {:?}", lost.position()).into());
    }
}
```

It never tells of `EmptyGraph`, which takes extra work in every document and with
which no statement is lost; that is found where it is refused. The other kinds cost a
document without losses nothing. At most 1,024 losses wait until the caller asks;
`JsonLdReader::unreported_losses` counts those that did not fit.

An invalid `@base` is an error in the specification (`invalid base IRI`), while its
test suite has a document with one that must be read. So it is that error where it
is refused, at the place of the `@base`, and in the context of
`ReadOptions::expand_context`, and a loss otherwise. It has room of its own among
the waiting losses, so others never push it out, and it waits before the first
statement of the item that has it.

A member that is not data needs `null` in the context, as in
`"@context": { "comment": null }`. That is not a loss.

`LostData::position` and `JsonLdReader::error_position` tell where the name of the
lost member starts, for a member that is not mapped, is an unknown keyword or stays
relative, for the first `@graph` of an empty graph, and for an invalid `@base`. An
empty graph is found at the end of the document, because a later node object can
have its statements. With `Allow` a loss has a position only for an invalid `@base`
of the document itself, and for terms and members if `ReadOptions::ignored_indexes`
or `ReadOptions::ignore_invalid_terms` is set.

A context with a term whose IRI is relative or invalid, such as
`{"t": "x", "name": "http://schema.org/name"}`, makes the whole document an error.
With `ReadOptions::ignore_invalid_terms` the reader reads the document as if the context
said `null` for the term, as in `{"t": null}`, also with a `@vocab`. A member or type `t` is
then left out, `t:a` is the IRI `t:a`, and a value with the datatype `t` is an error. A term
that is meant for a prefix, such as `{"t": "http://example.org/{x}#"}`, is different: all that
uses `t:a` is then left out. A list never loses an item: the document is an error instead. Each
such term is a loss with its position, and so is what is left out with it. An invalid
`@type`, `@index` or `@reverse` stays an error, because the term would mean something else
without it.

An index is no loss, because JSON-LD gives it no meaning: neither an `@index` nor a key of
an `@index` map becomes a statement, except for a property-valued index. A program that
wants to say so sets `ReadOptions::ignored_indexes`; `JsonLdReader::ignored_indexes` then
counts them and tells where the first one is.

## Triple terms

JSON-LD 1.1 has no syntax for the triple terms of RDF 1.2, and ignores
keywords it does not know. Set `ReadOptions::triple_terms` to read them:

```json
{ "@id": "ex:s", "ex:p": { "@triple": { "@id": "ex:a", "ex:b": "c" } } }
```

gives the one statement `<ex:s> <ex:p> <<( <ex:a> <ex:b> "c" )>>` and does not
assert the triple in it. The node object under `@triple` must stand for exactly
one triple: one value of one property, or one `@type`, without a list, `@graph`,
`@reverse` or further properties on the value. Anything else fails with
`JsonLdErrorCode::InvalidTripleTerm`, and so do another entry beside `@triple`
and nesting deeper than the 32 levels of the RDF model. The value of the triple
can again be a triple term, and a term definition can be an alias of `@triple`.

This follows the most recent proposal of the JSON-LD Community Group,
[json-ld/json-ld-star#61](https://github.com/json-ld/json-ld-star/pull/61) at
commit [`6142c6f`](https://github.com/json-ld/json-ld-star/tree/6142c6ff5cefbcf60577dded613a0e48f7075c29/tests)
of 19 May 2025, whose test cases for `@triple`
[run here](tests/w3c/SOURCE.md#triple-terms). It is not a W3C Recommendation and
can still change. Its other two keywords, `@reifies` and `@annotation`, are not
supported: they are ignored, with or without this option, unless
[losses are refused](#losses). State a reifier with
the property `rdf:reifies` and a `@triple` value instead.

## Beside the quads

- `JsonLdReader::lend_quad` lends the next quad instead of giving it. The terms
  stay in the reader until the next pull, for a consumer that copies them into its
  own store, and most quads then take fewer allocations. For a caller that needs
  no copy of its own, reading the `@graph` document of [the benchmark](#performance)
  takes about 21 % fewer instructions than with `next_quad`.
- `JsonLdReader::blank_node_origin` tells whether the document labelled a blank
  node (`_:x`) or its syntax implied it: a node object without `@id`, a list
  cell, the node of a compound literal. It also works for blank nodes in triple
  terms. The label of a node that the document labelled depends on that label only,
  so `_:x` keeps its label when other parts of the document change.
- `JsonLdReader::document_label` gives the label `x` that the document wrote as
  `_:x`, for every occurrence of the node, or `None` for a node that the syntax
  implied. The node itself has the same label, with two exceptions: one that starts
  with `_-` gets `_-d` in front, so it never equals that of an implied node, such as
  `_-0`; and one that Turtle can't write, such as `_:a b`, is in hexadecimal
  (`_-x612062`). So Turtle, TriG, N-Triples and N-Quads can write every label.
  RDF/XML can too, except for a document's own label that starts with a digit. A
  program that must give the same file again when it reads its own output doesn't
  keep the labels of implied nodes, but numbers them itself: see `BlankNodeLabel` in
  `rdf-structural-model`.
- `JsonLdReader::datatype_origin` tells whether the document gave the datatype of
  the last quad's literal with `@type`, in the value or in the context, or its
  syntax implied it. RDF counts a plain string and one of type `xsd:string` as one
  term, so the quad cannot tell. `LentQuad::datatype_origin` answers the same.
- `ReadOptions::integers` decides about integers of 2^53 and more. JSON-LD's
  algorithms round them to a double, which is the default. With
  `IntegerForm::Digits` they keep their digits as `xsd:integer`, also from 1e21,
  or with the type that the document gives.
- `JsonLdReader::node_ordinal` numbers the parts of the document. A blank node
  that the syntax implied occurs in the statements of one ordinal only, so a
  consumer may forget such nodes when the ordinal changes.
- `JsonLdReader::position` is the byte offset and line at which the item of the
  last statement ends, for a consumer that refuses the statement.
- `JsonLdReader::error_position` is the byte offset and line at which reading
  failed: the offending byte or token of text that is not JSON, and the end of
  the item (a top-level object or a member of a top-level array) for an error in
  its JSON-LD. A [loss](#losses) of one member has the place of its name.

## Remote contexts and the writer

`JsonLdReader::new` refuses remote contexts.
`JsonLdReader::with_resolver` loads them through a caller's async
`DocumentLoader` with per-context byte, per-document request, and shared
cache count and byte limits. See [async context loading](docs/remote-context-loader.md).
Its quad API represents graph membership on statements. It does not report
empty named graph declarations. A read can return successful quads before
a later error. Treat EOF as the success boundary, and discard the reader
if an in-progress read is cancelled.

`JsonLdWriter` emits one expanded JSON-LD array item per RDF 1.1 quad.
`write_dataset_item` also emits explicit named graph declarations as named
graph objects with an empty `@graph` array. The default graph is implicit.
The writer checks the caller's output-item byte limit before touching the
sink and awaits all writes. Call `grouping_subjects()` to write consecutive
quads about one subject as one node object, within the same item limit.
`write_quad` and `write_dataset_item` take a reference to a structural value, or
a `QuadView` or `DatasetItemView` of text that the caller holds, such as the
terms of a store, without an owned copy.
`JsonLdEncoder` is the encoder inside the writer. It appends the same items to
a `Vec` of the caller and does no I/O. Several of them can write one document
in pieces: what an encoder wrote up to `finish` is a piece, and the caller puts
the brackets of the array around the pieces and a comma between them.
The writer retains no index of earlier subjects, predicates, or
graphs. The writer uses one caller-selected blank-node scope to prevent
collisions and encodes labels without including the scope IRI in the output.
Call `preserving_blank_node_labels()` to write the labels as they are instead,
if they are valid ones.
A different scope or RDF 1.2 term is an explicit error. Set `use_rdf_type`
to false for the JSON-LD 1.1 default, which emits an RDF type statement as
`@type` when the object is an IRI or blank node. Set it to true to keep the
RDF type predicate explicitly. Literal objects always use the ordinary
predicate. An `rdf:nil` object in a property value is written as an empty
`@list`. The writer retains `rdf:rest` links as IRI references so RDF list
chains can stream without a node map. Leave `use_native_types` false to keep
typed lexical strings.
Enabling it emits XSD booleans (`true`, `false`, `1` and `0`) and finite
XSD integer and double values as native JSON. Numeric lexical interpretation and the encoded
item both use the item byte budget. Invalid lexical forms, nonfinite values,
and other datatypes retain typed strings. Converting to native numbers can
round large integers and lose the original lexical form or datatype.
The writer validates the lexical form of an RDF JSON literal within the item byte limit and emits
it as a native JSON value with type `@json`. The writer checks JSON events
with the reader's tokenizer. Invalid Unicode escapes, including unpaired
surrogates in strings or member names, fail before any bytes for that item
reach the sink. Reading the result back can canonicalize
the RDF JSON lexical form, so JSON value round trips can change that spelling.
Set `rdf_direction` to `Some(RdfDirection::I18nDatatype)` to decode JSON-LD
1.1 i18n datatypes into expanded value objects with `@direction` and an
optional `@language`. With `None`, those literals retain their datatype IRIs.
Malformed i18n datatypes fail before the item reaches the sink.
Finish closes the array and flushes the caller's sink without shutting it down.
An I/O failure or cancelled write may leave partial output and makes the writer
unusable.

For caller-owned immutable datasets with exact indexes, `write_indexed_dataset`
can fold finite, untyped RDF collections into nonempty `@list` objects.
An ordinary property on an IRI subject or a blank node's `rdf:rest`
or `rdf:first` edge can anchor a list. Nested lists have a fixed 32-level
limit. Each folded list cell has two statements in that
graph. The writer checks incoming uses across the whole
dataset and retains blank nodes that also name graphs. It uses pull cursors
and a bounded output item, so the caller can serve indexes from spill storage.
Ordinary `write_quad` continues to stream raw collection statements.
By default a cell typed `rdf:List` stays explicit. `IndexedWriteOptions::fold_list_cell_types`
opts in to the W3C FromRDF behaviour, which folds such a cell and drops its
type statements.
See the [indexed projection contract](docs/indexed-from-rdf.md).

The [pinned W3C FromRDF suite](tests/w3c/SOURCE.md#fromrdf) runs all 54
cases as dataset equivalence. The streaming writer passes 53. It keeps
`rdf:type rdf:List` on list cells, so `t0016` differs by those statements.
The indexed writer with `IndexedWriteOptions::fold_list_cell_types` passes
all 54. A separate output-shape projection check covers 26 cases: 24
projections match and two invalid JSON inputs return the expected error. The
check preserves graph membership and compares properties independently of
how the writer groups expanded nodes.

The [pinned W3C ToRDF qualification](tests/w3c/SOURCE.md) runs all 468 cases
through the public reader with an offline context fixture loader, every
manifest option enabled. All 468 pass.

Full W3C suite qualification, compaction, flattening, and additional RDF conversion modes remain ahead.

## Whole documents in one canonical layout

With the feature `document-writer`, `DocumentWriter` writes a graph as JSON-LD
that people can read and compare: the same graph with the same prefixes always
gives the same text, and a small change to the graph is a small change to the
text.

```json
{
  "@context": {
    "ex": "http://example.com/shop#",
    "xsd": "http://www.w3.org/2001/XMLSchema#"
  },
  "@graph": [
    {
      "@id": "ex:order-7",
      "@type": "ex:Order",
      "ex:customer": { "@id": "ex:ada" },
      "ex:date": { "@value": "2026-05-01", "@type": "xsd:date" },
      "ex:item": {
        "@type": "ex:OrderItem",
        "ex:quantity": 2
      }
    }
  ]
}
```

It takes the subjects of an `OrderedGraph` of
[rdf-canonical-form](https://crates.io/crates/rdf-canonical-form), which puts
the statements in order and nests a blank node that is used once. The writer does
no I/O: it hands over its buffer after each subject, and the header at the end,
because the context has only the prefixes that the text uses.

- The members of a node are `@id`, `@type` and then the others by code point; in a
  literal `@value` comes first. One value stands alone, several are an array.
- An array of plain values, or an object with only keywords that have plain values
  or arrays of them, stays on one line of up to 120 characters. Every other array
  and object has a line for each member.
- Integers below 2^53 and Booleans are JSON values if they are spelt the canonical
  way. All other numbers are typed strings, and so is `rdf:JSON`, which keeps its
  text.
- Characters that nobody sees, such as a zero-width space, are written as codes:
  `"lo\u200Ban"`. So are those that turn the text around them. They are the
  [invisible characters](https://legra-ai.github.io/rdf-canonical-form/invisible/) of
  rdf-canonical-form. This holds for text, IRIs and names, and a reader gives the
  characters back. Tab, line feed and carriage return keep the short forms of JSON.
- A base direction is `@direction`. Read it with `RdfDirection::DirLangString`; many
  processors ignore it.
- JSON-LD has no empty prefix, so that becomes `ns`. A prefix that is also the
  scheme of an IRI in the graph gets a number: `geo` becomes `geo1` beside
  `geo:52.1,4.9`. `DocumentPrefixes::observe` finds these IRIs. If you know the prefixes
  only after you have read the graph, collect `IriSchemes` while you read.
- `DocumentError` refuses a triple term, which JSON-LD 1.1 cannot write, and
  nesting beyond `ReadLimits::MAX_DEPTH`. JSON has no comments, so those of the
  graph are left out.

`DocumentWriter::names` tells which IRIs of a statement need a prefix.
`DocumentWriter::uses` tells whether the text has a prefix.

Named graphs come after the default graph. The subjects between `begin_graph` and
`end_graph` are in one:

```json
{
  "@id": "ex:week-7",
  "@graph": [
    {
      "@id": "ex:order-7",
      "@type": "ex:Order"
    }
  ]
}
```

A graph without statements is an error, because a reader of JSON-LD makes
nothing of it.

## JSON as text

A formatter keeps the shape of a document, which the quads do not have. For such a
tool the feature `document-writer` also has the JSON itself:

- `JsonTokenReader` gives the tokens of a JSON text one by one, each with its place:
  names, strings and numbers as they are written, so `1.50` is not `1.5`, and `"\u00e9"`
  is not `"é"`. `JsonText::value` gives a name or string without its escapes. The reader
  checks JSON and not JSON-LD, so a name that an object has twice comes twice. It reads
  from its source only when a token needs more bytes. A document can have any length;
  `ReadLimits` bounds one token, the depth and the input window.
- `JsonLayout` writes such tokens with the line breaks of `DocumentWriter`, in the order
  they come. Strings and names stay as they are written. With
  `with_invisible_as_codes`, only the invisible characters in them become codes. In addition, `id` and `type` count as keywords here, because that is what
  most contexts call `@id` and `@type`.

```rust
use rdf_jsonld_codec::{DecodeError, JsonLayout, JsonTokenReader, ReadLimits};

async fn laid_out(json: &[u8]) -> Result<String, DecodeError> {
    let mut reader = JsonTokenReader::new(json, ReadLimits::default());
    let mut layout = JsonLayout::new();
    while let Some(placed) = reader.next_token().await? {
        layout.put(placed.token);
    }
    Ok(layout.take())
}
```

## As a format for any program

A loader or a validator that takes any `OntologyFormat` of `owl-structural-model`
needs no codec of its own. With the feature `format`, `JsonLdFormat` gives the
triples of the default graph of JSON-LD documents, and `RdfFormat` of
`owl-rdf-mapping` makes an ontology of them:

```toml
rdf-jsonld-codec = { version = "0.0", features = ["format"] }
```

This crate depends on no mapping to OWL. An error has its line, and the error of
this crate as its cause. One of the kind `Limit` is about a valid document that needs
more room, and one of the kind `Source` about the bytes that could not be read. A
context from elsewhere is never fetched; a document that refers to one is an error.

`PassedOver` says what is not in the triples: how many statements in named graphs,
how many [losses](#losses), and how many members that the context does not map, with
the line of the first loss and the first member. A named graph without statements is
not counted. JSON-LD processors round an integer that a double cannot hold, such as
9007199254740993; this format keeps its digits.

## Memory

`ReadLimits::with_memory_budget` sets the size of the reader's input window.
It changes speed and memory, never which quads are read or when one is
returned: a quad is returned as soon as its bytes have arrived, whatever the
size of the window.

```rust
use rdf_jsonld_codec::{MemoryBudget, MemoryBudgetError, ReadLimits};

fn for_files() -> Result<ReadLimits, MemoryBudgetError> {
    ReadLimits::default().with_memory_budget(MemoryBudget::new(16 * 1024))
}
```

`MemoryBudget` and `MemoryBudgetError` come from
[`memory-budget`](https://docs.rs/memory-budget/latest/memory_budget/reader/),
which the other codecs share. The default is 2 KiB and the minimum,
`ReadLimits::MINIMUM_MEMORY_BUDGET`, 512 bytes; less is refused. A larger
window starts at 2 KiB and doubles only while reads fill it.

Every read of a `tokio::fs::File` is a round trip to another thread, so there
a larger window pays. In memory it gains nothing. Time relative to the
default, and peak heap, on the 5.3 MB `@graph` document described below:

| Budget | Time, in memory | Time, `tokio::fs` | Peak heap, in memory | Peak heap, `tokio::fs` |
| ---: | ---: | ---: | ---: | ---: |
| 512 B | 1.00 | 1.58 | 13.1 KiB | 13.7 KiB |
| 1 KiB | 1.00 | 1.19 | 13.6 KiB | 14.7 KiB |
| 2 KiB (default) | 1.00 | 1.00 | 14.6 KiB | 16.7 KiB |
| 4 KiB | 1.00 | 0.90 | 16.6 KiB | 20.7 KiB |
| 8 KiB | 1.00 | 0.84 | 20.6 KiB | 28.7 KiB |
| 16 KiB | 1.00 | 0.81 | 28.6 KiB | 44.7 KiB |
| 64 KiB | 1.00 | 0.78 | 76.6 KiB | 140.7 KiB |

### Many documents

`JsonLdReader::into_buffers` takes the buffers out of a reader that has
finished, failed or stopped anywhere, and `JsonLdReader::with_buffers` or
`with_resolver_and_buffers` reads the next document in them:

```rust
use rdf_jsonld_codec::{DecodeError, JsonLdReader, ReadOptions, ReaderBuffers};

async fn count(documents: Vec<(Vec<u8>, ReadOptions)>) -> Result<usize, DecodeError> {
    let mut buffers = ReaderBuffers::new();
    let mut quads = 0;
    for (document, options) in documents {
        let mut reader = JsonLdReader::with_buffers(document.as_slice(), options, buffers)?;
        while reader.next_quad().await?.is_some() {
            quads += 1;
        }
        buffers = reader.into_buffers();
    }
    Ok(quads)
}
```

No state of a document passes to the next: its active context, base,
language, loaded remote contexts and blank nodes are dropped. The result of
processing a context is reused only for an identical context that uses no
base IRI and no other context document; the base of the new document
applies. Names and predicate IRIs are reused because they depend on their
text alone. The buffers retain at most the memory budget and about 80 KiB,
usually a few KiB.

Time relative to a new reader per document:

| Documents | Reused buffers | Reused, 8 KiB budget |
| --- | ---: | ---: |
| One statement, in memory | 0.52 | 0.52 |
| 0.5 to 3.5 KB with the same `@context`, in memory | 0.86 | 0.86 |
| 0.5 to 3.5 KB, each with its own `@context` and names, in memory | 0.97 | 0.97 |
| 0.5 to 3.5 KB files through `tokio::fs::File` | 0.90 | 0.85 |
| The same files, each read with `tokio::fs::read` | 0.61 | |

So read a small file whole and parse it from memory. A reader that is not
given buffers takes the same time and heap as in 0.0.4, the release before
this option. These are medians over eight hosted runners with five different
CPUs, nine rounds each.

### What the budget does not cover

The budget is not a cap on the reader's heap. These parts depend on the
document and come on top:

| Memory | Limit |
| --- | --- |
| A JSON token longer than the window, which grows to hold it | `with_max_value_bytes`, 1 MiB by default |
| The item being read | `with_max_item_bytes`, 16 MiB by default: its text and 16 bytes for each token, names too. A name or string that is too much is refused while it is being read |
| Its expansion, and the statements walked from it | the item, and `with_max_expanded_bytes` for the text that expansion adds, which [grows](#limits-that-grow) by default. Together with the item up to about 30 times what the item counts |
| All of that for one item, if you want a limit in bytes of memory | `with_max_item_memory_bytes`, which has no default |
| Active contexts in use, with those they nest in, the JSON of the last one, and the remembered results of contexts of terms and of other documents; besides them one other context | `with_max_context_bytes`, which [grows](#limits-that-grow) by default |
| Remote contexts loaded for the document | the `ContextLimits` of the resolver, which also has a cache of its own |
| Member names, vocabulary expansions and predicate IRIs seen | 1024 entries, and 1 MiB of names, in each of three tables, fixed |
| Stack for nodes, lists and contexts that nest deeper than the thread's stack | `with_max_depth`; see below |
| Stack for terms of a context that are each defined with the next | 256 terms, fixed: `ReadLimits::MAX_TERM_CHAIN` |

The source has its own memory: `tokio::fs::File` buffers as much as the
reader asks for.

### Limits that grow

A small document that takes much memory is an attack. A large one may need memory
in proportion. So the default of `with_max_context_bytes` and of
`with_max_expanded_bytes` is not a number: it is 16 MiB, and 32 bytes for each
byte read so far. Bytes of contexts from a `ContextResolver` or
`ReadOptions::expand_context` count like those of the document. Bytes beyond
`with_max_item_bytes` do not count: only one item is held, and a long stream must
not raise the limits without end. With all defaults, neither limit exceeds
528 MiB. A limit that a program sets is exactly what it says.

`with_max_context_terms` has no default: the memory limit bounds the number of
terms, and the next one the time that they take.

A term can be defined with another, and that with a third. Such a chain has at
most 256 terms (`ReadLimits::MAX_TERM_CHAIN`), also where it goes on in the context
of a term. Chains in real contexts have two or three.

### Memory of one item

`with_max_item_bytes` limits the size of an item, not the memory that it takes.
An item of many small values takes the most for its size: each value has a place
in the parsed item and in the expanded one, and a string can get a language and a
direction from its context. So an item takes up to about 30 times what it counts
towards that limit; most take 2 to 15 times as much.

`with_max_item_memory_bytes` limits the memory of one item. All that it takes
counts before it is taken, also the second place of a list while it grows. An item
that needs more gets `ResourceLimit::ItemMemory`, before any of its statements.
There is no such limit by default. The count does not depend on how the input
arrives, nor on documents that were read before. A JSON literal in the form of
RFC 8785 counts up to about three times what it takes while it is written.

The nodes of a top-level `@graph` may take a quarter of this limit while they wait
for the end of the array. A larger array streams, and then no member may follow it:
a `@context` or `@id` after it is refused with `DecodeError::StreamingOrder` and its
position. The statements before that error were made without that member, so do not
keep them. Put `@context` first and `@graph` last, or set a higher limit.

While such an array begins to stream, the reader can hold up to 2¼ times this limit:
the nodes that waited, the node read last, and the one being expanded. The reader
also remembers the JSON of the context that it processed last, for the next item may
repeat it. That can take up to this limit once more, but it counts towards
`with_max_context_bytes`, and is not remembered when it does not fit there. An item
that repeats such a context then has it processed again.

### Time for contexts

A term can have a context of its own, which applies wherever a node uses the
term. A node can also name a large context by its address. The reader remembers
the results, so applying such a context again where it applied before takes next
to no time. But the result depends on the context around it, and each node can
have another one. Then a document can ask for the work of a large context with
some 30 bytes.

`with_max_context_steps` limits that work for the whole document. Defining a term
is a step, and so is every 256 bytes of its text, each time that a context is
processed. A step takes up to a microsecond. The default is 1,048,576 steps, and
2 for each byte of the document and of the contexts loaded for it. So the worst
document takes about a second, and one more for each MB.

In a stream, each item has the steps for its own bytes, and what is left of the
first million. Items that take fewer steps fill that million up again, but not
beyond it. A stream can so have any length, and one item in it cannot spend what
others saved for hours. A limit that a program sets is a number of steps for the
whole document, however long it is.

What 5,000 nodes take of the default, with a context of 3,000 terms like that of
schema.org or one of 40 types that have contexts themselves:

| Each node has | Steps for each byte | Part of the limit |
| --- | ---: | ---: |
| a context of 1 or 10 terms of its own | 0.04 to 0.05 | 1 to 2 % |
| the address of the large context, also in the nodes inside it | 0.01 | 1 % |
| that address and a term of its own | 0.02 | 1 % |
| a type with a context, flat or 5 deep | 0.01 | 1 % |
| the same, and before that a term of its own | 0.40 to 0.46 | 12 to 20 % |
| a term of its own, and after that the large context | 17.7 | refused |

The last one processes 3,000 terms for each node of 150 bytes. Name the large
context first, as documents do, or set a higher limit for a source that you
trust.

### Long names

Expansion joins the names of a document to a `@vocab`, a prefix or a base IRI,
so a long one becomes a part of every name that uses it. The reader holds the
expansion of one item at a time. `with_max_expanded_bytes` limits the text that
expansion adds to it, and a document that needs more gets
`ResourceLimit::ExpandedBytes`. Only what is added counts, so a large literal is
no problem.

Text that is the same in several places is held once: the IRI of a term, a
language, a datatype, the key of a map with `@container`, and a member name that
nodes repeat. This is the peak memory of documents of 0.5 MB, in which 400 values
or names use one text of 500 KB:

| The long text is | Peak memory | Result |
| --- | ---: | --- |
| a `@language`, a datatype, the IRI of a term, or the key of a map | 7 MiB | read |
| a `@vocab` or prefix, with one name in 400 nodes | 6 MiB | read |
| a `@vocab`, prefix or `@base`, with 400 different names in one item | 39 MiB | refused at 31 MiB |

`with_max_resolved_iri_bytes` limits each single IRI that is longer than what the
document has in its place, because a term, a prefix, `@vocab` or a base adds to
it. A longer one gets `ResourceLimit::ResolvedIri`. An IRI that is written in full
has only the limit of a value. When the base itself is longer than the setting,
a relative reference gets `ResourceLimit::BaseIri`. By default there is no such
limit.

Ordinary documents stay far below the limit. Expansion adds 0.5 MiB to the
vocabulary of schema.org, a file of 1.5 MB, and 19 MiB to an item with 720,000
short references to a namespace of 30 bytes.

### Deep nesting

Expansion and context processing call themselves for each level of the
document. When 128 KiB of the thread's stack are left, the stack goes on in
4 MiB segments on the heap, which are released as the calls return. What
copies, compares, writes and drops values needs no such segments.

Measured at 10,000 levels on an Apple Silicon laptop, optimized, with the
memory of the whole process, which is 1.5 MiB before it reads:

| Each level is | Time | Peak memory |
| --- | ---: | ---: |
| an array in an array, or in an `@json` value | 1 ms | 8 MiB |
| a context in a term of the context before it | 5 ms | 21 MiB |
| a `@list` in a `@list` | 5 ms | 28 MiB |
| a node object in a property of the one before it | 8 ms | 100 MiB |

The stack is about 5 KiB of that for each nested node object. A build without
optimization takes about three times as much stack.

This stack is not part of the item limit: only the depth limit bounds it. A
chain of remote contexts continues the nesting from one document into the
next, so for contexts the bound is the depth limit times
`with_max_remote_context_depth`.

A context shares with the one around it whatever it does not change, so the
memory for contexts grows with the text of the document, not with that text
times its depth. These documents have a context in every node, and each node
uses a term of its own context:

| Document | Size | Peak memory |
| --- | ---: | ---: |
| 2,048 levels, 1 term in each context | 0.10 MB | 13 MiB |
| 2,048 levels, 10 terms in each | 0.52 MB | 23 MiB |
| 512 levels, 50 terms in each | 0.60 MB | 18 MiB |

A relative `@vocab` or `@base`, and a term whose IRI starts with that of
another one, can still make the text itself longer at each level. The limit
`with_max_context_bytes` counts it, with about 256 bytes for each term that a
context defines or changes. A document that needs more gets
`ResourceLimit::ContextBytes`. The whole schema.org context counts as 0.9 MiB,
that of ActivityStreams as 45 KiB.

The default limit is in proportion to the document. Contexts whose `@vocab`
adds 1,000 bytes to the one around it need the square of that, and are refused:

| Levels | Size | Peak heap |
| --- | ---: | ---: |
| 250 | 0.26 MB | 25 MiB |
| 1,000 | 1.04 MB | 49 MiB |
| 4,000 | 4.14 MB | 148 MiB |

One context of 200,000 terms, 2.5 MB, takes 79 MiB and is read.

This limit is about contexts. What is read with them has
[a limit of its own](#long-names).

Time grows with the size of a document, not with its depth, with one
exception. JSON-LD validates all contexts inside a term's context when the term
is used. So a document that nests contexts and also uses every one of them takes
time with the square of the depth: 50 ms for 1,000 levels. That counts as
[steps](#time-for-contexts), of which a small document has too few for the
greatest depth.

## Performance

`cargo bench --bench codec` compares the native reader and writer with the
other Rust JSON-LD crates, all comparison-only dev-dependencies: oxjsonld
0.2.8, json-ld 0.23.0 and sophia_jsonld 0.10.0. The input is generated
person records (11 quads each, 20,000 records). Every engine runs on one
Tokio current-thread runtime; each time is the best of several runs. A reader that
has a streaming mode, which relies on the order of the members, runs in both
modes, and is compared with those in the same mode. Peak heap is measured above
the input and decoded quads, with a counting allocator.

| Workload | Engine | Time | Peak heap |
| --- | --- | ---: | ---: |
| `@context` + `@graph`, 5.3 MB, streaming mode | native | 216 ms | 14.5 KiB |
| | oxjsonld | 242 ms | 15.4 KiB |
| | sophia_jsonld | 1,016 ms | 359 MiB |
| | json-ld | 1,289 ms | 288 MiB |
| Array of nodes, each with its own `@context`, 9.3 MB, general mode | native | 261 ms | 15.1 KiB |
| | oxjsonld | 510 ms | 27.9 KiB |
| | sophia_jsonld | 1,470 ms | 494 MiB |
| | json-ld | 1,796 ms | 380 MiB |
| Writer, 220,000 quads | native | 22 ms | 0.3 KiB |
| | oxjsonld | 164 ms | 1.0 KiB |
| | sophia_jsonld | 602 ms | 255 MiB |

Times are the medians of three competitor-watch runs on a hosted
`ubuntu-latest` runner; KiB peaks come from the same counting allocator on
an Apple Silicon laptop. json-ld 0.23.0 has no writer row: converting even a single quad to an
expanded document through its `DeserializeLinkedData` implementation does
not terminate. Other JSON-LD crates on crates.io were surveyed and left out:
the rdf.rs `rdf-reader-jsonld` and `rdf-writer-jsonld` wrap oxjsonld and
sophia_jsonld, and `affinidi-rdf-encoding` implements a Verifiable
Credential subset that reads no top-level `@graph`. The weekly
[competitor watch](.github/workflows/competitor-watch.yml) reruns the
comparison with each competitor's latest release and opens an issue when
one wins.

## Standards and conformance targets

Support [JSON-LD 1.1 syntax](https://www.w3.org/TR/json-ld11/), its [Processing Algorithms and API](https://www.w3.org/TR/json-ld11-api/) including expansion, compaction, flattening and conversion to and from RDF, and [JSON-LD 1.2](https://www.w3.org/TR/json-ld12/) with its applicable processing and RDF conversion specifications. Remote context loading is caller controlled.

The shared RDF stack targets full [RDF 1.1](https://www.w3.org/TR/rdf11-concepts/) and
[RDF 1.2](https://www.w3.org/TR/rdf12-concepts/) support. Each RDF codec will
track applicable syntax, processing and round-trip evidence separately by
revision. Use pinned specification snapshots and official test suites, and
record draft revisions and unsupported cases explicitly. OWL codecs and
validators follow their OWL 2 specifications. The mapper owns conversion
between OWL structural values and RDF graphs.

These are implementation targets. Conformance will be reported with test evidence.

## Related projects

- [rdf-line-codec](https://github.com/legra-ai/rdf-line-codec)
- [rdf-turtle-codec](https://github.com/legra-ai/rdf-turtle-codec)
- [rdf-xml-codec](https://github.com/legra-ai/rdf-xml-codec)
- [rdf-rdfa-codec](https://github.com/legra-ai/rdf-rdfa-codec)
- [owl-functional-codec](https://github.com/legra-ai/owl-functional-codec)
- [owl-xml-codec](https://github.com/legra-ai/owl-xml-codec)
- [owl-manchester-codec](https://github.com/legra-ai/owl-manchester-codec)
- [owl-rdf-mapping](https://github.com/legra-ai/owl-rdf-mapping)
- [owl-profile-validator](https://github.com/legra-ai/owl-profile-validator)

See the [OWL ecosystem map](https://github.com/legra-ai/owl-structural-model/blob/main/ECOSYSTEM.md).
