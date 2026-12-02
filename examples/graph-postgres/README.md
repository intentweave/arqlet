# graph-postgres: an in-memory graph for views next to PostgreSQL (example, provisional, #282)

[`graph-store`](../graph-store/README.md) with a real database as the source: the graph of a source lives in PostgreSQL
tables, `createSourceCache` keeps a session per source and revision, and the example exercises the 0.13 features end to end
on a generated code-dependency-like graph (packages, modules, imports; no real data). It is for finding bugs and awkward
spots by using the features together, not an API and not a server. No performance figure is claimed here: nothing in this
folder is a measurement (`run.mjs` prints timings of the machine it runs on; a claim needs a results file in `benchmarks/`).

```sh
node packages/node/build.mjs --profile fast --features query        # the native engine with Cypher (or use the query WASM engine)
cd examples/graph-postgres && npm install && cd ../..               # pg (and PGlite, optional), for this example only
docker compose -f examples/graph-postgres/docker-compose.yml up -d  # PostgreSQL on 127.0.0.1:55432
export ARQLET_PG_URL=postgres://arqlet:arqlet@127.0.0.1:55432/arqlet
node examples/graph-postgres/run.mjs 50000                          # the flow, printed (modules: default 2000)
node --test examples/graph-postgres/graph-postgres.test.mjs         # the flow, asserted; skipped without ARQLET_PG_URL
```

`ARQLET_PG_URL=pglite:` (also the default of `run.mjs`) uses PGlite, PostgreSQL in WASM in memory: no Docker, same SQL
(`ARQLET_PG_MODULES` sets the test's size, `run.mjs [modules [viewNodes]]` the run's; the lens step lays out a view of `viewNodes` (default 1000) nodes, because a layout of 10 000 visible nodes already takes seconds; 
  `ARQLET_ENGINE=native|wasm` chooses the engine as in `graph-store`.
The folder has its own `package.json` and is not part of the pnpm workspace, so CI neither installs nor runs it.

## Files

- `db.mjs`: `connect(url)` (`pg` pool or PGlite) with `query` and `tx`; the schema (`nodes`, `edges`, `revisions`).
- `generate.mjs`: the generated graph (seeded), `load` (revision 1) and `publish` (a writer transaction: upserts, deletes,
  revision +1; a change moves the content key, an empty one only the number).
- `source.mjs`: the `GraphSource` over the tables, and the recursive-CTE traversal used as the twin of the Cypher one.
- `flow.mjs`, `run.mjs`, `graph-postgres.test.mjs`: the flow, its printout, its assertions.

## The flow (each step with an SQL twin is compared with it)

1. Tables are filled; the first `cache.use` reads the structure in one `REPEATABLE READ` transaction with the revision row.
2. `session.import(graph, {layout: 'defer'})` on a session of its own: layout pending, `details` says `layoutPending`.
3. Property-index queries (equality, range, `ORDER BY ... LIMIT`) on properties that are not loaded: the cache answers
   the demand with one `loadColumn` (one `SELECT` for the key); the same key again reads nothing.
4. A traversal `MATCH (a) WHERE id(a) = $s MATCH (a)-[:imports*1..3]->(b) RETURN DISTINCT id(b) AS i ORDER BY i` with
   `overBudget: 'answer'`, against `WITH RECURSIVE` over the edge table: the id lists must be equal. The start is a stage of its
   own on purpose: in the one-pattern form with `WHERE id(a) = $s` the engine expands from every node first, and a budget cuts
   it off before a late start (the step "inline start under a budget" prints that; reported as a finding in the pull request).
5. `neighbourhood`, `details` (properties by demand) and `find` with `key`, compared with SQL.
6. A revision without change (same content key, new number: refreshed from `latestKey` alone, no structure read), a revision with
   change (`how: 'diff'`, the new node found, traversal equal to SQL again), and `diff(undefined, {revisionKey})`.
7. Six reads in parallel on one session, equal to the same reads in sequence.
8. Cancel by `AbortSignal`, before the call is sent and while a wide traversal runs.
9. A lens switch: a view controller on the session hides one kind of edge, then the other, and `focus`es a node.
   ("Lens" here means the edge-kind filter of `filter({edgeKinds})`; there is no separate lens API.)

## Notes for adapters

- `loadProperties` and `loadColumn` read the latest rows only and throw for another revision (the contract allows it).
  A store that keeps history would read `as of`.
- Apache AGE: the image in `docker-compose.yml` is PostgreSQL with AGE installed, so the tables work in it, but this example
  neither loads nor queries an AGE graph, and no Neo4j adapter is included; the `GraphSource` interface is the same for
  them (three methods; `latestKey`, `loadColumn`, `listKeys` optional). Not done, not tested.
- What was and was not run when this was written is in the pull request.
