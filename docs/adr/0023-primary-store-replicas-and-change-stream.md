# ADR 0023: A primary store, replicas and a change stream between backend and browser

Date: 2026-11-21.
Status: proposed. Steps R1 (content in the engine session, operation `payload`, 2026-11-22,
`benchmarks/results/content-memory-20261122.md`) and R2 (the change log: `change`, `changesSince`, `content`; replay
tested byte for byte) are implemented, provisional, behind their own operations; of R7, `memory`, `release` and
moving a session to a new engine (`session.recycle`) and the byte limit with least-recently-used eviction for a
backend's sessions (`SessionStore`, `--session-bytes`; 2026-11-22, `benchmarks/results/memory-release-20261122.md`), so R7 is
complete. S1 (the native Node adapter) is built, provisional and unpublished, as decided in
[ADR 0030](0030-native-node-adapter.md) (2026-11-27, `benchmarks/results/node-adapter-20261127.md`). S2 (recovery in
`engine-client`, #250, 2026-11-29) is built and provisional: see the addendum at S2 below. D1 (scene differences, #226) is
built and provisional: see its addendum at the end. Other steps: see their own notes; the rest are not built.

Related: [ADR 0019](0019-engine-interface.md) (protocol, sessions, state stays where it is computed, the columnar data
path, prepared source and lean snapshots), [ADR 0021](https://github.com/intentweave/arqlet/pull/70) (proposed: a Cypher
query layer, its store seam and the shared in-memory graph question), [ADR 0022](0022-memberships-across-the-hierarchy.md)
(memberships as graph data), [ADR 0024](0024-concurrent-sessions-in-a-backend.md) (concurrent sessions in a
backend). Requirements: the three deployment modes and the concurrency rules in `CLAUDE.md`.

## Context

Three things now pull on the same question, *where the graph lives and how the parts that read it stay in step*:

- **Queries** (ADR 0021) read relations and, in general, every property of every node and edge. The canonical graph has
  no properties (a node is `id`, `kind`, `label`, `parentId`, `shape`), so properties must come from the host, and a
  query has to run where the structure and the properties are together.
- **View features** of the view controller (request 31, merged in #75 to #83): `details`, `find`, `peek` read the
  source graph and answer ids that `ViewMap` maps onto the current view. `details` deliberately leaves domain attributes
  with the host; a query cannot.
- **The deployment modes.** Split mode today hands whole snapshots or bounded views between backend and browser; a
  session keeps its snapshot in the engine (ADR 0019 §3), and the playground backend serves resident sessions
  (`/api/session`). What is missing is a way for a browser to hold a *part* of a large graph, keep it current, and ask
  the backend only for what it does not have.

ADR 0019 already decided half of this: state stays where it is computed, the source graph is shared inside a session
(`Arc<Graph>` with its `GraphIndex`, "prepared source"), a host may keep the source itself and send a digest ("lean
snapshots"), and `patch` changes a graph without a new import. ADR 0021's last section asked how layout and query read
the same graph without copies, and measured that reading in place is two to three orders of magnitude cheaper than any
copy (`benchmarks/results/copy-cost-20261121.md`). This ADR takes that section over and answers it across the boundary
between backend and browser.

Two alternatives frame the choice:

- **Browser asks the backend for views** (whole or filtered): simple, but a view is derived and layout-specific, every
  request recomputes it, and the browser cannot compute anything the backend has not prepared.
- **Drop queries in the browser** and run them in the backend only: simpler data handling, but it gives up the
  browser-only deployment mode, which `CLAUDE.md` requires, and the executor costs nothing extra in WASM (the core is
  pure Rust and bit-identical on every platform). The limit in the browser is data volume, not code.

## Decision

The graph has **one primary store** and any number of **replicas**; they stay in step through a **change stream** with
revisions, the same model as today's host-to-layouter protocol. Every function derives its own projections from its local
store. Where a query runs is decided per query.

### 1. Two parts, each with its own revision

- **Structure**: nodes, edges, kinds, containment, buses, memberships (ADR 0022), as the canonical source graph declares
  them, **without** what the engine derives from them (the synthetic bus nodes and edges that `navigable` adds for
  `trace`, `details` and `find`, communities, groups). Primary and replica therefore agree on what a node set is; each
  side derives the rest itself (item 4). Layout, query, filter, trace and details read it. It is read in place (ADR 0021
  measurement); interned dense ids and columns follow ADR 0019 §4 when a measurement asks for them.
- **Content**: properties per node and per edge (a payload: null, boolean, `i64`, `f64`, string, list, map). Only query,
  `details`, `find` and later search read it; **layout never does**, and the canonical graph's serialized form does not
  change. Content is optional, loaded per property key, and kept beside the structure, keyed by node or edge id (by
  interned index once those exist).

**Ids the structure does not have** (a membership member, a content key) are **kept and counted**, never refused and
never dropped: they take effect when a later change adds the node or edge, as ADR 0022 already says for memberships. One
rule for memberships and content, so that replaying the change log on an old snapshot gives the same state as the
primary's.

Each part carries a revision (`structureRevision`, `contentRevision`), derived from the one sequence of the change stream
(item 3); a result names the revisions it read.

### 2. One primary, replicas with a subset

- The **primary** is where the data comes from and where changes are serialized: normally the backend (large graphs,
  later a database behind the store seam of ADR 0021); in browser-only mode the browser worker.
- A **replica** holds a subset: the structure whole or bounded, and of the content only the property keys it has needed.
  It knows what it covers (which nodes, which keys, at which revisions).
- **One writer.** The primary orders all changes. No CRDT and no merge until several concurrent writers exist; then a CRDT
  is the candidate (ADR 0021 research pass), not before.

### 3. The change stream

- **Initial sync:** a snapshot of what the replica asks for (structure, optionally content keys). JSON first; the
  columnar binary frame of ADR 0019 §4 (Arrow IPC as first candidate) when a measurement asks for it.
- **Changes:** typed and numbered in **one sequence** for structure and content, each with the sequence number it
  applies to: for the structure the operations of today's `patch` (add or remove nodes and edges, with what a removed
  node holds), for the content set and unset of properties. A change is a **group** applied atomically: a node added with
  its properties, or removed together with its content, is one group with one number, never two half-states. The
  primary keeps a bounded change log; `changesSince(sequence)` answers the groups or tells the replica to resync with a
  new snapshot when it has fallen out of the log.
- **Versions:** the stream has a protocol version of its own (ADR 0019 plans `protocolVersion` for responses; it is not
  built yet), and every snapshot names its `engineVersion` as today. A replica whose engine differs from the primary's
  does not continue a layout bit-identically by assumption: it takes a new snapshot or refuses, never computes on
  silently.
- **Upstream:** a replica sends a change as an intent with its base revision. The primary applies it or refuses it as
  stale (as `expectedRevision` does today) and publishes the confirmed change to every replica, including the sender. A
  replica never applies its own intent as confirmed before the primary has; an optimistic preview is the host's display
  concern and must be replaced by the confirmed change.
- **What the stream does not carry:** derived views, layouts and query indexes are not how the *data* is kept in step;
  each side derives them from its own store. A finished layout may still be handed over as a starting state or offered
  as a result; that is a different kind of message with its own rule (item 5). A layout's view state (collapsed,
  partial, pins: the engine's `intent`) stays a session matter as today; a bookmark (#79) carries it explicitly.

### 4. Projections are local

Each side derives what it needs from its own store: the layout session its view (as today, from `Arc<Graph>` and the kept
`GraphIndex`), the query layer its plan inputs, the filter its hidden set. A change from the stream invalidates or updates
the projections that depend on it; whether a projection is recomputed or updated incrementally is that function's
decision and is tested by "incremental equals recompute" over seeded change sequences.

### 5. Layout hand-over: render first, compute locally when needed

Two kinds of messages cross the boundary, with different rules:

- **Source changes** (structure and content) come from the primary through the stream (item 3) and are always applied in
  order.
- **View results** (a scene, a layout state) are *offered* by whoever computed them and *accepted* only while they fit:
  the same revisions and the next layout version of the state they were computed from, the rule refinement results
  already follow (#82). A result that arrives after a local change is discarded and counted, never applied silently.

On this rule, a backend can precompute and the browser can start drawing before it computes anything:

1. **Scene first.** The backend imports and lays out natively and sends the finished scene (JSON today; columnar and
   progressive, coarse first, as the cluster overview already builds, when measured). The browser renders it at once,
   without loading the WASM engine and without a local layout. For these first moments it is a pure renderer, as in
   backend-only mode.
2. **Layout state without the source.** With the scene, or right after it, the backend sends the layout state as a lean
   snapshot (`omitSource` with `sourceDigest`, ADR 0019): positions, view decisions, revisions, no graph.
3. **The engine when it is needed.** The WASM engine starts in the background. At the first local change (filter,
   trace and reveal, toggle, drag) it loads the lean snapshot and takes the structure from the replica, checked against
   the digest, and computes the change locally from the backend's layout. Native and WASM give bit-identical results
   (`platform-parity`), so continuing in the browser gives exactly what the backend would have computed. The step from
   rendering to computing locally is seamless and leaves backend-only and split mode as two points of one range.
4. **Who owns the view.** The view (open groups, pages, pins, filter) belongs to the user's session: in split mode the
   browser's. The backend supplies the starting value and later offers: a better refinement, a precomputed drill-down of
   a container that is often opened, a layout under other options. The view controller already accepts such offers: its
   `refine` option may point at the backend (`httpRun`), and a result that no longer fits is discarded (#82).
5. **Back to the backend.** A local view can be handed back as a lean snapshot or a bookmark (#79), so the backend can
   continue from it (backend-only mode, another device, a saved view).
6. **Precomputed on write, incrementally.** Where the first view of a graph version is computed when it is written (by
   the writer or an ingest pipeline, so that the serving backend only hands it out), that computation follows the change
   stream too: a layout session in the write path keeps the view of the previous version and applies each change group
   as a patch (the engine's incremental relayout), instead of laying out every version from the start. It stores the
   scene and the lean snapshot by the version's digest. Otherwise the cost of whole snapshots only moves from the
   reading path into the writing one. The same holds where the writers are only pipelines and every client and server
   reads: the stream starts at the pipeline, and a version that the pipeline builds as an overlay on a base (a commit
   on a branch) is a change group on the base's version.
7. **Scene changes for clients that only render.** A client in backend-only mode, or in the first moments of item 1,
   does not get a new scene after every change: the backend sends what changed in the scene (boxes, routes and labels
   added, moved or removed, by their ids, with the layout version they lead to), and the client applies it only to the
   version it was computed from, the acceptance rule above. A gap or a mismatch is answered with the whole scene, as a
   gap in the change log is answered with a resync (item 3).

### 6. Where a query runs

The plan IR of ADR 0021 tells, before execution, which property keys and which part of the structure a query reads.

**What covers means.** A pattern reads every edge of its kinds, so a query on a structure that is only partly there can
give a different answer without any sign of it: the same class of failure as a parser dropping a clause. Therefore:

- A partial replica holds only **closed subsets**: a container subtree together with every edge incident to it, its
  boundary known (which edges leave it, to where). A query runs locally only if it can be shown to stay inside a closed
  subset (all its patterns anchored in it, no unbounded expansion leaving it); `ViewMap` needs the same closure, since it
  walks ancestors and edges.
- **Dynamic reads** count as "every key": `RETURN n`, `keys(n)`, `properties(n)` and `n[$key]`. Such a query runs at the
  primary, or the replica loads every key first.
- Every answer says whether it is `complete` or `partial`; when in doubt the query runs at the primary.
- **The same budget in both places:** the work budget and row limit of ADR 0021 (item 11) are part of the query, so a
  local and a primary run stop at the same step. A stop is an answer (`stopped after N steps`), not a silent retry at the
  other place.

- If the local store **covers** it in this sense (and every key is loaded, the revisions are current), it runs
  **locally**: at once, also offline.
- Otherwise it runs at the **primary**, with the same executor (native instead of WASM).
- Either way the answer has the same form: ids, the revisions read, and, mapped locally, the visible parts of the current
  view (`ViewMap`, as `trace`, `details` and `find` answer them). A result for revisions the view has moved past is
  discarded, as refinement results are (#82).
- A test runs every query of the fixture corpus both ways and asserts identical answers (on top of `platform-parity`):
  the cases of `examples/cypher/cases.jsonl` (#81), executable ones with expected rows and the ones that must be
  refused.
- A host may force a place (`local`, `primary`); the default is the rule above.

### 7. The three deployment modes

| Mode | Primary | The browser holds | Queries |
|---|---|---|---|
| Browser-only | browser worker | everything | local |
| Split | backend | the backend's scene and lean layout state first; structure (whole or bounded) and content on demand | local when covered, else at the backend |
| Backend-only | backend | scenes only | at the backend |

All three keep working with one code path: the difference is where the primary is and what the replica covers. Any new
operation still goes through `dispatch`.

### 8. Memory and release

A session holds the structure, its index, the content, the change log, and caches (the scene's columns, the cluster
overview's graph). Each of them can grow, and a host needs to see what it holds and give parts back:

- **What is held** (`memory`, read only): the session answers its parts with their heap bytes (source graph, the
  structure's view and index, the view graph with boxes and routes, content, change log, columns, overview), estimated
  from their sizes and lengths, never by walking the heap of another part. An adapter adds what only it can know: the WASM
  adapter the live heap and the size of the linear memory.
- **Giving parts back** (`release`): content (all of it, or named keys), the change log (a replica then gets `resync`),
  the columns and the overview. The snapshot stays: releasing never changes the view. Releasing content is a change of
  the content and goes into the change log like any other (a replica forgets the same keys).
- **WASM keeps its high-water mark.** Linear memory grows to the peak and is never returned, also not after `release`
  or closing a session. Only a new worker gives memory back: export the snapshot and the content, end the worker, start
  a new one, load them. Since native and WASM give bit-identical results, the hand-over is exact, and the new worker
  holds what the session keeps instead of the old peak (`engine-client`, a step of its own).
- **A backend** keeps its sessions in one process: a limit in bytes over all sessions (ADR 0019 left it open) and the
  least recently used session dropped first, answered as unknown afterwards, as after a restart today.

Smaller representations lower what is held for good: typed columns for content per key (`content-memory-20261122.md`)
and interned ids (ADR 0019 §4). The peak of a layout is the layout's own concern; recycling the worker keeps it from
staying.

### 9. A stateless backend with sessions as a cache

A backend that scales by adding instances should not depend on a session living in one of them. Sessions stay, but as a
**cache**, not as the truth; the truth is the primary store (item 2) and the view state the client holds.

- **The graph by its content.** A graph is addressed by its digest (`sourceDigest`, `digest`). It is immutable: a change
  makes a new digest or goes through the change log (item 3). An instance looks the graph up in a local cache first,
  then in a shared store (any key-value or object store the host runs), and keeps it with its index.
- **The view state at the client.** The client keeps the lean snapshot of its view (positions, open groups, pages, pins,
  revisions; no graph; bounded by the view limit) and can hand it in with a request. A bookmark (#79) is smaller but not
  enough for an exact continuation: incremental layouts depend on where things were, so continuing exactly needs the
  lean snapshot.
- **Instances hold sessions as a cache.** The session store of a process (`SessionStore`, with its byte limit and
  least-recently-used eviction, item 8) keeps the sessions it has; a request for one it does not have (evicted, or another
  instance answered before) is answered as unknown.
- **Recovery in the client.** On an unknown session, `engine-client` opens a new one, loads the last lean snapshot with
  the graph by its digest (and the content, item 1, by the same means), and repeats the request once. With it, routing a
  client to the same instance ("sticky") is an optimization, not a requirement.
- **Determinism makes it exact.** Every instance computes the same answer from (graph digest, view state, request), on
  every platform (`platform-parity`), so a rebuilt session continues exactly where the evicted one was, and answers can
  be cached where a host wants to. Such a cache is keyed by the tenant and the set of property keys the caller may see
  as well as by that triple: an answer carries content filtered for its caller (access control below), and a cache
  keyed by the triple alone would hand one caller what another was allowed to load.
- **In Node without a child process.** A native adapter (`crates/node`, napi-rs) wraps `dispatch`, the engine session
  and the session store as the WASM adapter does; long calls run as asynchronous tasks on the thread pool, so the event
  loop stays free. The answers are bit-identical to WASM and the native binaries.
- **As a cache next to a database.** [ADR 0031](0031-in-memory-graph-for-views.md) (#276) states what this cache is
  and is not (an in-memory graph for views, not a database) and its contract with the host's database.

**Access control.** The scheme works behind authentication and authorization; three rules keep it so:

- **A digest identifies, it never authorizes.** Before an instance serves or loads a graph by its digest, the host checks
  that the caller may read that graph. Caches are scoped by tenant (the key is tenant and digest), so a digest learned
  elsewhere opens nothing, and a byte limit per tenant keeps one tenant's sessions from evicting another's.
- **Content is filtered by key before it reaches a session.** A session, a replica or a query (ADR 0021) loads only the
  property keys the caller may see; `details`, `find` and queries answer from what was loaded, so they cannot show more.
  The coverage rule of item 6 counts a key the caller may not see as not covered, and such a query is refused, not run
  elsewhere.
- **Client-held view state is untrusted input.** It is checked like any request (revisions; the source graph against its
  digest, as lean snapshots already are) and it can only shape the caller's own view of a graph the caller may read; it
  never grants anything. Where the view state is shared between users, the backend signs it (a keyed hash) and refuses
  one that does not verify. Session keys stay random (as `/api/session` issues them) and are bound to the authenticated
  user.

### 10. What stays as it is

- `dispatch`, the typed protocol, sessions and their revision checks (ADR 0019).
- Snapshot operations for hosts that hold the state themselves.
- `patch` keeps its meaning; it becomes the structure half of the change stream rather than a separate path.
- Lean snapshots (`omitSource` and `sourceDigest`) stay the way for a host that owns the source and runs no replica.

## Steps

Each step is useful on its own, behind an option or a new operation, and measured before the next. No default changes.

- **R1 — content in the engine session.** An operation `payload` (set, unset, per key, with `contentRevision`); `details`
  answers the properties of a node or edge, `find` can search a named key. *Exit:* serialized snapshots unchanged when no
  payload is loaded; unknown ids ignored and counted; memory per node with and without a payload measured and recorded.
- **R1 addendum (#304) — content in columns.** The map per element (about 740 B per node, `content-memory-20261122.md`) became
  one column per key indexed by row: a side holds rows (ids numbered in the order they first came, kept until the side is
  cleared) and, per key, pages of 1024 rows allocated where a row has a value, each typed while its values are uniform
  (bits, `i64`, `f64`, a string arena) and generic otherwise, with a presence bit per row (absent is not `null`). The unit of
  "loaded" stays the key and the kind of the demand protocol; the marks are unchanged and still by id. Why not a family per
  `(kind, key)`: content is keyed by id and independent of the structure (ids the graph does not have are kept, stateless
  requests have no graph), so families would make content follow every `patch` that changes a kind, and `apply` would need
  the kind of each id (a look-up the content does not have); the pages give the two things families are for (a key one kind
  uses does not cost a slot per element, a key typed differently per kind is typed per page) when the kinds are loaded in
  blocks, and degrade to generic pages when they take turns. Label sets (#303) change nothing here. Indexes are per key
  over all elements, built on first use and kept in the session's query cache. Layouts of rows and the stamp of each column
  are process-unique numbers, so that what is derived from them (row maps by position, property indexes) is valid exactly
  while the number is unchanged. The estimate of a `change` (`CONTENT_PER_PAYLOAD_BYTE`) was calibrated on the map form and is
  left as it was: it now over-estimates.
- **R2 — a change log in the session.** `patch` and `payload` produce numbered changes; `changesSince(revision)` answers
  them or asks for a resync; the log is bounded by count and bytes. *Exit:* replaying the log on the old snapshot equals
  the new snapshot, byte for byte, over seeded sequences; stale intents refused.
- **R3 — a replica in `@arqlet/engine-client`**, started only when a measurement of R1 and R2 (or a host's need) shows
  that whole snapshots and bounded views are not enough; until then a query runs in one process. `createReplica(primary)` loads a snapshot of what it asks for and keeps
  it current from the stream (pull first; a push channel is the host's transport choice). The playground's split mode
  uses it against `/api/session`. *Exit:* the replica equals the primary after every change in the UI tests; a replica
  that falls out of the log resyncs.
- **R4 — the query executor** (ADR 0021 M1 to M4) over structure and content through the store seam.
- **R5 — placement.** Local when covered, else the primary; the same answer both ways for the whole fixture corpus.
- **R6 — columns, interned ids and a binary frame** (ADR 0019 §4) when the measurements of R1 to R3 ask for them.
- **R7 — memory and release** (item 8): `memory` with the parts of a session and, from the WASM adapter, the live heap
  and the linear memory; `release` of content (all or by key), the change log, the columns and the overview; then a
  worker that is recycled in `engine-client` (export, end, start, load) and a byte limit with least-recently-used eviction
  for the backend's sessions. *Exit:* the estimate of each part within a stated margin of the counted heap
  (`benchmarks/session-memory`); `release` changes no snapshot; after a recycle the worker's linear memory is what the
  session holds plus the engine, not the old peak; an evicted backend session is answered as unknown.
- **S1 — a native Node adapter** (`crates/node`, napi-rs, item 9): `dispatch`, the engine session and the session store,
  asynchronous on the thread pool. *Exit:* the same answers as the WASM engine for the platform-parity requests; a long
  layout does not block the event loop (a timer fires during it).
- **S2 — recovery in `engine-client`** (item 9): an unknown session is reopened from the last lean snapshot, the graph by
  its digest and the content, and the request repeated once. *Exit:* a session evicted between two requests gives the
  same answers as one that was never evicted (byte for byte); a second failure is reported, not retried forever.
  *Built (2026-11-29, #250, provisional; `createSession(engine, {recovery})`, `docs/integration-guide.md`):* the client keeps a
  base (the import request, or a checkpoint: the session's `export` with `omitSource` and `haveDigest`, the `content` and the
  change log's number) and a journal of the requests the engine applied since; a session answered `Unknown session` is reopened
  (layout mode, `load` of the lean snapshot with the graph as `source`, which the engine checks against `sourceDigest`, the
  journal replayed), compared with the state the client held, and the request repeated once. The journal, not an export after
  every change, is what keeps the cost of staying recoverable low; the checkpoint renews when the journal is long and never while
  a deferred layout is pending. Decided: the graph is kept by the client (a reference to what `import` was given, or `source()`);
  a checkpoint after a change of the source graph is whole once; marks of `keep` and the log's groups before the checkpoint
  are not recovered. Engine side: `export` takes `omitSource`/`haveDigest`, `load` takes `source`. Tested on the WASM engine
  (the evictions at every step of a scenario, byte for byte), on the native module (`packages/node/recovery.test.mjs`, a session
  dropped for `sessionBytes` between every two requests), against the playground's backend (a byte limit that drops a session
  between any two requests, and a restarted server), and through the source cache (`how: 'recovered'`). Cost:
  `benchmarks/results/session-recovery-20261129.md`: the checkpoint is a view-sized export (3 % to 5 % of a toggle at a
  1 100 to 3 300 node view, eleven times a toggle at a bounded 110 000-node graph), so the default policy renews it when a
  replay would cost more than the checkpoint over `overhead`, not after every change. Left open: a checkpoint while a layout is
  pending (the export would make it), marks and log groups before the checkpoint, the client's memory for the kept snapshot
  (not measured), 1M nodes (an import of 1.1 million nodes did not finish in 18 minutes on this machine, so no row).
- **S3 — a graph cache by digest in a backend**, scoped by tenant, with a byte limit per tenant (the playground's server
  as the example). *Exit:* a request with a digest the caller may not read is refused before any lookup; two tenants'
  sessions do not evict each other.
- **S4 — concurrent sessions** (item 9): parallel between sessions, serial within one, admission by memory, active
  sessions never evicted; decided in [ADR 0024](0024-concurrent-sessions-in-a-backend.md) (its steps C1 to C3).
- **W1 — a layout session in the write path** (item 5.6): a writer or ingest pipeline keeps a session per view it
  precomputes, applies each change group as a patch and stores scene and lean snapshot by the version's digest. *Exit:*
  for a sequence of change groups, the stored result equals laying out each version from its predecessor's snapshot
  (byte for byte), and its cost per group is recorded against a full layout of the same version.
  *Built (2026-12-24, #252, provisional):* host side only, `createWriteSession` in `@arqlet/engine-client`; no engine operation.
  "Stored by the version's digest" is one store call per revision with all views and `sourceDigest`. A lean version needs the
  source graph in the engine's order to resume a writer (the digest is of the graph's text), so the store is offered it
  (`source()`); views beyond their `limit` store whole snapshots. Cost: `benchmarks/results/write-session-20261224.md`.
  *Properties (#1221):* a group may hold a `payload`; layout never reads it, so the first view's session holds it, a version
  carries the change (all properties on request, `content()`) and a group of properties only lays out nothing. A structural
  group lays out every view whole, which is its largest cost
  (`benchmarks/results/write-session-parts-20261224.md`).
- **D1 — scene changes** (item 5.7): an operation that answers with the difference between two scenes (by element id,
  with the layout versions before and after), and its application in `engine-client` for a render-only client. *Exit:*
  applying the difference to the earlier scene gives the later one byte for byte; a difference for another version is
  refused; the size of the difference is recorded against the whole scene for the reference edits.
- **H1 — scene first, engine on demand** (item 5), independent of R1 to R5 (it may move into an ADR of its own; neither
  blocks the other): the backend sends the scene and the lean
  layout state; the playground's split mode renders before the WASM engine has loaded and starts it at the first local
  change. *Exit:* the first local change gives the same snapshot as with the full snapshot sent up front (byte for byte);
  an offer that arrives after a local change is discarded and counted; time to first render recorded both ways.

## Measurements before defaults

Written down before the first run, recorded in `benchmarks/results/` with machine, build and revision, as the rules
require. Each question has a correctness check, and its gate is fixed before the first run (open until then):

| Question | Measured | Correctness check |
|---|---|---|
| Edit cost | applying one change against the size of the snapshot's graph | the result is identical to today's |
| Projection refresh | recompute against incremental, per function | equal byte for byte over seeded change sequences |
| Boundary crossing | serialize, transfer and parse; copy against transfer; worker against process; size and apply time of a change | the receiver sees identical content |
| Consistency | stale changes refused, sequence and revisions increase, the same output for any thread count and on every platform | equal `platform-parity` digests |
| Staleness window | from an accepted change until every replica is at the new sequence | as above |

Also measured:

- memory of a session per node, without and with content (per property key);
- size and apply time of a change against a whole snapshot, for typical edits;
- time from an accepted change to every replica at the new revision (with several replicas and coalesced edits);
- initial sync size and time, JSON against a columnar frame;
- time to the first rendered frame: the backend's scene drawn directly against the full snapshot laid out into a scene
  by the browser's engine; the sizes of the scene and the lean layout state against the full snapshot;
- query time local against at the primary for the fixture corpus, including the transfer.

## Consequences

- The browser keeps every capability; what it can do locally depends on what its replica covers, not on the architecture.
- Backend and browser keep the data in step through source changes and ids, not derived views: the smallest messages,
  one place where staleness is detected, and every function free to keep its own projection. Finished layouts still
  travel, as starting states and offers, under the acceptance rule of item 5.
- A browser can show a precomputed drawing before it has loaded the engine, and compute locally only once the user
  changes something.
- The same mechanism carries a database as the primary later (through the store seam) and several clients (one writer
  first).
- Content adds memory to a session that is already the largest consumer per node; it is optional, per key, and measured
  in R1 before anything depends on it.
- A change log needs a retention rule; a replica that falls behind pays a resync, which must stay correct and observable.
- Ids on the wire stay strings (or primary-assigned ids); interned indices are local to a process and never travel.

## Not decided here

- The transport (WebSocket, Server-Sent Events, polling) and the binary encoding: host choices (ADR 0019 left them open).
- Concurrent writers and merging.
- A database as the primary, its schema and pushdown (ADR 0021, "Not decided").
- Which functions update their projections incrementally and which recompute; each decides with the "incremental equals
  recompute" test.
- Graph variants (branches, overlays on a base): switching between them and comparing them. The change stream already
  expresses a variant as change groups on a base; whether a session keeps several variants (sharing the unchanged part),
  switches by applying and reverting groups, or draws a comparison (one layout of the union, elements marked by the
  variants they belong to, as memberships of ADR 0022) is decided when a host needs it, by measurement.
- Access control: who may read which graph and which keys is the host's decision (item 9 fixes only how the engine
  respects it: digests never authorize, content filtered by key before a session sees it, client-held view state
  untrusted). Signing shared view state and the key it uses are host choices.
- Whether answers are cached across instances, and where: a host choice that determinism allows (item 9), with the
  tenant and the caller's visible keys in the key.

## Addendum (2026-11-29): `diff`, deltas without change data capture (#277, part of #276)

A host that keeps its graph in a database and can only reload a whole revision has no deltas. The operation `diff` makes
them: it compares a new revision of the source graph (and, in a session, of the properties) with the session's, by id, and
answers the change groups of this ADR, so that everything built on the change log (replicas, `changesSince`, the incremental
patch of #260 and #271) works for such a host as well.

- **Request.** `{op: "diff", graph, payload?, apply?, expectedRevision?, expectedLayoutVersion?, expectedSequence?}`. `graph` is a
  revision as an import takes it (edges without a target are left out and counted, as there). `payload` is the *complete*
  new properties (`{nodes: {id: {key: value}}, edges}`), not a delta; left out, the properties stay as they are. The answer
  has `patch` and `payload` (the delta, `set` and `unset`), counts, `empty`, `expressible`, `reasons`, `applied`. With
  `apply: true` an expressible change is applied as one `change`: one group in the log, one new revision, the patch path
  with its local layout. Nothing else changes anything. In a session and through `dispatch` with a `snapshot` (then without
  properties, which live in the session).
- **What maps.** Nodes (kind, label, parent, shape) and edges (kind, ends, weight) added, removed and changed; memberships by
  dimension. The patch format has no "change": a changed or reparented node is removed and added again, and as a removal
  takes what a node holds and the edges at it, the diff writes the subtree and those edges again from the new revision (a
  leaf: two nodes and its edges; a container: its subtree). The cost of a change is therefore its subtree, and a revision
  that changes most of a graph is a patch the size of the graph (which the patch path then lays out in full, as it does for
  any patch beyond its limits).
- **What does not, and the decision.** Ports, edge ports, buses and the graph-level direction, strategy and routing constraints
  have no place in a patch. A revision that differs there, beyond what removals do on their own (a removed node's ports and a
  removed edge's bindings go with it), is reported as `expressible: false` with the reasons, and nothing is applied, not even
  its properties. The host then imports the revision again. Chosen over extending the patch format now, because it keeps the
  patch format and every consumer of the log unchanged, never applies half a revision, and a re-import is always correct; and
  over a silent re-import under `apply`, because that would drop the change log, the content and the view state of the session
  without the host asking. Extending the patch (`ports`, `buses`, in-place `changeNodes`/`changeEdges` which would also end the
  subtree rewrite) is the next step if hosts need it; it is open.
- **Order and equality.** The patch lists additions in the new revision's order and removals in the earlier graph's order, so it
  is deterministic. The graph after applying equals the new revision as a set of nodes and edges (by id and content); as lists
  they differ, because the survivors keep their earlier order and additions follow (an import has the revision's order). The
  layout is the one the patch path gives, not the import's. Applying a diff equals applying the same patch by hand, byte for
  byte (tests `graph_diff.rs`).
- **Bounded imports cannot be diffed (until #349: a bounded import keeps the whole graph, `fullGraph`, and `diff` compares with it;
  only a snapshot of an engine before that is refused as below).** An import with a `limit` (or a budget) below the graph's size keeps only the selection as
  its source graph, so a revision of the whole graph would show everything outside the selection as added. The snapshot
  records this (`sourceBounded`: the node count of the imported graph, serialized only when the selection dropped nodes, so
  default snapshots are unchanged; a patch keeps it), and `diff` answers `expressible: false` with the reason "bounded
  import" and applies nothing: import the revision again, or diff against a session that holds the full graph. The same holds
  through `dispatch` with a snapshot.
- **Expectations and the count of left-out edges.** `expectedRevision`, `expectedLayoutVersion`, `expectedSequence` and
  `expectedContentRevision` are all checked before anything is compared or applied, for a structural, a payload-only and an
  empty diff alike. An empty diff with `apply` succeeds without a group (`applied: false`). The count of edges left out for want
  of a target is part of the change: the patch carries `omittedUnresolvedEdges` (provisional field of `GraphPatch`, set when the
  revision's count differs), so a replica following the log holds the same snapshot and a revision that changes only unresolved
  edges is not empty.
  Through `dispatch` there is no change log and no content, so `expectedSequence` and `expectedContentRevision` are not
  checked there (only `expectedRevision` and `expectedLayoutVersion`). When a request is both invalid and stale, the session
  reports the graph's validation error first and `dispatch` the stale expectation first; both refuse and change nothing.
- **Properties: presence rule.** In `payload`, an absent (or null) `nodes` or `edges` table means unchanged; a present one is
  complete, so what it leaves out is unset (`{"edges": {}}` unsets every edge property).
- **Details.** Edge weights compare as counts (`None` equals `Some(1)`). Ids are looked up in the interned tables of #262
  (`IdIndex`, merged); there are no hash maps of ids of its own.

## Addendum (2026-11-29): `changeNodes` and `changeEdges`, in-place changes (#292)

`GraphPatch` gains two provisional fields, serialized only when non-empty (existing patches, change logs and snapshots are
byte-identical; test `the_new_fields_are_omitted_when_empty_...`). This supersedes the statement above that the patch has no
"change": `diff` now emits them, and `nodes.rewritten` / `edges.rewritten` are 0.

- **Fields.** `changeNodes: [{id, kind?, label?, shape?, parentId?}]`, `changeEdges: [{id, kind?, weight?, source?, target?}]`.
  Only given fields change. `null` is refused (a deserialization error) for `kind`, `label`, `shape`, `source`, `target`
  (clear a label with `""`); it is meaningful for `parentId` (move to the top; absent = unchanged) and `weight` (clear the
  weight; absent = unchanged). A change that equals the current value is a no-op.
- **Order.** Changes first (nodes, then edges, in list order), then removals, then additions. Consequences: a node below a
  container that the same patch removes can be moved out first and stays; an edge at a removed node can be given new ends first
  and stays; a node or edge can be moved into a container the patch adds (the parent is checked at the end); an id the patch
  adds is not there to change (`Unknown node/edge`). Errors, with the message of the whole-graph path on every path: unknown id,
  an id changed twice (`Duplicate node change`), an id also named in `removeNodes`/`removeEdges` (`Change of a removed node`),
  and then `validate`'s: `Containment cycle` (a move into the node's own subtree, also through nodes the patch adds),
  `Missing parent`, `Missing source/target`, `Edge weight must be at least 1`. A change to a node that a removal only takes along
  (below a removed one) is applied and removed with it.
- **View state.** A moved node loses its pin and its order hint (a pin is an offset in the direct parent, which means nothing in
  the new container); the pins of its descendants stay (their parents did not change). Everything else keyed by id stays on a
  relabel, a kind or a shape change, including `nodeSizes`: a host that measures text must send the new size with the relabel.
  A node moved into a container that the same patch removes goes with it (the removal comes after the changes).
- **What stays.** The node keeps its id, its place in the node list, its subtree, its edges, its ports, its properties, and the
  view state that names it (pins, collapsed containers, order hints, sizes, groups); the edge keeps id and place.
- **Ends of edges.** An edge port binding keeps the port of an end that is still the port's node and drops the port of an end that
  changed (a port belongs to one node); a binding left without a port goes. A bus member whose end changed stays while all the
  bus's members still share one source or one target, else the changed members leave (a bus left without edges and taps goes).
  Taps, node ports and bus parents name nodes, which keep their ids when they move.
- **Incremental structure (#260).** `changeNodes`/`changeEdges` are written to the new source graph at their old places and the
  structure is updated: communities are made again only for the containers whose members or links changed (a moved node's former
  and new container, the lowest common containers of the old and new ends of an edge whose ends or weight changed, and of every
  edge a move re-parents); the rest is kept; the answer equals the whole-graph path (tests in `patch/incremental.rs`, with and
  without communities). Left to the whole path: a move or new ends together with `removeNodes` (the removal is judged on the
  changed tree), a kind equal to the community kind, ports and bus data (as before).
- **Incremental layout (#257).** With `incrementalPatch`, a relabel or kind change, and an edge kind or weight change, is a local
  redraw that moves nothing (a circle's label and a shape change re-place the node's containers); a moved node is placed like a new
  one in its new container (its earlier box is dropped from the drawing the layout continues) with the boxes of its content kept,
  and the former and new containers above it are re-placed; the fallback rules of ADR 0029 B apply (a move no longer falls back for
  being a move; a moved node counts as one changed node, and an edge whose ends change counts as a changed edge towards the
  20 % limit, although its id stays).
- **`diff`.** A changed node or edge is a change with the fields that differ (an edge that changes takes its weight as the revision
  writes it); additions and removals as before. `expressible: false` rules are unchanged, except that what removals took with a
  changed container (its ports, bindings) now stays, so a rename with ports is expressible.
- **Not decided.** A weight of `1` written explicitly is kept as written (`weight: 1` and `null` differ in the stored graph, equal as
  counts). Whether `changeNodes` should also set `id` (rename) is left out: an id is identity.


## Addendum (2026-11-29): the demand protocol, properties loaded on demand (#278, part of #276)

A session whose host keeps the properties in a database holds the structure complete and the properties only where they were
loaded. `query`, `details` and `find` read properties, so they must know whether a missing key is *absent* or *not loaded*.
Provisional; the core stays synchronous and without I/O: the engine answers what it needs, the host loads.

**What a query runs on.** Structure (ids, kinds = labels and types, parents, ends) is always complete, so a pattern over
labels, types and paths never demands anything. Only property access does. A session is in *on-demand mode* from the first
`payload` that carries `loaded` until `loaded: {complete: true}`, a new import, or a `diff` whose `payload` is complete. A
session that never says `loaded` is as before: the content is complete and a key an element lacks is null, byte for byte the
same answers as without this addendum (the bookkeeping is serialized only when used).

**Bookkeeping (per content revision).** `payload` takes `loaded: {columns: [{on, key, kinds?|ids?}], rows: {nodes, edges},
complete?}`. A column is a key loaded for every element (neither `kinds` nor `ids`), for the elements of some kinds (labels for
`nodes`, types for `edges`) or for listed ids; a row is an element all of whose properties are loaded. A value present in the
content is known whatever the marks say; an absent value is null only where a mark covers it, else it is *not loaded* and never
read as null. `release` unmarks (`keys` drops the marks of those keys and every row mark; without `keys` the content and all
marks go, and the mode stays with nothing loaded). A patch (`patch`, `change`, `diff`) keeps every mark valid for the elements
that were there and puts the nodes and edges it added or changed into the exceptions of the whole-column and kind marks (a loaded
value stays valid; only "absent" is unknown for them), so a sparse key is not reloaded after every patch; marking a kind again
covers its elements again. The marks are in the change log: a `payload` with `loaded` and a release of content while the mode
is on are logged groups (`loaded` is part of the logged payload), so a replica that follows the log answers as the primary does
(a demand where the primary has one, null where it is complete). `content` answers `loaded` (with the exceptions) for a replica
that takes the content over (`load` reads it back). The stateless `query` takes `content.loaded` the same way. A `diff` with a
`payload` always ends the mode (the payload is complete), whether it differs from the content or not.

**Detection.** For Cypher the plan runs first on a store that never reads an unknown property as a value but remembers it
(`arqlet_query::demand::Watching`), so a demand is for what the query actually reads: a selective query (`MATCH (n {id: 'n5'})
RETURN n.x`) asks for the elements it reaches, however large the graph, never for a whole kind. What was read and not known is
demanded as every property of those elements when the plan indexes by a computed key (`n[x]`; the keys are unknown), else as
(key, ids); when more than `maxDemandIds` elements miss a key the demand names the kinds of those elements instead if that fits
`maxDemand` (the host loads one column), else lists the ids if those fit, else it is refused: a query whose actual reads fit is
never refused. To spare rounds the lowered plan is also analysed (`arqlet_query::demand::analyze`, pure): every key named in the
query (`n.k`, `{k: v}`, `n['k']`, `n[$k]` with a string parameter) with the label or types the pattern restricts its variable to;
for a key the run did not read, the elements still missing it are added by id where that is at most `maxDemandIds` and the demand
stays within `maxDemand` (nothing is looked at when the key is marked loaded for the kinds; a key the run read is demanded exactly). A second round arises when what the run reached depends on a key not loaded yet. Each round is a
fresh deterministic run, and a run that read something unknown is not an answer (its result or error is discarded). `properties()`,
`keys()` and `n{.*}` are not in the function table of the layer (ADR 0021, later); when they are added they are the same "rows"
demand. `details` demands the row of its node or edge; `find` with `key` demands that key of the nodes searched.

**Answer.** `{ok: false, error, demand: {columns: [{on, key, kinds?|ids?}], rows: {nodes, edges}, round}, demandSize}`: a
distinct answer, ordered by key and id. A column lists the ids missing when there are at most `maxDemandIds` (default 256), else
names the kinds (or none: every element). `round` is the request's `round` plus one: the host passes it back, so the answer says
how many demands a request needed. The request's `maxDemand` (default 100 000 cells: elements times keys; for rows, elements)
limits a demand: a larger one is refused as `{ok: false, error, demandSize, maxDemand}` and loads nothing, so a query cannot pull a
million-node table by accident; the host may raise it per request.

**The host.** `createSourceCache` (ADR 0031) puts a source with `loadProperties` and without a `payload` in on-demand mode after
each import, and `cache.query`, `cache.details` and `cache.find` satisfy a demand through `loadProperties` (ids; `keys: null` for
rows) or the optional `loadColumn` (whole kinds; otherwise the ids come from a structure query) and repeat, up to `maxRounds`
(default 8; then the error `demand`). An optional `listKeys` is the key catalog; nothing requires it. A new revision without a
`payload` releases what was loaded.

**Measured and not decided.** `benchmarks/results/demand-protocol-20261129.md` (100k and 1M generated nodes, release, loaded
machine): selective queries demand 1 cell, a kind-wide query one column, the whole graph at 1M is refused under the default
limit, and the watched run costs nothing measurable beyond noise when nothing is missing. The plan-named keys are searched for
missing elements one pass per key, only when something is being demanded. A `diff` whose `payload` has only `nodes` or only
`edges` ends the mode for both.

## Addendum (2026-12-05): the columnar form of `payload` `set` (#342, provisional)

A `payload` that loads the properties of a whole graph as one JSON object per id repeats every key per element and builds a
generic object per element before the values reach the column store of #304. Each side of `set` may now be
`{ids: [...], columns: {key: [value per id]}}`. Decisions:

- **`null` is no value, not a value.** A column holds `null` where the id has none: the key is left alone for that id (the
  object form omits the key). An explicit `null` is only expressible in the object form. The alternative (a separate presence
  list, so that `null` stays a value) would double the shape for a case the loads this serves (values of a typed column,
  absent where the source had none) do not have. An id without any value gets no row, as `{}` gets none.
- **Detected by `ids` being a list**; the object form's values are objects, so no existing request changes meaning (before,
  such a request was refused).
- **Same validation, one place.** Shapes, lengths and reserved keys are checked in `Content::check` before anything is
  applied; a reserved key is named with the first id (the object form names the id it was found on). The answer, revision,
  counts of unknown ids and `unset`/`clear`/`dropKeys`/`loaded` semantics are those of the object form; the test
  `content_columns::the_columnar_form_of_set_gives_the_object_forms_answers_and_content` compares answers, `content`, `details`
  and `find` over seeded random requests, ids in either order.
- **The change log keeps the form it was given** (the group's payload is moved, not rewritten), and a replica applies it
  through the same `Content::apply`. `diff` and `queryWrite` still produce the object form.
- **Applied column by column** (`Side::set_columns`): a key's column is looked up once, no map per id. No typed or borrowed
  parse: the request is still read as a JSON value first, and that already costs less than the object form's (measured in
  `benchmarks/results/columnar-payload-20261205.md`).
- **No columnar `unset`**: `unset: {nodes: {ids: [...]}}` is a valid object form (the id `ids`), so a list there cannot tell
  the forms apart without a marker; `dropKeys` covers the bulk case. Binary encodings (ADR 0019 step 5) stay open.

## Addendum (2026-12-24): D1, scene differences (#226, provisional)

- The operation is `sceneDifference`. In a session it takes `from`, the version the client holds; without `from` it
  answers the whole scene. The session keeps the texts of the scene it last answered this way (about the size of the
  scene's JSON; `memory` part `sceneHeld`, `release` takes it). Without a session it takes `snapshot`, and `base` (the
  earlier snapshot) with `from`.
- A version is `revision`, `layoutVersion` and a digest of the scene's text. The two numbers alone do not name a scene:
  content shown in it can change under them, and after a lost answer the client may hold an older scene with the same
  numbers. A `from` other than the held version is refused (`reason: "otherVersion"`, before any layout is made);
  `applySceneDifference` refuses a difference whose `from` is not what the client holds.
- Nodes, routes, ports, labels and boundary crossings are compared by id (labels by kind and id, crossings by edge,
  container and ordinal). A changed element is sent whole. Every other field of the scene is sent whole when it differs.
- **No difference of the columns (`SceneColumns`).** A render-only client is a JSON client (backend-only mode: the
  backend answers JSON), and the columns are positional: nodes, routes, parents and offsets are indices, so one added node
  renumbers columns that did not change. A client that draws from columns makes them of the applied scene
  (`columnsOfScene`), which gives the same columns as the whole scene (tested).
- Not built: an edit that answers its difference directly (an edit with `scene: false`, then `sceneDifference`, takes two
  messages) and display `fields`.
- **The whole scene when the difference is not shorter (#1233, 2026-12-25).** When the text of the difference would be at
  least as long as the scene's, the answer is `{from, to, scene, reason: "differenceNotSmaller"}`. The choice is by length
  alone, so it is the same on every platform. The scene's length is the sum of the texts made for the version anyway; the
  difference is written into a counter that keeps nothing and stops at that length. `from` stays in the answer so that
  `applySceneDifference` refuses a late answer as it does a late difference; the next request names `to`, as always.
- **The kept scene counts in the byte cap (#1233).** In `crate::cap`'s model: 48 bytes, key and text per element of the
  compared lists, name and text per other field. A request whose kept scene would take a capped session over `maxBytes`,
  and make it larger than it was, is refused as `{error: "tooLarge", bytes, cap, held}`; the scene held before stays, and
  a layout deferred until this request is not made. Refusing was chosen over answering without keeping: every other request
  that would grow the session past its cap answers `tooLarge` (ADR 0045 6.1), and an answer that keeps nothing would only
  fail later, as `otherVersion` on the next request. The host can ask `scene`, release `sceneHeld` or raise the cap.

