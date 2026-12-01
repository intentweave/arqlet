# ADR 0031: An in-memory graph for views: a session cache next to the host's database

Date: 2026-11-29.
Status: proposed. Provisional; umbrella of #276. Builds on [ADR 0023](0023-primary-store-replicas-and-change-stream.md)
(primary store, change stream, content R1, memory R7, sessions as a cache item 9), [ADR 0019](0019-engine-interface.md)
(sessions), [ADR 0021](0021-cypher-query-layer.md) (`GraphStore`, read-only queries), [ADR 0024](0024-concurrent-sessions-in-a-backend.md)
(admission by `estimate`), [ADR 0030](0030-native-node-adapter.md) (`@arqlet/node`, shared sessions).

Parts: #277 (`diff`: a revision becomes a patch; ADR 0023 addendum, on main), #278 (demand protocol for properties),
#279 (sources stuck to pods, warm start), #292 (in-place `changeNodes`/`changeEdges`), #288 (Cypher writes as patches), #250
(session recovery), #262 (interned ids; `arqlet_model::ids::IdIndex` is on main). Applications: #282 (Apache AGE adapter,
0.13), #283 (Intentweave reference integration).

## Context

Hosts keep their graph in a database (PostgreSQL, Apache AGE, files) and want views of it: layouts, overviews, communities,
queries. Without a runtime cache each view is a full read and a full import; without a delta concept (change data capture)
nothing downstream can be incremental. The engine already has the parts: resident sessions that keep the graph and its
layout, a content store beside the snapshot, patches with a change log, memory accounting and an estimate before a request
runs. What is missing is the statement of what the whole is, and the contract between it and the host's database.

## Decision

### 1. What it is

The session, used as a **cache per source** (and revision) next to the database. It gives a host:

- **Structure always complete in memory**: ids, parents, edges, kinds, labels, memberships of one source. Every view,
  overview, community partition, layout and scene is derived from it without a database read. The structure is never
  loaded in part (see 8).
