# graph-store: an in-memory graph for views next to a database (example, provisional)

The session as a cache per source (#276, [ADR 0031](../../docs/adr/0031-in-memory-graph-for-views.md)), over the simplest
"database" there is: a folder of revision files. It is the shortest code that shows the flow, not an API and not a
server. It is not a database either: nothing is persisted by the cache, the files stay the truth.

```sh
sh apps/playground/build.sh examples/fixtures/small.json   # builds packages/engine-client/arqlet.wasm (or use @arqlet/node)
node examples/graph-store/generate.mjs                     # writes examples/graph-store/data (git-ignored)
node examples/graph-store/run.mjs                          # the flow below
node --test examples/graph-store/graph-store.test.mjs      # the same flow, asserted
```

`ARQLET_ENGINE=wasm|native` chooses the engine; the default is `@arqlet/node` with its WASM fallback (the output says which ran).

- `generate.mjs`: two sources, `orders` (3 revisions) and `billing` (2), as `<source>/rev-NNNN.json` (`{revision, graph}`),
  `rev-NNNN.props.json` (the properties of that revision) and `LATEST`. Deterministic.
- `file-source.mjs`: the `GraphSource` of the example (`latestRevision`, `loadRevision`, `loadProperties`, plus `publish`
  to simulate a writer).
- `run.mjs`: the flow, on a copy of the folder.

## The flow

1. **Load and a view request.** `cache.use('orders', ...)` finds no session, reads the latest revision, estimates the import,
   imports it and keeps the session; the request gets the scene and a `find`. The same request again is `unchanged`: one
   cheap `latestRevision` read, no import.
2. **Properties on demand.** The structure is complete in the session; `cache.properties('orders', {nodes}, ['owner'])`
   reads the `owner` of two nodes from the "database" and puts them in the session's content. Asked again: nothing is read.
   **A query on a property not loaded (#278).** `cache.query('orders', 'MATCH (s:service) WHERE s.owner = $owner ...')`: the
   session answers a demand (the key `owner`, for the services it does not know yet), the cache loads it with one
   `loadProperties` call and asks again; the same query again reads nothing. Needs an engine built with the feature `query`
   (the query module of the WASM engine, `arqlet-engine-query.wasm`, is preferred; the step is skipped otherwise).
3. **A new revision arrives.** The folder gets revision 4 (one service and one call added). The next request sees that
   `latestRevision` moved and refreshes: by `session.diff` (#277: `how: 'diff'` in the output), or by importing the revision
   again where the diff cannot be used (`how: 'import'`; the view state of the source starts over). The change is
   found by id, not by the host.
4. **Eviction.** The budget is one and a half sources. Asking for `billing` evicts the idle `orders` (least recently used),
   whose session is closed.
5. **Reload.** Asking for `orders` again loads it at revision 4 and evicts `billing`.

## What it depends on

- `session.diff` (#277, on main): feature-detected, so an older engine-client or engine imports again and says `import`. The
  example test runs the real engine and asserts `how: 'diff'` for the new revision.
- The demand protocol (#278, ADR 0023 addendum): the engine says which properties a query, `details` or `find` needs;
  `cache.query` loads them. `cache.properties` loads ahead of a read.
- Warm start (#305): `precompute.mjs`, `warm-start.mjs`, `snapshot-store.mjs` below. Pods (#279): `pod-router.mjs`, `shared-snapshot-store.mjs`, `pods.mjs` below.
- With the WASM engine the one shared engine never gives linear memory back, so eviction bounds the live heap, not the
  module's memory; use `openEngine`/`closeEngine` (one worker per source) or `@arqlet/node` for that.

## What a database adapter implements

The three methods of `GraphSource` (types: `packages/engine-client/source-cache.d.ts`); the cache and the engine need nothing else:

| Method | File source | PostgreSQL / Apache AGE |
|---|---|---|
| `latestRevision(sourceId)` | reads `LATEST` | a revision counter, `max(updated_at)` or a hash of a version column; one cheap row |
| `loadRevision(sourceId)` | reads `rev-N.json` | nodes and edges of the source in one consistent read (one transaction or snapshot), with the revision it read; the graph in the import's shape (`id`, `kind`, `label`, `parentId`; edges `id`, `source`, `target`) |
| `loadProperties(sourceId, revision, ids, keys)` | filters `rev-N.props.json` (`keys: null`: every key) | `SELECT ... WHERE id = ANY($1)` for the keys asked (all, for `null`), as of that revision (an error when the revision is gone reaches the caller; the next `use` refreshes the source) |

Mind that: the revision must be the one actually read (not the one asked for), the structure must be complete, and an
adapter does not retain what it returned. Cypher writes (#288) will produce patches that the host writes to its database
in its own transaction; the cache then sees the new revision like any other.

## Warm start from a stored snapshot (#305, provisional)

```sh
node examples/graph-store/precompute.mjs                   # imports each source, stores <source>/snapshot.json.gz beside the data
node examples/graph-store/warm-start.mjs                   # the flow below, on a copy of the folder
node --test examples/graph-store/warm-start.test.mjs       # the same flow, asserted
```

- `snapshot-store.mjs`: a gzip file per source (written atomically); a database adapter keeps the same bytes in a `bytea`
  column or an object store. `withSnapshots(source, store)` adds `loadSnapshot` and `saveSnapshot` to a `GraphSource`.
- `precompute.mjs`: the writer's job: import the latest revision, make the record with `createSnapshotRecord` (revision,
  options, limit, measured bytes, digest), compress, store. Here a host could refine the layout first.
- `warm-start.mjs`: (1) precompute; (2) a cold cache starts from the snapshot (`how: 'snapshot'`, no read of the structure, the
  scene is byte for byte that of an imported session); (3) the database moved on: the snapshot is loaded, then caught up by `diff`;
  (4) `saveSnapshotAfterImport`: the first import of a source stores a snapshot for the next cache; (5) another `importOptions`:
  the record is not used, the source is imported, and `stats().snapshots.rejected` says `options`.

Rules, costs and what invalidates a snapshot: [integration guide](../../docs/integration-guide.md), "Warm start from a stored snapshot".

## Several pods (#279, provisional)

Process memory cannot be shared between pods, so a host scales the session cache by sticking each source to one pod and
sharing only the stored snapshots. No engine function is involved; it is host code, shown here in three small files.

```sh
node examples/graph-store/pods.mjs                         # the flow below (after generate.mjs)
node --test examples/graph-store/pods.test.mjs             # router, store and flow, asserted
```

- `pod-router.mjs`: `routeSource(sourceId, pods)` and `rankPods`: rendezvous hashing, a pure function of the source id and the
  names of the pods that are up. When a pod leaves, only its sources move (to the next pod by preference); when one joins, it
  takes sources from the others and nothing else moves. Every router with the same pod list agrees. Each pod runs the normal
  cache with `budgetBytes`: it admits a source by `estimate` (or the record's measured bytes on a warm start) and evicts the
  least recently used idle one by bytes.
- `shared-snapshot-store.mjs`: the store interface, `get(sourceId, {revision?})` and `put(sourceId, revision, record)` (returns
  `{stored, revision}`), with an in-memory and a shared-folder implementation. A put of an older revision never replaces a newer
  one, also when two pods put at once; a Redis script, a conditional write on an object store or an `ON CONFLICT ... WHERE`
  upsert implement the same rule (not shown here, not tested). After a database restore to a lower revision the store is stuck
  ahead: the adapter's `saveSnapshot` throws on the refused put (a counted save failure), and `reset(sourceId)` or
  `put(..., {replaceNewer: true})` is the explicit recovery. `withSharedSnapshots(source, store, {exact})` gives the cache its
  `loadSnapshot` and `saveSnapshot`.
- `pods.mjs`: three pods in one process: the writer stores a snapshot; the request for a source goes to its owner, which starts
  from the store (`how: 'snapshot'`, no read of the structure); the owner is removed and the next pod starts the source from the
  store; the owner returns (empty) and does too.

A record that does not fit is not applied: the cache imports instead and counts the reason (`stats().snapshots.rejected`). An
older record is brought to the database's revision by `diff` (or, with `exact: true`, not used at all); one ahead of the
database is refused (`ahead`).
