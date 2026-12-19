# e2e-store: an end-to-end harness with a reference storage adapter (example, provisional)

A Node host, an SQLite store and the engine, run against each other (#607, [ADR 0042](../../docs/adr/0042-storage-adapter.md),
[ADR 0043](../../docs/adr/0043-partial-graph-sessions.md)). The store answers the engine's block demands from SQL; the host
plays a backend: it opens a scope, answers demands, expands, pages a hub and evicts under a budget. It is the shortest code that
shows the flow and checks it. It is not a product, not a server, and no performance is claimed or measured.

```sh
sh apps/playground/build.sh examples/fixtures/small.json   # builds packages/engine-client/arqlet.wasm (or build @arqlet/node)
node examples/e2e-store/run.mjs                            # everything; ARQLET_ENGINE=wasm|native chooses the engine
node --test examples/e2e-store/scenarios.test.mjs          # only the acceptance scenarios of the structure
node --test examples/e2e-store/payload.test.mjs            # only the payload scenarios (display fields, queries with rows)
node --test examples/e2e-store/writes.test.mjs             # only the write scenarios (commit protocol, refresh)
node --test examples/e2e-store/ingest.test.mjs             # only the ingest and delta scenarios (build buffer, row export and diff)
node --test examples/e2e-store/concurrent.test.mjs         # two processes writing one database file
node examples/e2e-store/lens-latency.mjs GRAPH.json CASE   # lens latency against the store (a measurement, not a test; see below)
E2E_REQUIRE_VIEW_LIMIT=1 node examples/e2e-store/run.mjs   # the viewLimit scenario must run and fail without the capability
```

The `viewLimit` scenario needs the early refusal and `layout: 'defer'` of #609. Without them it is skipped, with the reason, unless
`E2E_REQUIRE_VIEW_LIMIT=1` is set: then it runs and fails. CI must set the variable once #609 is merged, so that the skip cannot hide a regression.

The payload scenarios with a query need an engine with the cargo feature `query` (`sh apps/playground/build.sh` builds the WASM module
`arqlet-engine-query.wasm`, which the harness loads; with `ARQLET_ENGINE=native` the native module must be built with
`node packages/node/build.mjs --features query`). Without it they are skipped, with the reason, unless `E2E_REQUIRE_QUERY=1` is set: then they fail.
The display-field scenarios need no feature.

Plain Node 24 (`node:sqlite`, no npm dependencies). The engine is `@arqlet/node`: the native module when it loads, else its WASM
fallback. CI runs it on the WASM engine that `build.sh` built.

## Parts

- `generate.mjs`: a deterministic synthetic graph for a seed. It has cycles (a triangle and a ring), self-loops, parallel edges
  (same ends, another kind, both directions), unresolved edges (the target is not in the store), edges with no target, a chain of
  12 containers with a leaf, a kind with 154 members (`tag`: 150 and 4 odd ids; asserted in `adapter.test.mjs` and the paging scenario) whose ids sort differently as UTF-8 bytes than as UTF-16 (the engine's cursors
  are in byte order), and a hub with about 100 neighbours. Edge ids are shuffled over the edges, so one node's edges are spread over the id order.
  `properties: true` adds JSON properties to some nodes and edges, as a function of the id (the structure, the counts and the ids stay as they are, and so does
  the graph without the option): `fn` nodes have `owner` (two thirds) and `loc` (half), `type` nodes `owner`, `calls` edges `since` and `uses` edges `note`;
  the others have none. The edges have no property named `weight`: the payload reserves it (with `id`, `kind`, `label` and `parentId`) and refuses it as a key.
- `store.mjs`: `entities` (id, kind, label, parent, properties as JSON) and `relationships` (id, source, target or null, kind,
  properties as JSON), and the indexes the demands read: children by `(parent, id)`, a kind's nodes by `(kind, id)`, edges by
  `(source, id)` by `(target, id)` and by `(kind, id)`. A trigger on every insert, update and delete moves `revision()` by one.
