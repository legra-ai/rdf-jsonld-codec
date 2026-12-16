# Async JSON-LD remote context boundary

The public codec uses the Tokio parser in [oxjsonld 0.2.8](https://docs.rs/oxjsonld/0.2.8/oxjsonld/struct.TokioAsyncReaderJsonLdParser.html).
Its slice and blocking parsers expose a synchronous document callback. The
Tokio parser has no loader setter. The same boundary appears in
[Oxigraph revision 8ee0d5f](https://github.com/oxigraph/oxigraph/blob/8ee0d5fe4fb3437290222a558c31b70b5fe49f30/lib/oxjsonld/src/to_rdf.rs#L517).
The Tokio path awaits a JSON event, then expands it synchronously. A cold
remote context load occurs during that expansion. The
[upstream loader](https://github.com/oxigraph/oxigraph/blob/8ee0d5fe4fb3437290222a558c31b70b5fe49f30/lib/oxjsonld/src/context.rs#L1366)
holds its cache mutex while invoking the callback and parsing the returned
document. Adding a Tokio setter for that callback would still make the
expansion step wait synchronously on remote I/O.

The cache keeps decoded contexts by request URL. The active recursion
threshold of eight applies to nesting, and sequential documents can each
create a cache entry. The independent control processes 32 different
contexts at depth one and then reuses the first without a loader call.
Remote response bytes and retained cache allocations bypass the codec's
main-document byte budget.

## Published backend controls

The blocking reader is used only in offline tests. A fixed in-memory
allowlist supplies the unchanged context fixture bytes from the same pinned
ToRDF revision as the production Tokio qualification. The control covers
the 16 remote-context outcomes and three scoped errors involving remote
contexts or imports. Seventeen cases match the expected graph or error.
`ter02` and `ter03` still report `context overflow` where the fixtures
expect `recursive context inclusion`, including when the test explicitly
selects JSON-LD 1.0. A separate redirect control verifies that a nested
context URL resolves against the final document URL returned by the loader.
The production Tokio qualification has the same outcomes as before.

## Continuation contract

An async engine interface can suspend expansion on a cache miss and return
the resolved request IRI, request profile, and an opaque continuation to
its caller. The caller can supply a bounded async response with its final
document IRI or a typed load failure. Resuming applies the context to the
suspended operation before the engine consumes the next JSON event. This
keeps the loading decision and transport with the caller and preserves the
relative base for nested contexts and imports.

The continuation must retain the in-progress context-processing state,
including scoped definitions and import rules. An ordinary retry of the
event can duplicate mutations or results unless the engine makes the
event transactional. The cache must be released before requesting I/O,
with response and cache changes committed only upon successful resumption.
A parser should also preserve the distinction between a refused load,
malformed context, recursion error, exhausted resource budget, and
cancellation.

A cold request needs a separate limit on response bytes before parsing,
and the reader needs aggregate limits for requests and retained decoded
cache state. These limits are independent of recursion depth and the main
input and output budgets. Polling for the next quad should advance at most
one loader request at a time, with cancellation dropping the pending
request. A controlled-loader acceptance test can suspend the response on a
Tokio channel, check that the main source and loader make no extra progress,
then release the response and compare the emitted quad. The pinned controls
provide redirect, scoped context, import, and recursive-error cases for an
eventual async integration.
