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
3. **A new revision arrives.** The folder gets revision 4 (one service and one call added). The next request sees that
   `latestRevision` moved and refreshes: by `session.diff` where the engine-client has it (#277, PR #290), otherwise by
   importing the revision again (`how: 'import'` in the output; the view state of the source starts over). The change is
   found by id, not by the host.
4. **Eviction.** The budget is one and a half sources. Asking for `billing` evicts the idle `orders` (least recently used),
   whose session is closed.
5. **Reload.** Asking for `orders` again loads it at revision 4 and evicts `billing`.

## What it depends on

- `session.diff` (#277): feature-detected. On a build of engine-client without it the example works and says `import`. The
  `diff` path of the cache is tested with a fake engine only; run it against the real one once #290 is on main.
- The demand protocol (#278) is not in the engine: `cache.properties` is driven by the host, which calls it before a query
  or `details` that reads a key.
- Warm start and pods (#279): not shown, not built.
- With the WASM engine the one shared engine never gives linear memory back, so eviction bounds the live heap, not the
  module's memory; use `openEngine`/`closeEngine` (one worker per source) or `@arqlet/node` for that.

## What a database adapter implements

The three methods of `GraphSource` (types: `packages/engine-client/source-cache.d.ts`); the cache and the engine need nothing else:

| Method | File source | PostgreSQL / Apache AGE |
|---|---|---|
| `latestRevision(sourceId)` | reads `LATEST` | a revision counter, `max(updated_at)` or a hash of a version column; one cheap row |
| `loadRevision(sourceId)` | reads `rev-N.json` | nodes and edges of the source in one consistent read (one transaction or snapshot), with the revision it read; the graph in the import's shape (`id`, `kind`, `label`, `parentId`; edges `id`, `source`, `target`) |
| `loadProperties(sourceId, revision, ids, keys)` | filters `rev-N.props.json` | `SELECT ... WHERE id = ANY($1)` for the keys asked, as of that revision (an error when the revision is gone reaches the caller of `properties`; the next `use` refreshes the source) |

Mind that: the revision must be the one actually read (not the one asked for), the structure must be complete, and an
adapter does not retain what it returned. Cypher writes (#288) will produce patches that the host writes to its database
in its own transaction; the cache then sees the new revision like any other.