- `adapter.mjs`: `createAdapter(store).answer(demands, {revision})` answers `demand.blocks` as `referenceBlocks` does from a whole
  graph, from SQL: adjacency blocks (both directions, with `counts`, `missing`, ancestors and, on request, children with `childCounts`)
  and kind blocks (`kindCounts`, `byKind` in byte order, `limit`, `after`, `more`). Hub paging needs nothing else from the adapter:
  the engine pages by edge id inside the hub's complete adjacency and then demands only the page's members; the adapter's part is a
  complete certified block for the hub and the revision, which it will not mix: a host that expects another revision than the
  store's gets `{ok: false, error: 'stale'}` instead of blocks. A call reads under one transaction, so its blocks are of one revision.
  `answerPayload(demand, {revision})` answers the engine's payload demand (`{columns, rows, round}` of a scope or scene answer with `fields`, or of a query on a
  session with `payloadBudget`) from the JSON `properties`: a column is a key of the nodes or edges of some kinds or ids (`json_extract`, by the kind and id
  indexes), a row is every property of some ids, minus the keys the payload reserves. The answer is `{ok, revision, set, loaded}`, to be given to
  `session.payload`; a key with no value is left out of `set` and marked loaded, so the engine reads it as null. One transaction, and a stale revision is refused as for blocks.
- `continuation.mjs` and `host.mjs`'s `queryContinued` (ADR 0052, provisional): the store's `continue` runs a "reach" step plan as one recursive query, and the host loop runs the engine's `demand.continue` in it
  (`continuation.test.mjs`, acceptance 6 to 13, expected rows from `reachOracle`); a host without the capability loads blocks.
- `host.mjs`: opens the engine; `World` keeps the graph the store was loaded from beside the store (writes go to both); `Pair` runs
  every step on two sessions of `@arqlet/engine-client`, one over the adapter and one over `referenceBlocks` on the whole graph,
  through `openScopeWith` and `expandScopeWith`, and compares the answers, the exported snapshot (members, edges, stubs, boundary,
  completeness) and the scene.

## The oracle (`oracle.mjs`)

An independent walk over the graph the store was loaded from (never the engine, never the adapter): the members of a neighbourhood (BFS
with hops, direction and edge kinds), a subtree (descendants to a depth) and a labels scope (a path runs over nodes of the kinds only),
the edges among them, and the cut (every edge with exactly one member end, once, with the member's side, the kind of end, and counts per
member, side and end), as ADR 0043 states them. The scenarios assert the adapter session's members, edges, boundary and `boundaryCounts`
against it, including cycles, self-loops and parallel edges, and the `kindCounts` of the store's kind blocks against the graph and SQL `COUNT(*)`.
The `Pair` comparison (adapter session against `referenceBlocks` session) stays: it tests the adapter, the oracle tests the engine's semantics.

## Acceptance scenarios (`scenarios.test.mjs`)

Written before the adapter. The expected result is never read from the adapter: it is what the same requests give over
`referenceBlocks` on the whole graph, and, where ADR 0043 says an expansion equals opening the larger scope at once, the larger scope
opened on the whole graph (with `layout: 'fresh'`, the scene byte for byte).

- Neighbourhood: open, expand the frontier (equals the larger scope opened at once), direction and edge kinds, cycles, self-loops and
  parallel edges across the cut; every kind of open end (stub, unresolved, no target).
- Subtree: one level per round, the cut by depth (`child` stubs), expansion by containment, a container with edges across its border.
- Labels: a kind, anchored with hops, `moreKinds`.
- Kind paging: 40 ids a page in byte order; the cursor of each demand is the last id of the page before.
- Hub paging: pages of 40 (hub a stub, hub a member) join to the unpaged expansion; `maxNew` refuses with its size and changes nothing.
- A stale cursor: a write lands below the cursor; a host that does not know, a host that knows, and a request without a revision are
  all refused and leave the session as it was; opening again at the new revision brings the new edge in the first page.
