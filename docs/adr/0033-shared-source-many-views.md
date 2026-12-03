# ADR 0033: Shared source, many views: view descriptors, content addresses and leases

Date: 2026-12-01.
Status: proposed. Provisional; nothing here is built yet. Builds on [ADR 0031](0031-in-memory-graph-for-views.md) (the
session as a cache per source), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (primary store, change stream,
S2 recovery), [ADR 0024](0024-concurrent-sessions-in-a-backend.md) (concurrent sessions, admission by `estimate`),
[ADR 0030](0030-native-node-adapter.md) (native sessions on the libuv pool) and [ADR 0032](0032-partial-graph-sessions.md)
(rules for incomplete graphs).

Related issues: #353 (budgets, cancel, concurrent reads), #279 (sources stuck to pods; example only), #250/#308 (session
recovery), #151 (compact bookmarks), #354/#365 (`revisionKey`), #349/#350 (whole graph kept, import without layout).

## Context

A backend that serves many clients often keeps no per-client state: every HTTP request stands on its own, and any
request may reach any process. Several clients look at the **same data set** at the same time, each with **its own view**
(which containers are open, filters, direction, level of detail, positions a user pinned).

Today a session bundles both: it holds the source graph (with its indexes and content) and one view of it (collapsed and
revealed containers, options, the drawing). So:

- N clients on one data set need N sessions and N copies of the graph, its indexes and its content.
- A session runs one call at a time, so clients on one session queue behind each other, and one slow call holds up the
  rest.
