# ADR 0031: An in-memory graph for views: a session cache next to the host's database

Date: 2026-11-29.
Status: proposed. Provisional; umbrella of #276. Builds on [ADR 0023](0023-primary-store-replicas-and-change-stream.md)
(primary store, change stream, content R1, memory R7, sessions as a cache item 9), [ADR 0019](0019-engine-interface.md)
(sessions), [ADR 0021](0021-cypher-query-layer.md) (`GraphStore`, read-only queries), [ADR 0024](0024-concurrent-sessions-in-a-backend.md)
(admission by `estimate`), [ADR 0030](0030-native-node-adapter.md) (`@arqlet/node`, shared sessions).

Parts: #277 (`diff`: a revision becomes a patch; PR #290, ADR 0023 addendum), #278 (demand protocol for properties),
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
- **A caller can ask for a minimum** (`minRevision`, numbers): a read that must see its own write is refused with the
  error `stale` when the source (a lagging replica) is behind, never answered from older data.
- **What `loadRevision` returns is what counts.** The revision it reports is the one it read (the database may be ahead of
  `latestRevision` by then); the cache records that one. Revisions the cache has not seen, between two reads, are
  skipped: the diff goes from what the session holds to what was read.
- **Stale handling stays as in the project rules.** Results are tied to the session's snapshot revision and layout
  version; an edit for a revision the view moved past is refused by the engine; a result computed before a refresh is
  never applied after it. Nothing here weakens that.
- **Properties belong to their revision.** `loadProperties(source, revision, ids, keys)` names the revision; a refresh
  that does not bring a new complete `payload` releases the loaded properties (they would describe the old revision),
  and they are asked for again.
- **A failed refresh drops the session.** A half-applied change is never kept: the session is closed and the next use
  loads the source again.

### 4. Memory: budget, eviction, recovery

- **A budget per process** (`budgetBytes`), counted in the engine's estimated heap bytes. Admission uses
  `session.estimate({op: 'import', graph})` before the import (ADR 0024 C3); after it, `session.memory().total` replaces
  the estimate. A source whose estimate alone exceeds the budget is refused (`tooLarge`).
- **Eviction is least recently used among idle sources**; a source with a call running is never evicted. When nothing is
  idle and the room is short the load is refused (`budget`): the host decides (queue, another pod).
- **WebAssembly never gives linear memory back** (ADR 0023 item 8): with the WASM engine one worker per source
  (`openEngine`/`closeEngine`) makes eviction return the memory; one shared WASM engine only bounds the live heap. The
  native engine frees on eviction. Native resident memory can be up to 3 times the counted heap (macOS, ADR 0024): leave
  headroom.
- **Recovery is a reload** (#250): an evicted or lost session is loaded again from the host's source at its latest
  revision; the view state the client holds (lean snapshot, bookmark) continues from there. Warm start from a stored
  snapshot (#279, below) shortens it; it does not change it.
- **Estimates are calibrated, not guaranteed** (`benchmarks/results/memory-estimate-20261127.md`). Only `import` is
  admitted by estimate; the growth of a refresh is measured after it and evicts idle sources if the total no longer fits.

### 5. Where each piece lives

| Piece | Lives in | Status |
|---|---|---|
| Graph, patches, content, change log, `estimate`, `memory`, `release` | core / `runtime` (sessions) | on main |
| `diff` (revision to patch) | `runtime`, `session.diff` in engine-client | #277, PR #290 |
| In-place `changeNodes`/`changeEdges` | `model` patch, `runtime` | #292 (open) |
| Demand protocol (what properties are missing) | `runtime` answers it, host loads | #278 (open) |
| Cypher writes as patches | `query-cypher`, `runtime` | #288 (open) |
| `GraphSource` contract, `createSourceCache` (per-source session, refresh, budget, eviction, serialization) | `packages/engine-client` (JS, no I/O of its own) | this ADR, provisional |
| Reading the database (files, PostgreSQL, AGE) | host adapter implementing `GraphSource` | `examples/graph-store` (files); AGE #282 |
| Sticking sources to pods, snapshot store | host (routing, object storage) | #279 (open) |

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
  and says so. Without `session.diff` (main before #290) every new revision is an import, and the view state of that
  source (open groups, pins, positions) starts over: correct, not calm. Nothing in the cache needs changing when #290 lands.
- **#278 (demand).** Until the engine reports what is missing, the host drives it: `cache.properties(source, ids, keys)`
  loads exactly the (id, key) pairs not yet loaded through `loadProperties` into the session's content (R1) and records
  them. Cypher and `details` do not yet ask by themselves; a host calls `properties` before a query that reads a key.
  When #278 defines the engine's answer (missing keys and ids), the cache will read it and call the same
  `loadProperties`, so adapters do not change.
- **#279 (pods, warm start).** Not implemented. The cache has no snapshot store yet. The plan: `exportSnapshot` plus
  `content` on eviction or per revision into shared storage, `load` on a restarted pod instead of the import
  (`session.recycle` already moves such state between engines). Sticking is routing in the host (consistent hashing on the
  source id); each pod runs one cache with its own budget.
- **#292 (`changeNodes`/`changeEdges`).** `diff` then stops rewriting subtrees; nothing in the cache or the adapter depends on it.

### 8. Not decided here

- A partly loaded structure (only if one source's structure does not fit after #262, the interned ids).
- Measurements: this ADR claims no speed. Diff against reload and warm start against import at 100k to 1M nodes are
  measured by #277 and #279.
- Whether the cache moves into the facade package `arqlet` (it is only in `@arqlet/engine-client` while provisional).
- A byte budget per tenant and access control (ADR 0023 item 9 applies: filter properties by key before they reach a session).