- Eviction: a node budget evicts the farthest members that are not pinned; evicting and expanding again restores the state;
  the declared scope is never evicted; a budget the declared scope does not fit in is refused.
- Refusals: `viewLimit` (a container with 10,100 children), `unknownAnchor`, `demandTooLarge`, `demandRounds`, and `blockMismatch`
  from a tampered answer (an edge, a count, a child, a kind-list id, a node dropped), each with nothing applied; a tampered
  expansion and blocks of another revision (`stale`) leave the session as it was.

- Refresh by diff (`refreshScope`, ADR 0043): store writes (a row added, one removed, a label changed, an edge moved) and a refresh give the
  oracle's members, edges and cut, with the counts of `diff` and `released` from the oracle's two states; a scope is `stale` for a host that knows
  the store moved, until it is refreshed; a torn block is `blockMismatch` and nothing is applied; `layout: 'defer'` on a session nothing has read leaves
  the drawing pending (`snapshot.layoutPending`, same `layoutVersion`) until the first read, which gives the oracle's members; a change outside the scope moves only the revision the session reads at (`changed: false`).

- Payload on demand and display fields (`payload.test.mjs`, ADR 0049 section 3). The scope is opened with `payloadBudget` and `fields` (keys per node and edge kind). The expected
  values are the graph's (`expectedFields` of the oracle, the members of `expectedScope`), and a second session over the whole graph, with the payload served from the graph, must
  draw the same scene.
  - Fields: the scene marks every key of a lens kind `missing` (no values; other kinds have no `fields`), the open answer demands exactly those columns, `answerPayload` answers them from SQL (equal to the
    answer computed from the graph), the host loads them with `payload {set, loaded}`, and the scene carries the values; a key with no value in the store is `null` and loaded, not missing.
  - A stale revision: the adapter refuses the payload and nothing is loaded; after `refreshScopeWith` the fields load at the new revision, including a new edge's `since`.
  - A budget: with a payload budget of a third of the loaded payload, the scene that reads the fields carries every value, the payload is then within the budget and something is evicted, the next scene
    marks the evicted fields missing again, the host is asked again and answers from SQL, and the structure is unchanged.
  - A query with rows over a scope with a budget demands its columns the same way (the host asks again with the `round` of the demand); the rows are the graph's (members from the oracle),
    a second ask on the loaded payload demands nothing, and under a small budget the rows are the same and the columns are demanded again.
  - Reserved keys: an edge `weight` is the payload's: the adapter never serves it (a row leaves it out, a column for it is refused) and the engine refuses it as a key.

`adapter.test.mjs` checks the parts: the generator (determinism, coverage), the revision, that every statement is answered from an
index (`EXPLAIN QUERY PLAN`), and the adapter's blocks against `referenceBlocks` demand by demand, and its payload columns and rows against the same answer computed from the graph.

## The write path (`writes.mjs`, `writes.test.mjs`; provisional)

`createWriter(store).commit(change, {expectedRevision, requestId})` is the commit of ADR 0042 section 5 over SQLite: one change (a `GraphPatch`
and a property `payload`) in one transaction, applied in the engine's order (changes, removals with the subtree and every edge that names a removed node,
additions). The revision moves by exactly one for the whole commit (the row triggers move it once per row; the commit sets it back to `before + 1`), and
stays when no row is written. A commit at another `expectedRevision` is `{ok: false, reason: 'conflict', current}`; a store constraint (a duplicate id, an unknown id,
a parent that is no node or lies inside the moved subtree, a reserved payload key) is `rejected` with the violations; both write nothing. Every commit has a
`requestId`, recorded in the same transaction: a retry of a commit whose answer was lost is `{ok: true, replayed: true}` and writes nothing, and
`commitStatus(requestId)` answers a host that timed out. The engine's own door stays shut: a scope session refuses `patch` (ADR 0043), so the host commits to
the store and brings the session to the new revision with `refreshScope`.

