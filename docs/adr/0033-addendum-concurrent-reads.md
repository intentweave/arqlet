# ADR 0033, addendum: concurrent reads in one session (#353)

Date: 2026-12-01.
Status: proposed; the reads of one session at once, the budget and the cancel of a call are built, provisional (#353). Several views on one source is #366 (ADR 0033, `0033-shared-source-many-views.md` on branch `adr-0033`), not built here. Builds on
[ADR 0019](0019-engine-interface.md), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (primary and replicas),
[ADR 0024](0024-concurrent-sessions-in-a-backend.md), [ADR 0030](0030-native-node-adapter.md) (sessions parallel between
them, serial within one: section 6 is amended here) and [ADR 0032](0032-partial-graph-sessions.md).

## Context

A server holds graphs for many clients and runs operations on them at the same time. Today (ADR 0030, section 6):

- different sessions run in parallel on libuv's pool;
- one session runs one call at a time (a `Mutex` per session in `SharedSessionStore`, and a queue in the `@arqlet/node`
  loader), so N clients looking at the same source either queue behind each other (a slow read holds up the fast ones) or
  need N sessions, N times the memory (about 0.5 KB per node: 516 MB at 1M nodes, `benchmarks/results/memory-1m-20261128.md`).

Most calls of a viewing client are reads: `query`, `neighbourhood`, `details`, `find`. They change nothing in the session.
What they share with each other is the session's state: the snapshot (view graph, boxes, routes, source graph in an `Arc`), the
content (property columns) and the query store (`QueryCache`: the index of the source graph, the tree, the view's structure, the
row maps, the property indexes, the kept `ViewData`). Those were reachable only through `&mut EngineSession` because a read
could fill a cache.

## Decision

### 1. Reads of one session run at once (built)

The session's state is not copied or versioned per read. It is the **revision the lock admits**: `SharedSessionStore` holds each
session in an `RwLock` (it was a `Mutex`).

- A **write** (every call that is not one of the four reads, and a read that finds something missing, below) takes the write
  lock: one at a time, as before. It makes the next revision in place; the lock is the publication.
- A **read** first takes the read lock and runs `EngineSession::run_shared(&self)`: any number run together, none runs
  while a write holds the session, and a writer waits for the reads that hold it. Every read therefore answers against one
  revision (the one current when it was admitted), never a half-changed state, and the answers are the bytes of the
  exclusive way, for any number of readers. (A read does not name the revision in its answer: that would change the bytes
  of every answer. The order of calls is the host's: see 3.)
- **Caches are filled by the exclusive way only.** `run_shared` builds nothing. If the query store lacks what the read
  needs (the index, the tree, the view's structure, the row maps, the property index of a `find` key or of a query's key) or
  the session loads properties on demand (a demand answer), a layout is pending, or the request is large or asks for
  timings, `run_shared` answers `None` and the call goes the exclusive way, which builds it as before (`QueryCache::reads`,
  `key_order`, `query_cached`); the readers after it find it. So a cache is built by one thread, under the write lock, and
  the result does not depend on which reader got there first. There is no `OnceLock` or per-cache `Mutex` to reason about:
  the one cache with interior mutability, the kept `ViewData` of a view (`reads::Reads::view_data`), is a `Mutex<Option<Arc>>`
  whose content is a pure function of the revision, so whichever reader makes it makes the same value. Readers that arrive together at a revision whose `ViewData` is not made yet wait for one another while it is made (the mutex is held during the build, O(the view)): a cost once per revision, accepted; `ViewData` is part of the session's weight (`QueryCache::heap_bytes`), and a shared read weighs the session again afterwards (`with_session_shared`), so the byte limit sees what a read built.
- A write that keeps the query store (`patch`, `payload`, `change`, `diff`: ADR 0021, #314, #318) carries it over, so a read
  after it finds the store warm; one that drops it makes the next read rebuild it exclusively.
- The core crates do not change in kind: still synchronous and pure, no thread, atomic or lock inside them. The few
  atomics (`QueryCache::shared_reads`, `WeightRest`) and the `RwLock` are in `crates/runtime`. WASM stays one thread:
  `SessionStore` and the engine in a worker are unchanged and answer as before (`run_shared` is never called there).
- **Order.** The lock does not order calls. The `@arqlet/node` loader does: a read waits for the last call that is not a
  read, and any other call waits for the reads before it, so a host sees its calls take effect in the order it sent them
  and reads between two writes overlap. A host that calls `SharedSessionStore` directly orders its calls itself.
- **Fairness.** `std::sync::RwLock` does not promise that a waiting writer goes before later readers (the platform decides:
  on Linux's default implementation a stream of readers can delay a writer). The loader makes that harmless for `@arqlet/node`
  (a write is sent only after the reads before it finished and later reads are held back until it has). A native server
  with its own scheduler should do the same. Not measured further.
- **Threads.** Two reads in flight need two threads of libuv's pool (`UV_THREADPOOL_SIZE`, default 4, shared with other
  sessions and with layouts). Reads of the same session no longer queue in the engine; they queue for a pool thread.

What is not shared yet: a read that must build its structure (the first after an import or a change), `trace`, `peek`,
`digest`, `scene`, `columns` and `overview` take the exclusive way. `trace` and `peek` could follow the same pattern with
their own `_shared` entry points; not needed for the measured need.

### 2. Measured effect

`benchmarks/results/concurrent-reads-20261201.md`: throughput and latency of 1, 4 and 8 callers on one session at 200k nodes
(and 1M where it fits), with and without one slow call beside them, against the exclusive way. See there for the machine,
revision and load; the machine was loaded.

### 3. The seam for one source and several views (#366; not built here)

The shared read entry points take the parts explicitly: `neighbourhood_shared(snapshot, v, &QueryCache)`,
`details_shared(snapshot, v, &Content, &QueryCache)`, `find_shared(..)`, `query_shared(snapshot, Some(&Content), &QueryCache, v)`.
The source side (the source graph `Arc` inside the snapshot, the `Content`, and the `QueryCache` with its index, tree, row maps,
property indexes and kept `ViewData`) is read through `&`, never through the session; the view side (`Snapshot` boxes, routes,
options, collapsed ids) is what the read maps onto. #366 can therefore hand several views the same `Arc`ed source parts and call
the same functions; what it must add is the ownership (an `Arc<SourceReads>` instead of a `QueryCache` owned by one session,
built and extended by one writer per revision) and the copy on write at a `patch`. Nothing here assumes one view per source,
except that the cache is still owned by the session and `ViewData` is kept per cache (it describes one view: a second view on the
same source needs its own, keyed by the view).

### 4. Budget and cancel per call (built)

**Budget.** `neighbourhood`, `details` and `find` take `maxSteps` and `overBudget` (`"error"`, the default, or `"answer"`), as
`query` does (`arqlet_runtime::guard::ReadBudget`, `Steps`). A step is deterministic: for `neighbourhood` the edge ends of a level
(`arqlet_view::neighbourhood_bounded` and its twin over the kept edge rows, `Reads::neighbourhood`: a level that would take the
count over the budget is not expanded, so the answer is the whole neighbourhood within the hops that fit); for `details` a node
below the node asked for and an edge a drawn line is checked for; for `find` a node looked at, in the graph's order (a budgeted
`find` by key does not use the property index, whose order depends on whether a session built it). Over the budget the call fails
with `<Op> stopped after N steps (the work budget is M)`, or with `"answer"` it answers what the budget allowed and `truncated:
true` (`false` when it was enough; the field is absent without `overBudget`). The same budget gives the same answer from the
kept structures, the whole-graph path, a fresh session and a shared read (twin tests). `trace` has no budget (its walk is not
bounded by `trace_along`; not cheap to add). `truncated` is an optional field of the three typed answers (and their generated
TypeScript types).

**Cancel.** The cancel flag of a call is installed per thread with `guard::scope` / `guard::run_cancellable`; the native adapter
(`CancelToken`, set from JavaScript) installs it around `SharedSessionStore::run` for a read. A read asks `guard::stopped()`
between levels of a walk, every 1024 steps of `Steps::spend` (a scan, a walk below a node, a line's edges) and every 1024 steps of
the query executor (`arqlet_query::Limits::stop`, a plain function pointer, so the crate takes no host API). A stopped read fails;
the call answers `{ok: false, cancelled: true, error: "cancelled"}` whatever the read made of it. A flag that is set before the
call starts answers at once. The session is as it was: a read changes nothing, and a layout a read had to make first is undone as
for any refused read. `@arqlet/node` and `createSession` take an `AbortSignal` (`signal`): a call whose signal is aborted before
it is sent, or while it still waits behind an earlier write, is not run (the answer comes at once); a native read in flight stops
at its next check; a read that finishes first answers for real in `@arqlet/node` (and is reported as cancelled by `createSession`,
for which an aborted signal always means a dropped answer). In WASM on the calling thread nothing can be interrupted: the call
runs to its end and cancel means dropping the answer; a worker or a backend likewise drops the answer (a backend's time limit
bounds the call there). Cost of the check: `benchmarks/results/cancel-overhead-20261201.md`.

## Consequences

- N clients on one view cost one session; their reads scale with pool threads up to the machine's cores (measured in 2).
- A write waits for the running reads (a long read delays a patch). With budgets (4) that wait is bounded.
- ADR 0030 section 6 holds for everything but the four reads: "serial within one" becomes "serial for writes, concurrent for
  these reads".
