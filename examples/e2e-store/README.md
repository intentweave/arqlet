# e2e-store: an end-to-end harness with a reference storage adapter (example, provisional)

A Node host, an SQLite store and the engine, run against each other (#607, [ADR 0042](../../docs/adr/0042-storage-adapter.md),
[ADR 0043](../../docs/adr/0043-partial-graph-sessions.md)). The store answers the engine's block demands from SQL; the host
plays a backend: it opens a scope, answers demands, expands, pages a hub and evicts under a budget. It is the shortest code that
shows the flow and checks it. It is not a product, not a server, and no performance is claimed or measured.

```sh
sh apps/playground/build.sh examples/fixtures/small.json   # builds packages/engine-client/arqlet.wasm (or build @arqlet/node)
node examples/e2e-store/run.mjs                            # everything; ARQLET_ENGINE=wasm|native chooses the engine
node --test examples/e2e-store/scenarios.test.mjs          # only the acceptance scenarios
E2E_REQUIRE_VIEW_LIMIT=1 node examples/e2e-store/run.mjs   # the viewLimit scenario must run and fail without the capability
```

The `viewLimit` scenario needs the early refusal and `layout: 'defer'` of #609. Without them it is skipped, with the reason, unless
`E2E_REQUIRE_VIEW_LIMIT=1` is set: then it runs and fails. CI must set the variable once #609 is merged, so that the skip cannot hide a regression.

Plain Node 24 (`node:sqlite`, no npm dependencies). The engine is `@arqlet/node`: the native module when it loads, else its WASM
fallback. CI runs it on the WASM engine that `build.sh` built.

## Parts

- `generate.mjs`: a deterministic synthetic graph for a seed. It has cycles (a triangle and a ring), self-loops, parallel edges
  (same ends, another kind, both directions), unresolved edges (the target is not in the store), edges with no target, a chain of
  12 containers with a leaf, a kind with 154 members (`tag`: 150 and 4 odd ids; asserted in `adapter.test.mjs` and the paging scenario) whose ids sort differently as UTF-8 bytes than as UTF-16 (the engine's cursors
  are in byte order), and a hub with about 100 neighbours. Edge ids are shuffled over the edges, so one node's edges are spread over the id order.
- `store.mjs`: `entities` (id, kind, label, parent, properties as JSON) and `relationships` (id, source, target or null, kind,
  properties as JSON), and the indexes the demands read: children by `(parent, id)`, a kind's nodes by `(kind, id)`, edges by
  `(source, id)` and by `(target, id)`. A trigger on every insert, update and delete moves `revision()` by one.
- `adapter.mjs`: `createAdapter(store).answer(demands, {revision})` answers `demand.blocks` as `referenceBlocks` does from a whole
  graph, from SQL: adjacency blocks (both directions, with `counts`, `missing`, ancestors and, on request, children with `childCounts`)
  and kind blocks (`kindCounts`, `byKind` in byte order, `limit`, `after`, `more`). Hub paging needs nothing else from the adapter:
  the engine pages by edge id inside the hub's complete adjacency and then demands only the page's members; the adapter's part is a
  complete certified block for the hub and the revision, which it will not mix: a host that expects another revision than the
  store's gets `{ok: false, error: 'stale'}` instead of blocks. A call reads under one transaction, so its blocks are of one revision.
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

`adapter.test.mjs` checks the parts: the generator (determinism, coverage), the revision, that every statement is answered from an
index (`EXPLAIN QUERY PLAN`), and the adapter's blocks against `referenceBlocks` demand by demand.

## Not in 0.16, the next slices

- **Refresh by diff** (#585) is covered by scenarios (see below): after store writes `Pair.refresh` brings both sessions to the new revision, and the oracle and a scope opened afresh are the expected state.
- **Queries with demand** (#582, ADR 0044): a query on a scope session that loads its frontier from the store (`test.todo`): it needs an engine built with the cargo feature `query`, which the harness and its CI do not build.
- Writes through the engine, ingest (ADR 0045) and binary file sets (ADR 0046).

## Findings the harness works around

- Fixed by #618: the typed `openScope` carries `budget`, there is a typed `evictScope`, and the typed answers keep `budget`, `scopeSize`,
  `evicted` and `absent`; the harness uses them (`Pair.open(scope, {budget})`, `Pair.evict`).
- The pending layout of a deferred scope answer is `snapshot.layoutPending` (typed in `session.d.ts`), not a field of the answer.
- `layout: 'fresh'` on an expansion does not keep the import's `options` (`appearance.openEnds`): the scene then differs from the
  larger scope opened at once with the option, so the comparisons of that kind open without it. ADR 0043 lists this as not built.
