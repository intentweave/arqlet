# ADR 0052: Query continuation in the store: a step plan the host runs in the store

Date: 2026-12-13.
Status: proposed. A design for review (issue #651, ADR 0049 section 4, whose open question "a step plan in a bounded subset, or the query itself pushed down" this ADR answers with a proposal). Nothing of the engine part is built. The store side exists as a reference in `examples/e2e-store/` (`continuation.mjs`, tested against an independent oracle); the engine-side scenarios there are `test.todo`. Provisional throughout: every shape below is a sketch until built.
Relates to: [ADR 0049](0049-lenses-over-partial-graphs.md) (section 4, acceptance 4 and 5), [ADR 0044](0044-scope-demand-queries.md) (demand queries, tokens `q` and `storeRevision`, the `reach` hint), [ADR 0042](0042-storage-adapter.md) (the adapter: the engine names demands, the host fulfils them), [ADR 0043](0043-partial-graph-sessions.md) (scope sessions, blocks).

## Why

A query on a scope session that meets open ends today demands blocks, the host loads them into the engine, and the engine repeats the query from round 0 (ADR 0044). For a deep or wide traversal the engine ends up holding the walked part, and each round repeats the work of the earlier ones. A store that can walk (a recursive SQL query, a graph database) does the same work where the data is, and the engine needs only the rows.

## Decision at a glance

1. **A bounded step plan, not the query pushed down.** The engine lowers the part of the query it cannot run to a *reach* plan: from a frontier, follow edges of some types in one direction up to a hop bound, report the nodes reached (with the level), optionally only of some kinds. The store needs no Cypher, so a relational, a key-value and a graph store can all provide it, and its meaning is checkable against a plain walk. Pushing the query down would make the store a second query engine whose answers must equal ours in every corner (ordering, null, path uniqueness); rejected for now (see Alternatives).
2. **The demand carries both paths.** The engine's demand answer holds `blocks` (today's fallback) and `continue` (the plan and a token). A host with the capability runs `continue`; a host without it ignores it and loads `blocks`. The engine does not know which. The core never calls the adapter.
3. **One call, one plan, stateless.** The store runs the whole bounded walk in one call (for example one recursive query) and returns the rows in a fixed order, with an optional cursor. No walk state lives in the token beyond the plan itself; the "frontier" is the plan's `from`.
4. **The token is bound to the query, the plan and the store revision**, as the page token of ADR 0044 is, and a stale one answers `stale`.
5. **The engine holds only what the rows need.** After the rows come back, the engine demands blocks for the row ids only (the usual certified blocks), never for the walked part.

## 1. The step plan (the bounded subset)

```
plan = {op: "reach",
        from: [{id, level}],          // the frontier: the ids to walk from, and the depth each is at (0 for an anchor)
        direction: "out" | "in",      // not "both" (see below)
        types: [kind] | null,         // edge kinds to follow; null: every kind
        hops: N,                      // the absolute bound on a node's level (1..maxHops, 64 as in ADR 0044)
        endKinds?: [kind]}            // report only nodes of these kinds (the walk still passes through the others)
```

Meaning, defined without any query language. A *hop* is one edge of an allowed type, followed in `direction`, from a node to a node
that exists in the store (an edge whose far end is missing or has no target is not walked, as in ADR 0043). The level of a node is the least
`from.level + number of hops` over every `from` entry and every walk of hops to it. The rows are the nodes reached by at least one hop with
level at most `hops`, each once with its least level, of the kinds `endKinds` when given, in the order **(level ascending, id by UTF-8 byte
order)**. A `from` node is a row only if some hop reaches it (a cycle or a self-loop brings it back); that is how
`MATCH (a)-[:T*1..n]->(b)` treats the anchor.

The subset is what the engine can lower from: a variable-length expansion `-[:T1|T2*1..n]->` or `<-[..]-` with a minimum of 1 (an unbounded
`*` is read as `maxHops`), whose far end is used only as a set: `RETURN DISTINCT b...`, or a pattern whose rows do not depend on the path
(a semi-join, `count(DISTINCT b)`), with an optional label on `b` (`endKinds`). The engine lowers nothing else; for everything else it keeps
demanding blocks (the fallback is always available, and an unliftable query is not an error).

Left out, with the reason:

- **`both` direction.** Cypher's relationship uniqueness (no edge twice in a path) makes the set reached back to the anchor differ from a plain walk (`a-b` and back is not a path of length 2). A walk and a path agree on the set of reached nodes for `out` and `in`, not for `both`. It can be added with a per-edge uniqueness rule once a store can state it.
- **A minimum above 1, exact lengths, paths, one row per path.** The multiplicity of paths is not a function of the reach set.
- **Filters on edge or node properties.** They need an index contract between store and engine. Equality on a property (`where: {on: "end", key, eq}`) is the first candidate; it is an open question, because the reference store has no index on JSON properties (it would scan) and the engine would have to prove the same equality semantics (types, null).
- **Weights, shortest path, aggregation in the store.**

