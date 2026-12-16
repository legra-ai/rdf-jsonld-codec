# Async JSON-LD remote context loading

`JsonLdReader::with_resolver` loads remote contexts through a caller's
`DocumentLoader`. The loader is an async trait: it receives a
`DocumentRequest` with the absolute request IRI and the requested profile,
and returns a `RemoteDocument` with the final IRI after redirects and a
streamed `AsyncRead` body. Relative context references in that body resolve
against the final IRI. A loader can refuse any request with a `LoadRefusal`.
No network loader ships with the codec.

## Execution model

The reader is a single Tokio pull API. Expansion runs on the calling task:
there is no blocking pool, no worker thread and no synchronous twin. Context
processing is pure over the remote documents loaded so far. When it meets a
remote context that the document has not loaded yet, the current unit of
work stops, the pending `next_quad` call awaits the loader, and the unit is
expanded again from its retained input. A unit is one context, one
top-level array element, one member of a streamed top-level `@graph`, or a
whole top-level object. Expansion has no side effects, so the retry is
exact. Blank node labels are issued only while statements are produced,
after expansion succeeds.

Neither the source nor the loader advances without a pending call, and at
most one context request is in flight per reader. Dropping `next_quad`
drops the loader future, and the next call returns `Interrupted`, as for an
interrupted source read. A reader built with `JsonLdReader::new` refuses
remote contexts with `DecodeError::RemoteContext`.

## Budgets

`ContextLimits` bounds one document. `max_context_bytes` caps each response
body. Reading stops one byte past the cap and reports
`ContextLoadError::TooLarge`. `max_loads_per_document` caps the context
requests one document can issue, including shared cache hits, and reports
`ContextLoadError::LoadLimit`. Each distinct context IRI is requested once
per document and its parsed body is kept for the rest of the document, so
retained context source is bounded by the product of the two limits.
`ReadLimits::max_remote_context_depth` bounds the chain of remote contexts
being processed; beyond it the reader reports `context overflow`.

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
keeps its JSON-LD error code (`invalid remote context`) in
`DecodeError::Syntax`. A body that is not JSON reports
`loading remote context failed`.

## Pinned evidence

The ToRDF qualification runs every pinned case through the public reader
with an offline fixture loader. It serves 22 byte-pinned context documents
from the same W3C revision, including the `expandContext` document of
`te077`, and refuses every other IRI. The run checks the exact set of
requested IRIs. `ter04` passes through a refused `tag:` IRI.

`ter02` and `ter03` are JSON-LD 1.0 specification cases. In JSON-LD 1.0
mode a remote context that is already being processed reports
`recursive context inclusion`. JSON-LD 1.1 Context Processing instead
reports `context overflow` at the processor's limit (step 5.2.3) and skips
an active context only while validating a scoped context (step 5.2.2).

The separate `context_loader` tests cover redirect-relative resolution,
shared cache reuse and its limits, both per-document budgets, typed
refusal and malformed-context errors, a load suspended on a semaphore while
the main source makes no progress, and cancellation during a load.