The scenarios (`writes.test.mjs`, run by `run.mjs`) take the expected state from outside the writer: the same patch given to a session over the whole graph (the store's rows must equal
its graph), the oracle's walk over that graph for the scope, and facts stated by hand. They cover: a mixed patch equal to the engine's, in one revision; commit, then
`refreshScope` equals the oracle (and the stale refusal in between); a commit outside the scope (`changed: false`); two writers (conflict, then success after reading
again); rejections (all or nothing); a lost answer and the retry; an empty change; a property change loaded as a display field after a refresh. Added by #837: `within` (ADR 0043, writes through a partial session): a change whose touched elements (the parents of nodes it adds, the nodes it changes and removes with their subtrees, the ends of every edge it adds,
changes or removes, and of the edges that go with a removed node, the elements it sets properties of) are not all members or stubs of the part is `{ok: false, reason: 'outsideScope', outside}` before it is applied,
nothing written, no request recorded (the allowed set in the scenario is the oracle's members and stubs, the expected `outside` lists are stated by hand or from the graph). Every commit is also logged by revision, and
`changesSince(revision, {limit})` is the feed of ADR 0042 section 5 (`{revision, changes: [{revision, origin, change}], more}`, `resync: true` when a write bypassed `commit` or the revision is ahead of the store); the scenario
applies the feed page by page to a replica session (`change` at its own sequence) and compares it with the store's rows, then reads the gap cases. Not covered: the writes of `queryWrite`
(a Cypher write gives the same change; it needs the cargo feature `query`), and a feed restricted to a part (the host refreshes its scope after the feed; a refresh that finds nothing in the scope is `changed: false`).

## Two processes, one file (`concurrent.test.mjs`, `concurrent-worker.mjs`; provisional)

The store opens a file in WAL mode with a busy timeout (`new GraphStore(file, {timeout})`; the schema is made only when the file has none), and `commit` takes `BEGIN IMMEDIATE`, so commits of several
processes serialize on SQLite's write lock. Two scenarios start real Node processes on one database file: both commit at the same `expectedRevision` (exactly one wins, the other is `conflict` with `current`, nothing of its change is written, and it
succeeds after reading again); and both run 100 read-modify-write commits each on a counter node at the revision they read, retrying on `conflict`, started at the same instant with a short pause between read and commit. The expected answers are
not the writer's: the counter must be 200 (a lost update would leave it short), the revision moves by exactly 200, the rows are the 200 nodes and edges the processes made (listed by hand), and the feed holds every commit once, in revision order, each
process's request ids in its own order, with the counter values 1 to 200 in revision order. The test fails when no conflict happened (the processes did not overlap). Not covered: crashes in the middle of a commit, a store other than SQLite.

## The store behind the playground backend (`sidecar.mjs`; provisional)