The plan is also what the `reach` hint of ADR 0044 asks for, with one difference: the hint returns *blocks* for a closure, this returns *rows*.

## 2. Request and answer shapes (through `dispatch`)

All names are provisional. A query on a scope session opts in with `demand: {structure: true, continuation: true}`; without the key nothing changes.

**The engine's answer when the walk needs the store** (extends the demand answer of ADR 0044 section 7):

```
{ok: false, error: "demand",
 demand: {blocks: [...],                       // as today: the fallback
          continue: {token, plan, limit?},      // new: the preferred path
          round},
 demandSize, steps}
```

`token = {q, p, storeRevision, n}`: `q` is the hash of the query, `p` a hash of the plan, `storeRevision` the session's, `n` the round.
`limit` is the most rows one call returns (the engine's `maxDemand`, default 1,000), so the answer pages as the demand does.

**The host with the capability** calls the adapter's optional method:

```
adapter.continue(plan, {revision, limit?, after?})
  -> {ok: true, revision, rows: [{id, level, kind}], more?: {after: {level, id}}, ran: {statements, levels}}
   | {ok: false, error: "stale", storeRevision}
   | {ok: false, error: "unsupported"}      // this store cannot run this plan: the host loads blocks instead
   | {ok: false, error: "tooLarge", size}
```

and repeats the query request with `continued: {token, rows, more?, ran}` (the rows of every page so far, in order) and the blocks it has. The
rows are claims of the store about reachability, in the same trust class as a block (certified for consistency, not for truth): the engine
checks what it can check (below) and never derives an answer from a refused claim.

**What the engine checks** on `continued` (refusals as in ADR 0044, nothing applied): a `q` of another query is refused
(`"query demand.continued is of another query"`); a `p` that is not the hash of the plan the engine would lower at this state, or rows not in
(level, id) order, a level above `hops` or not above the least `from` level, a duplicate id, an id not of `endKinds`: `continuationMismatch`;
a `storeRevision` other than the session's: `stale` with the current one.

**Then the engine demands blocks for the row ids only** (the normal demand, `blocks: [{on: "adjacency", ids: <rows>, ...}]`), runs the query
with the rows as the walk's result, and answers rows, or the next `continue` when the query has a second traversal that needs the store, or
`complete`. Resident nodes are the rows, the anchors and their ancestors; the neighbours of a row are stubs, not nodes.

**A host without the capability, or one whose adapter answers `unsupported`,** loads `demand.blocks` as today. The rows are the same; the cost
is the walked part. The answer's accounting says which path ran (`continuation: {used: false, reason}`), so a measurement cannot mistake one for the other.

**Three deployment modes.** The operation is a pure function of request and session like the rest of the demand protocol. Backend-only: the
backend holds the adapter and loops. Split: the backend's adapter runs `continue` and sends rows, which are smaller than blocks (the transport
gains most here). Browser-only: the page's own adapter, if it has the capability; else blocks.

## 3. Identical results

The rows of a continued query equal those of the same query on the full graph:

- **Dedup and level:** each node once at its least level. The engine merges a node it already knows by the least level (a node may come back
  from a frontier it already reached; that costs a row, not a wrong answer).
- **Order:** (level, id by UTF-8 bytes), the order the engine's cursors already use (`byteOrder` in the harness). The query's own `ORDER BY` and
  `LIMIT` are the engine's, applied after the rows are merged: a `LIMIT` is never pushed down, since the store cannot know the order the query
  asks for. A page boundary is a cursor in that order, so pages are disjoint and their union is the whole.
- **Limits:** a plan that returns more rows than `limit` pages (above); one over the host's `maxNew` is refused `tooLarge`; never silently cut.
  The query's `maxSteps` and `maxRows` still count in the engine; a cut stays flagged by the completeness record (ADR 0043 section 5).
- **Revision:** one call reads under one transaction, as `answer` does.

The expected answer is not read from the store. It comes from an independent walk over the graph the store was loaded from (`reachOracle` in
`examples/e2e-store/oracle.mjs`), and, for the engine part, from the same query on the full graph.

## 4. Revision binding and stale handling

- The token names `storeRevision`; the host passes the session's revision to `adapter.continue`; the store compares it with its own inside the
  transaction and answers `stale` with the current one.
- A write between two pages makes the second page `stale`; the host restarts from round 0 at the new revision (the loop bound of `queryWith`,
  ADR 0044). Rows of two revisions are never merged.
