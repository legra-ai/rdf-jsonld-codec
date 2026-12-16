# Async JSON-LD remote context loading

`JsonLdReader::with_resolver` loads remote contexts through a caller's
`DocumentLoader`. The loader is an async trait: it receives a
`DocumentRequest` with the absolute request IRI and the requested profile,
and returns a `RemoteDocument` with the final IRI after redirects and a
streamed `AsyncRead` body. Relative context references in that body resolve
against the final IRI. A loader can refuse any request with a `LoadRefusal`.
No network loader ships with the codec.

## Execution model

The expansion engine in [oxjsonld 0.2.8](https://docs.rs/oxjsonld/0.2.8/oxjsonld/)
loads contexts only through a synchronous callback, and its Tokio parser
exposes no loader at all. A reader with a resolver therefore runs the
engine's reader variant on Tokio's blocking pool. The engine and the async
reader meet at two one-slot channels. Each input chunk, each context
request, and each result is a demand that the pending `next_quad` call
serves. The async side reads the main source, awaits the loader, and
enforces the budgets. No async worker thread blocks, and neither the source
nor the loader advances without a pending call. At most one context request
is in flight per reader. Dropping `next_quad` drops the loader future, and
the next call returns `Interrupted`, as for an interrupted source read.
Dropping the reader closes the channels, and the engine thread then stops.

A reader built with `JsonLdReader::new` keeps the engine's Tokio parser on
the calling task and refuses remote contexts with `DecodeError::RemoteContext`.

## Budgets

`ContextLimits` bounds one document. `max_context_bytes` caps each response
body. Reading stops one byte past the cap and reports
`ContextLoadError::TooLarge`. `max_loads_per_document` caps the context
requests one document can issue, including shared cache hits, and reports
`ContextLoadError::LoadLimit`. The engine keeps each distinct context for
the rest of the document, so its retained context source is bounded by the
product of the two limits. The engine also limits nesting to eight active
remote contexts and reports `context overflow`.

`ContextCacheLimits` bounds the cache shared by clones of one
`ContextResolver`. It holds accepted response bodies keyed by request IRI
and evicts the least recently used entry to stay within its entry count
and accounted bytes, which are the body plus the request and final IRIs.
A response larger than the byte limit is used but not cached. The cache
lock is never held across an await.

## Errors

A loader refusal, an I/O failure while reading a body, an oversized body,
an exhausted load budget, and an invalid request IRI are distinct
`ContextLoadError` values inside `DecodeError::ContextLoad`, together with
the request IRI. A body that is not a JSON object with an `@context` entry
keeps its JSON-LD error code in `DecodeError::Syntax`.

## Pinned evidence

The ToRDF qualification runs every pinned case through the public reader
with an offline fixture loader. It serves 21 byte-pinned context documents
from the same W3C revision and refuses every other IRI. All 16 cases that
the loader-less reader reported as unsupported remote contexts now pass,
as do `tc034`, `tso05`, and `tso06`, whose scoped contexts are remote.
`ter04` passes through a refused `tag:` IRI.

`ter02` and `ter03` still report `context overflow` where the fixtures
expect `recursive context inclusion`, also with JSON-LD 1.0 explicitly
selected. They are JSON-LD 1.0 specification cases. JSON-LD 1.1
Context Processing (step 5.2.2) only skips an already active remote
context while validating a scoped context, and otherwise reports
`context overflow` once the processor's limit is reached (step 5.2.3).
The engine applies the 1.1 rule in both processing modes and offers no
setting for the 1.0 error.

The separate `context_loader` tests cover redirect-relative resolution,
shared cache reuse and its limits, both per-document budgets, typed
refusal and malformed-context errors, a load suspended on a semaphore while
the main source makes no progress, and cancellation during a load.