`python3 apps/playground/server.py --store GRAPH.json` (or `ARQLET_STORE_GRAPH`; opt-in, needs Node 24 on the path, `ARQLET_NODE` names another) starts `sidecar.mjs`: the adapter over an in-memory SQLite store loaded from the file, one JSON line in and one out
(`{op: 'info'}` and `{op: 'blocks', demands, revision}`; nothing else is forwarded). The backend serves it at `POST /api/store` behind the checks of its other endpoints (host, origin, JSON, body size, one message at a time, a time limit that restarts the sidecar);
without the flag the endpoint is 404. The page (`apps/playground/app.js`), in the split and the backend-only mode, asks `info` when it opens a scope; if the store holds the graph it shows (the same number of nodes, and of edges or of resolved edges) it reads the scope's blocks
from the store at the store's revision instead of answering from the whole graph. Scenarios: `StoreSidecarTest` in `server_test.py` (the blocks of the store equal `referenceBlocks` demand by demand, the same scopes open the same, a stale revision is refused, no flag is 404; skipped with the reason when Node or the sidecar is missing) and `storeScopeFlow` in
`ui-regression.mjs` (split and backend mode: the same scope from the store and from the graph; the store may know open ends of edges the engine's graph excludes, and nothing else differs). Not covered: writes through the backend, browser-only mode (it has no backend), a store other than the in-memory SQLite.

## Lens latency against the store (`lens-latency.mjs`; a measurement, provisional)

Not a test: it runs the phases of the in-memory lens baseline (open with `layout: 'defer'`, first scene, expand, evict) with the rounds answered by the adapter, and prints raw lines. The measurement, its machine, load and caveats are in
`benchmarks/results/store-lens-latency-20261219.md`; it needs a graph file outside the repository (`benchmarks/datasets`).

## Ingest and delta writes (`ingest.mjs`, `ingest.test.mjs`; provisional)

The host's side of ADR 0045 with the engine's row operations: `buildFromStore` reads the source rows from SQLite in id order and feeds a session through
`build.begin/append/seal` in batches (properties in the batch `payload`; only the resolved edges, since the seal, unlike `import`, refuses an edge with a missing end); `readRows` pages `exportRows` or `diffRows`; `RowStore` keeps the content hash of every
row it holds (`row_hashes`, the hashes the engine gave, never computed by the host) as the `base` of `diffRows`, and `writeDelta` writes the rows of an export or a diff
(add, change, remove) in one transaction and counts them. The scenarios: the ingest of a seeded source written back by pages equals the generator's resolved rows (the
engine's source graph has no unresolved or target-less edges), and other batch sizes give the same hashes; after edits (an add, a removal, a property change, a label
change, a re-parent) the diff against the stored hashes writes exactly the rows that differ between the old and new generator graph, and the store then equals the new
source; `rowsToChange` and `change` bring a session holding the old revision to rows and hashes equal to a session built from scratch, with the refusals a host sees (a stale
cursor, a read pinned to an old revision, a change at an old sequence) and a `tooLarge` build cap (the host's `buildFromStore` aborts the buffer; a larger budget then succeeds).
Not covered: sources above the view limit, scale or timing (no performance is claimed), resuming a partial build, memberships and graph-level data (not in the rows yet).

## Not yet, the next slices

- **Refresh by diff** (#585) is covered by scenarios (see below): after store writes `Pair.refresh` brings both sessions to the new revision, and the oracle and a scope opened afresh are the expected state.
- **Queries with demand** (#582, ADR 0044): a query on a scope session that loads its frontier from the store (`test.todo`): it needs an engine built with the cargo feature `query`, which the harness and its CI do not build.
- Binary file sets (ADR 0046). Writes and ingest are above (tabular `patch` and `payload`; the build buffer and the row delta); lens latencies against the store: see the last section.

## Findings the harness works around

- Fixed by #618: the typed `openScope` carries `budget`, there is a typed `evictScope`, and the typed answers keep `budget`, `scopeSize`,
  `evicted` and `absent`; the harness uses them (`Pair.open(scope, {budget})`, `Pair.evict`).
- `session.scene({fields})` returns the scene only: the engine's `demand` of that answer is dropped (the scope answers keep it). After an eviction the host derives the
  demand from the scene's `missing` lists (`demandOfScene` in `host.mjs`; the scenarios check that it equals the engine's demand of the open answer).
- The typed scope answers do not keep `payloadBudget` (the declaration says they do), so the harness does not assert it.
- The pending layout of a deferred scope answer is `snapshot.layoutPending` (typed in `session.d.ts`), not a field of the answer.
- `layout: 'fresh'` on an expansion does not keep the import's `options` (`appearance.openEnds`): the scene then differs from the
  larger scope opened at once with the option, so the comparisons of that kind open without it. ADR 0043 lists this as not built.