- A stateless server cannot tell which session belongs to which consumer. Session recovery (#250) covers a server that
  forgets a session, but it needs the client to keep a journal and a session key.

The model already separates the canonical graph, the view projection and the scene as types; only the session joins
them.

## Decision

### 1. Two kinds of state: a shared source and light views

- **Source:** one per data set and revision. It holds the graph (the whole graph, #349), its read structures (id table,
  CSR rows, tree), the content columns and the property indexes. Each revision is immutable once published and shared by
  reference. Reads run in parallel against one revision (MVCC); writes (`patch`, `payload`, `change`, `diff`) are
  serialized and publish the next revision. This is #353 part B.
- **View:** many per source. A view holds only its own state (the descriptor below) and what it derived from it: the
  projection and the drawing, kept as a cache. It holds no copy of the graph.

Reads that do not depend on a view (`query`, traversals, `details` without geometry, `find` without `shownAs`) go to the
source directly. Reads and edits that depend on a view go to a view.

### 2. The view descriptor is the truth

A **view descriptor** is a canonical, deterministic description of a view:

- the source id and the source revision it was made for,
- the options that differ from the defaults (level of detail, direction, communities, filters, routing, ...),
- the sets that differ from what the options give: containers opened, closed, revealed in part; a selection,
- optional user state: pinned positions, measured node sizes (`measure`, `node_rows`).

It is canonical (keys and id sets sorted, defaults omitted), so equal views give equal bytes and an equal hash. It is the
form a bookmark (#151) already has in part; this ADR makes it complete for everything a view keeps.

The client (or the host's own database, or a URL) holds the descriptor. Given the source revision and the descriptor,
the engine answers the same on any process and platform (the determinism the project already enforces). A server
therefore needs no per-client state to be correct.

### 3. Content address and transport

- A descriptor has a **content address**: a portable 64-bit hash of its canonical bytes (computed in `u64`, the same on
  all platforms, like the digests of the project), named `viewKey`.
- A request may carry the `viewKey` alone. A server that holds the view answers from it; one that does not answers
  "unknown view" and the client sends the full descriptor once. This is the pattern of `revisionKey` (#365).
- Most descriptors are small (hundreds of bytes to a few KB: only deviations from the defaults). Large ones (thousands of
  opened containers, many pinned positions) go in the request body. HTTP `QUERY` fits a safe, idempotent read with a body
  that caches by its body; hosts should accept the same request as `POST`, since proxies and CDNs support `QUERY`
  unevenly. Arqlet defines the JSON of the descriptor and the answer, not the HTTP method.

### 4. Server-side views are a cache with a lease

- A server keeps views it built, keyed by (source revision, `viewKey`), and may also hand out a **lease token** for a
  view a client keeps changing. A lease has a time to live, is extended on use, and is evicted by bytes (admission by
  `estimate`, ADR 0024).
- Losing a view is never an error a client must handle beyond "unknown view": it sends the descriptor and the server
  builds the view again. This replaces the client-side journal of #250 for hosts that keep the descriptor; #250 stays for
  hosts that do not.
- A view edit (open a container, change direction) answers the new descriptor and its `viewKey`, so the client always
  holds the truth, and the server may keep the edited view under the new key (the incremental layout from the previous
  drawing is kept where the cache still has it).

### 5. A new source revision

- When the source moves to revision N+1, a cached view on N is **stale**, never silently answered as N+1. On the next
  request it either catches up (the patch from N to N+1 applied to its projection and drawing, as `diff`/`patch` do
  today) or is built again from its descriptor on N+1. The answer names the revision it is for.
- A descriptor names the revision it was made for; asking a view of revision N on a source that has dropped N answers
  "stale" with the current revision, and the client decides (update the descriptor, or ask the host for N).

### 6. Routing is the operator's choice; correctness never depends on it

- Because answers depend only on (source revision, descriptor), any process can answer any request. Without affinity,
  each process loads a source when it is first asked for it (warm start from a stored snapshot, #305/#279) and holds what
  its memory budget admits. That is correct, it costs memory and a cold start per process.
- With affinity (routing by data set id in an ingress, a service mesh or a load balancer) the caches hit more often. That
  is an optimization the operator chooses; `examples/graph-store` (#279) shows one way and is not a requirement.
- Arqlet provides the building blocks: deterministic answers, `estimate` for admission, stored snapshots for warm start,
  `revisionKey` and `viewKey` as cache keys.

## Consequences

- Memory is spent once per source and revision, plus a small amount per view; N clients on one data set no longer mean N
  graphs.
- Reads on one source run in parallel; one slow read does not hold up the others (with #353 part D, budgets and cancel,
  it can also be bounded or stopped).
- A stateless server is possible: requests carry the source id, its revision and a `viewKey` or a descriptor.
- The session API stays for hosts that want one stateful session per client; it becomes a source plus one view.
- WASM in the browser keeps one source and one view per worker; nothing there needs threads.

## Steps

1. **Shared source with parallel reads (MVCC)**: #353 part B. Revisions immutable and shared; reads without the session
   lock; writes serialized; byte-identical to sequential execution.
2. **Views over a shared source** (#366): a view object that holds only its state and derived caches; several views on one
   source; the session as source plus one view. First slice built (provisional): sources and views for reads, edits and writes
   through the source; `query` without a view (`sourceRead`) and the controller on a cache entry (`cache.view`, #381) added since; see [the addendum](0033-addendum-views-over-a-source.md) for what remains (the session as source plus one view, patch catch-up, several kept revisions).
3. **Canonical view descriptor and `viewKey`** (#367): complete, canonical JSON of a view (extending bookmarks), its portable
   hash, "unknown view" answers, descriptor in requests; typed in `engine-client`.
4. **View cache with leases and revision catch-up** (#368): keyed by (revision, `viewKey`), time to live, eviction by bytes,
   stale handling and catch-up on a new revision; an example host (stateless HTTP with `QUERY`/`POST`). First slice built
   (provisional): `SharedViewStore::cache_request`, copy on write by `View::fork`, edits normalized in the descriptor, host-passed
   time for leases, `examples/view-cache/`; `source.cache` in `@arqlet/node`, WASM and `engine-client`; not in `dispatch` or the session process.

## Open questions

- Which user state belongs in the descriptor (pinned positions, measured sizes) and which stays client-side only.
- Whether a cached view keyed by `viewKey` should be shared between clients that happen to have the same descriptor
  (yes by default; it is read-only once built).
- How long a source keeps old revisions for views that still name them (a count or a time, per host).