- **Properties on demand**: the (much larger) details are loaded per key and id set by the host when something needs
  them (#278) and live in the session's content (R1). They belong to the revision they were loaded for.
- **Revisions as patches**: the host hands over a new revision, the session finds the change by id (`diff`, #277) and
  applies it as one logged change through the incremental patch path, so layouts stay continuous, replicas follow the
  change log, and nothing is reloaded.
- **Read-only queries and derived results** over graph and properties (Cypher, ADR 0021; `details`, `find`, `trace`).
- **Lean snapshots** to hand to browsers (the deployment modes of `CLAUDE.md` do not change).
- **Eviction by bytes**, native (`@arqlet/node`) and WASM.

### 2. What it is not

- **Not a database.** No persistence, no transactions, no recovery log of its own: the database is and stays the source
  of truth, and losing a session loses nothing but time (see 4).
- **One writer per source.** Calls for a source run one after the other (the session's queue, and the host adapter's
  per-source serialization). No concurrent writers, no multi-master, no replication between servers (replicas of the
  change stream, ADR 0023, are read-only followers of one primary session).
- **Cypher writes (#288) only produce patches.** The store (`GraphStore`) stays read-only; a write query yields a
  `GraphPatch` and a payload delta that the host applies (and writes to its database, in its own transaction). The
  session never writes to the database.
- **No I/O in the core.** The core and `runtime` stay pure and synchronous; reading the database, object storage or Redis
  is the host's adapter (`GraphSource`).

### 3. Revisions and consistency

- **The host's store numbers revisions.** A revision is the host's number (or text: a hash, `max(updated_at)`); the engine
  keeps its own `revision`/`layoutVersion`/change-log `sequence` for the view and the log. The source cache keeps the
  host's revision beside them and compares it by equality: `latestRevision(source)` differs from the resident one, so
  the session is refreshed. Equality, not order, so a restored or rolled-back database converges too (`diff` is
  state-based, direction does not matter).
- **A caller can ask for a minimum** (`minRevision`, numbers only; with text revisions it is the error `type`): a read that
  must see its own write is refused with the error `stale` when the source is behind, never answered from older data. The
  check is made before the session is changed, so a refused call moves nothing.
- **Lagging replicas.** A source whose latest revision is a lower number than the held one is not applied (`how: 'behind'`,
  the held revision is served and flagged); `allowRollback` applies it (a restored database, where equality is the rule).
  Text revisions have no order: only equality is used, and a lagging text-revision replica cannot be told from a newer one.
- **What the cache guarantees and what the engine does.** The cache: calls for a source run one after the other, a
  `minRevision` call is refused before anything changes, a lower revision is not applied by default, properties loaded for
  one revision are never kept for another. The engine: a change for a snapshot the view has moved past is refused
  (revision and layout version), and `diff` is all or nothing. The cache does not make reads of the database consistent:
  `loadRevision` must be one consistent read.
- **What `loadRevision` returns is what counts.** The revision it reports is the one it read (the database may be ahead of
  `latestRevision` by then); the cache records that one. Revisions the cache has not seen, between two reads, are
  skipped: the diff goes from what the session holds to what was read.
- **Stale handling stays as in the project rules.** Results are tied to the session's snapshot revision and layout
  version; an edit for a revision the view moved past is refused by the engine; a result computed before a refresh is
  never applied after it. Nothing here weakens that.
- **Properties belong to their revision.** `loadProperties(source, revision, ids, keys)` names the revision; a refresh
  that does not bring a new complete `payload` releases the loaded properties (they would describe the old revision),
  and they are asked for again.
- **When a refresh drops the session.** When its state is unknown: an import that failed, a payload or release that failed,
  or a call that threw (a trap). The session is closed and the next use loads the source again. A refused `diff` (validation,
  expectations) changed nothing and the session stays, at its old revision, while the error reaches the caller.
- **Bounded imports re-import; the engine says which are bounded.** The engine's diff compares with the source graph the
  session kept, which for a bounded import (`sourceBounded` in the snapshot: nodes were dropped, as for a flat graph over the
  limit) is the selection, and it answers such a diff as not expressible: the cache imports. A hierarchical graph with a level
  of detail collapses containers instead, keeps the whole source graph and is refreshed by `diff` at any size. The cache no
  longer decides this by a node count (#305 corrects the rule it had since #293).

### 4. Memory: budget, eviction, recovery

- **A budget per process** (`budgetBytes`), counted in the engine's estimated heap bytes. Admission uses
  `session.estimate({op: 'import', graph})` before the import (ADR 0024 C3); after it, `session.memory().total` replaces
  the estimate. A source whose estimate alone exceeds the budget is refused (`tooLarge`).
- **Eviction is least recently used among idle sources**; a source with a call running or queued is never evicted (so a queue
  behind a source does not evict it and reload it). After a call the session is measured again (it may have grown) and idle
  sources are evicted if the total is over. `close()` refuses new calls and waits for loads under way. When nothing is
  idle and the room is short the load is refused (`budget`): the host decides (queue, another pod).
- **WebAssembly never gives linear memory back** (ADR 0023 item 8): with the WASM engine one worker per source
  (`openEngine`/`closeEngine`) makes eviction return the memory; one shared WASM engine only bounds the live heap. The
  native engine frees on eviction. Native resident memory can be up to 3 times the counted heap (macOS, ADR 0024): leave
  headroom.
- **Recovery is a reload** (#250): an evicted or lost session is loaded again from the host's source at its latest
  revision; the view state the client holds (lean snapshot, bookmark) continues from there. Warm start from a stored
  snapshot (#279, below) shortens it; it does not change it.
- **Estimates are calibrated, not guaranteed** (`benchmarks/results/memory-estimate-20261127.md`). Only `import` is
  admitted by estimate (where the estimate fails, 2 KiB per node and 512 B per edge are admitted and counted in `estimateFailures`);
  the growth of a refresh or a callback is measured after it and evicts idle sources if the total no longer fits.

### 5. Where each piece lives

| Piece | Lives in | Status |
|---|---|---|
| Graph, patches, content, change log, `estimate`, `memory`, `release` | core / `runtime` (sessions) | on main |
| `diff` (revision to patch) | `runtime`, `session.diff` in engine-client | #277, on main |
| In-place `changeNodes`/`changeEdges` | `model` patch, `runtime` | #292 (open) |
| Demand protocol (what properties are missing) | `runtime` answers it, host loads | #278 (provisional, ADR 0023 addendum) |
| Cypher writes as patches | `query-cypher`, `runtime` | #288 (open) |
| `GraphSource` contract, `createSourceCache` (per-source session, refresh, budget, eviction, serialization) | `packages/engine-client` (JS, no I/O of its own) | this ADR, provisional |
| Reading the database (files, PostgreSQL, AGE) | host adapter implementing `GraphSource` | `examples/graph-store` (files); AGE #282 |
| Sticking sources to pods, snapshot store | host (routing, object storage); the cache's `loadSnapshot`/`saveSnapshot` seam | #279 (pods open), #305 (warm start, provisional) |

Addendum (#354, provisional): a refresh that finds nothing changed. `diff` compares rows in step and a payload row by row,
so its cost is reading the revision and one pass of comparisons, not a table of every id. A host that can key the content of a
revision (a content hash, or per-row digests rolled up) passes it as `SourceRevision.key` (and, to avoid even reading, as
`GraphSource.latestKey`); the cache then neither reads, compares nor sends a revision whose key is the held one, and tells the
engine the key (`revisionKey`) so that a host talking to the engine directly can `diff` by key without a graph. The key must
identify the complete content (structure and the properties sent with it); a revision number is no substitute unless it does.

### 6. The host adapter contract (`GraphSource`, provisional)

Three methods, all asynchronous, no engine types: `latestRevision(sourceId)` (cheap), `loadRevision(sourceId)` returning
`{revision, graph, payload?}` (the structure complete, as an import takes it; `payload` the complete properties when
the host wants them loaded eagerly) and, optional until #278 lands, `loadProperties(sourceId, revision, ids, keys)`. The
types are in `packages/engine-client/source-cache.d.ts`. A database adapter maps the three to queries; it never sees a
session. The cache around it (`createSourceCache`) does what is common: first load, refresh (`diff` where `session.diff`
exists, otherwise an import again, reported as `how: 'import'`), serialization per source, budget and eviction.

### 7. What depends on the other parts, and the stub

- **#277 (`diff`).** The cache calls `session.diff(graph, {payload, apply: true})` when the session has it. An answer that is
  `empty` or applied counts as `diff`; one that is not expressible (ports, buses, constraints) falls back to an import
  and says so. Without `session.diff` (an older engine-client or engine) every new revision is an import, and the view state of that
  source (open groups, pins, positions) starts over: correct, not calm.
- **#278 (demand).** The engine reports what is missing (ADR 0023 addendum, "the demand protocol"). A source with
  `loadProperties` and no `payload` is imported in on-demand mode (`payload({loaded: {}})`); `cache.query`, `cache.details` and
  `cache.find` run the request, and when the engine answers a demand the cache loads the columns (by ids, by `loadColumn`, or
  by listing the ids of the kinds with a structure query) and rows (`keys: null`) through `loadProperties`, tells the session
  what was loaded and repeats, up to `maxRounds` (error `demand` beyond). A demand refused for its size is returned as the
  answer. The record is the engine's, per revision: a refresh by `diff` without a payload releases what was loaded; an import
  starts over. `cache.properties(source, ids, keys)` stays for loading ahead of a read and marks what it loaded. A
  `loadProperties` error for a revision that is gone reaches the caller; the next `use` refreshes. The cache has no
  guarantee about the *rows* a database returns for a key it does not have: an element without a value is read as absent
  after the load (that is what the mark says).
- **#279 (pods, warm start).** Warm start is built (#305, provisional): the optional `GraphSource.loadSnapshot` and
  `saveSnapshot`, a record made by `createSnapshotRecord` (whole snapshot, revision, options, limit, measured bytes, digest),
  the cache starting from it with `how: 'snapshot'` and catching up by `diff`, falling back to an import with a counted reason
  (`stats().snapshots.rejected`). Integration guide, "Warm start from a stored snapshot"; measurements in
  `benchmarks/results/warm-start-20261129.md` (1M nodes: engine `load` 0.67 s against `import` 5.6 s; end to end in a Node host
  2.1 to 2.5 s against 12.7 s). Not built: sticking sources to pods, which is routing in the host (consistent hashing on the
  source id; each pod runs one cache with its own budget), and the loaded properties are not part of the record.
- **#292 (`changeNodes`/`changeEdges`).** `diff` then stops rewriting subtrees; nothing in the cache or the adapter depends on it.

### 8. Not decided here

- Deferred layout (#294, ADR 0029 addendum), decided by the owner: `createSourceCache` puts each session in the engine's
  on-demand layout mode by default (`layoutMode: 'onDemand'`; feature-detected, an engine without it keeps a layout per
  patch; `layoutMode: 'immediate'` opts out). A refresh by `diff` updates the graph and leaves the layout pending: an idle
  source costs no layout, several revisions are laid out once, and the first request that needs the drawing makes it (a
  host that reads the scene of a refreshed source pays the layout there, not at the refresh).

- Default level of detail for a large hierarchical source: where a source has more nodes than `importLimit` (default
  `MAX_VIEW_LIMIT`, 10000) and at least one node with a `parentId`, the cache imports with
  `options: {levelOfDetail: {nodes: limit}}`, so the whole structure stays in the session (containers collapsed in the view,
  no `sourceBounded`, `diff` and `changeNodes` keep working) instead of the engine's `limit` dropping nodes. A caller's
  `importOptions` replaces the default as a whole (`{}` opts out); flat and small sources are imported as before. The stored
  snapshot's `options` are the ones used, so a warm start checks against them.

- A partly loaded structure (only if one source's structure does not fit after #262, the interned ids).
- Measurements: this ADR claims no speed. Diff against reload is measured by #277; warm start against import at 100k and 1M
  nodes by #305 (`benchmarks/results/warm-start-20261129.md`, one machine under load: ratios, not absolute times).
- Whether the cache moves into the facade package `arqlet` (it is only in `@arqlet/engine-client` while provisional).
- A byte budget per tenant and access control (ADR 0023 item 9 applies: filter properties by key before they reach a session).