- A token of another query is refused; one whose plan hash differs is refused. The token carries no walk state, so nothing expires.

## 5. Acceptance (requests and answers)

1 to 5 are the store side and are tested now (`examples/e2e-store/continuation.test.mjs`, against the oracle). 6 to 9 need the engine part and
are `test.todo` in the same file.

1. **Plan equals walk.** Request: `adapter.continue` of a plan (direction, types, hops, endKinds, a frontier with levels) on the generated
   graph (cycles, a self-loop, parallel edges, unresolved and target-less edges, a hub). Answer: the oracle's rows with their levels, in (level, id) order.
2. **Paging.** Request: the same plan with `limit` 3 and the cursor of each answer. Answer: disjoint pages whose concatenation equals the
   unpaged rows; `more` is absent exactly on the last.
3. **Stale.** Request: a plan at an older revision after a write. Answer: `stale` with the current revision, no rows.
4. **Refusals.** `both`, an unknown op, `hops` above `maxHops` or below 1, an empty frontier: `unsupported`. A result over `maxNew`: `tooLarge`.
5. **The steps are reported.** Answer: `ran: {statements: 1, levels}`, `levels` the deepest level of the rows beyond the least `from` level.
6. **Continuing a query (engine).** `MATCH (a {id: $a})-[:calls*1..3]->(b) RETURN DISTINCT b.id ORDER BY b.id` on a scope session whose scope
   holds `a` only. The engine answers `demand.continue` with that plan. The host with the capability answers rows; the engine's next answer is the rows
   the same query gives on the full graph; the store log shows one `continue` and blocks for the row ids only; the session's nodes are within the rows,
   the anchor and their ancestors.
7. **Same rows without the capability (engine).** The same host with `continue` removed: the same rows by block loading; `continuation.used` false.
8. **Stale or foreign token (engine).** A `continued` with a token of an older revision answers `stale` with the current revision and no rows;
   a token of another query is refused; neither changes the session.
9. **A query that cannot be lifted (engine).** `-[:calls*2..3]->` or `RETURN b, length(p)`: blocks only (`continue` absent), answered as today.

## Alternatives considered

- **Push the query down.** The store would run the Cypher (or SQL derived from it). The rows would be the store's reading of the query, and the
  equivalence with the engine (null, ordering, path uniqueness, `DISTINCT`) is a standing risk without a shared oracle. The plan stays checkable by a plain
  walk and keeps stores replaceable. Pushdown stays possible as another `op` of the same capability.
- **A step per level with the frontier in the token.** Many round trips and a token that grows with the walk. One call per plan is cheaper and
  stateless; the cursor handles size.
- **A server-held cursor.** Lost on restart, bound to no revision of ours (ADR 0049 alternatives). It stays possible inside an adapter, behind the same capability.
- **Return blocks from the store (the `reach` hint of ADR 0044).** It removes rounds but not the walked part in the engine. This ADR is the next step: rows, not the closure.

## Consequences

- The adapter contract (ADR 0042) gets one optional method; a host without it is unchanged.
- The query protocol gets `demand.continue` and `continued` behind an opt-in key. The query layer needs the lowering of the subset (in
  `arqlet-query-cypher`; the executor stays) and a validation of `continued`; the engine's query-local overlay (ADR 0044 section 3) takes the rows as it takes blocks.
- The reference adapter in `examples/e2e-store/` gets `continue` over a recursive CTE; with its oracle test it is the definition of the plan's meaning for other stores.

## Open questions (for the owner)

1. **Subset or pushdown.** Is the reach plan the right first subset, or should version 1 push the query down for stores that are query engines (a
   graph database)? Proposed: the plan, pushdown later as another `op`.
2. **Property filters.** Equality on an indexed property in the plan: wanted in version 1, and which keys count as indexed (declared by the adapter, or by the host's config)?
3. **`both` direction.** Needed early? It needs a per-edge uniqueness rule in the store (path state), which a recursive CTE can carry at a cost.
4. **Trust.** The rows are claims. Does the engine verify reachability (it can check one hop back once it holds a row's block and the previous
   level's), or trust the store as it trusts blocks?
5. **Row nodes.** Blocks for the row ids (adjacency, certified; neighbours become stubs; no engine change) or a lighter node-only certificate (a new
   block kind: fewer bytes, a new contract)? This ADR assumes the first.
6. **Opt-in.** Is `demand.continuation: true` the right switch, or should the engine always send `continue` once built (the fallback fields keep old
   hosts working, but answers grow)?
7. **Several traversals in one query.** One `continue` per pending traversal in the same demand, or one at a time (assumed: one at a time, so the order of rounds stays deterministic).
