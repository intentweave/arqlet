# ADR 0052: Query continuation in the store: a step plan the host runs in the store

Date: 2026-12-13.
Status: accepted (owner decision 2026-12-13, answers in "Decisions" at the end; the addition of section 6, the progress record, is the owner's of the same day). Issue #651, ADR 0049 section 4. The engine part is built (2026-12-13, provisional): see "Built" at the end. The store side exists as a reference in `examples/e2e-store/` (`continuation.mjs`, tested against an independent oracle). Provisional throughout.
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

The subset is what the engine can lower from: a variable-length expansion `-[:T1|T2*1..n]->` or `<-[..]-` with a minimum of 1 and a bound not above
`maxHops` (an unbounded `*` is not lifted: the executor stops at its own limit, which the store would not), whose far end is used only as a set: `RETURN DISTINCT b...`, or a pattern whose rows do not depend on the path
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

1 to 5 are the store side (`examples/e2e-store/continuation.test.mjs`, against the oracle). 6 to 13 are the engine part: the same file through the host loop `queryContinued`, and `crates/runtime/tests/query_continuation.rs` through `dispatch`.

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
10. **Progress while blocks load (engine).** A query on a scope session that needs two rounds of blocks: the first demand answer carries
   `progress: {phase: "blocks", reason: "frontier", round: 1, pending: {blocks: <demandSize>}}`; the next one `round: 2`; the final one
   `phase: "done"`. The record is identical on the native and the WASM engine and for the same request on every call.
11. **Progress while the store continues (engine).** The demand answer of scenario 6 carries `phase: "store"`, `reason: "continuation"`, no
   `pending.rows` (the engine cannot know it) and no `estimate`; after the rows are given, the next answer has `phase: "blocks"` with
   `pending.blocks` equal to the number of row ids, and `store: {statements: 1, levels}` as the store reported it.
12. **Progress of a page (engine).** A paged demand (`onTooLarge: "page"`) carries `reason: "page"`, `pending.blocks` the page's ids, and an
   `estimate: {kind: "blocks", value: <left>, bound: "atLeast", exact: false}`; no field is a time, and an estimate never has `exact: true`.
13. **Without the capability (engine).** The same query on a host that ignores `continue` has the same record but `reason: "frontier"` and
   `phase: "blocks"`; `continuation.used` is false.

## 6. The progress record (for hosts that show where a query stands)

A host that shows "more data must be loaded" or "this takes longer" needs a small record it can show without reading the internals of a
demand. Today a demand answer carries `demand.round`, `demandSize`, `steps`, `demand.leftOut`, `completeness` and, in page mode,
`completeness.page = {n, limit, left, leftIds, next}`; the host loop adds `rounds` and `loaded`. The record below **adds no new
facts**: it states those in one place with a fixed meaning. It is a field of every demand answer, of the stop answers of ADR 0044 section 5
and of the final answer of a query on a session that has the demand protocol:

```
progress: {
  phase:   "blocks" | "store" | "resume" | "done",
  reason:  "frontier" | "continuation" | "page",      // absent when phase is "done"
  round:   <integer>,                                  // the request's round plus one for a demand, the request's for the others
  maxRounds?: <integer>,                               // only when the request named it (stage 8b); else the host's, and not stated
  pending: {blocks?: <integer>},                       // what the host must load or run next
  store?:  {statements, levels},                       // echoed from `continued.ran`
  estimate?: {kind: "blocks" | "rows", value, bound: "atLeast", exact: false}
}
```

- **`phase` says what the host does next.** `blocks`: load the ids of `demand.blocks` and repeat. `store`: run `demand.continue` (or, without
  the capability, load `demand.blocks` as for `blocks`; the record is the same, so a UI need not know). `resume`: nothing to load, the
  answer is partial and `page.next` (or a cursor) continues it when the host chooses. `done`: the answer is complete or a final partial one; no more is asked.
- **`reason`:** `frontier` (open ends of the walk must be loaded), `continuation` (the walk can run in the store), `page` (the demand was
  cut to a page and more follows).
- **Exact:** `phase`, `reason`, `round`, `maxRounds` (when present), `pending.blocks` (the number of ids of this demand, `demandSize`) and
  `store` (what the store reported, passed through as a fact about the store, not computed). **Never exact:** anything about later rounds.
  `estimate`, when present, is a lower bound (`bound: "atLeast"`, `exact: false` always; the field is a literal, so the UI cannot take it as a
  count) derived only from numbers the engine holds: `left` of a page, the count of a block. It is left out when the engine has no such number.
  `pending.rows` is never stated by the engine (only the store knows it).
- **No time.** The record holds no duration, no rate and no prediction in seconds: the engine has no clock and no knowledge of the store. A UI
  that says "this takes longer" measures it itself (the time since the demand was sent) and may pick the wording from `phase` and `round`.
- **Deterministic and the same in all three modes.** It is computed from the request (query, blocks, round, limits, token) and the session, with
  no clock, thread count or platform call, like `completeness`; native and WASM give identical records, which `tools/platform-parity.mjs`
  checks once built. In the split and backend-only modes the backend forwards the answer's record as it is; a host that adds its own phase
  (waiting for a network call) shows it beside the record and does not edit it.
- **Stable.** Fields are only added, never reinterpreted; a reader ignores keys it does not know, and an unknown `phase` or `reason` is shown generically.

## Decisions (owner, 2026-12-13)

1. **Subset or pushdown:** the reach plan first; pushing the query down is a later `op` of the same capability.
2. **Property filters:** none in version 1.
3. **`both` direction:** later.
4. **Trust:** the engine trusts the store's rows as it trusts blocks (certified for consistency, not for truth); the revision check protects. Rows the engine can check (order, levels, kinds, duplicates) are checked; forged rows that pass are accepted as the store's claim, and the answer's `continuation: {used: true}` is the only trace of it.
5. **Opt-in:** `demand.continuation: true` first; the default may change later.
6. **Several traversals in one query:** one `continue` at a time, so the order of rounds stays deterministic.
7. **Row nodes:** blocks for the row ids (no new block kind), as proposed.
8. **Progress:** section 6.

## Built (engine part, 2026-12-13, provisional)

What the implementation settled where the text above left room. Nothing here changes a decision.

- **Lowering** is `arqlet_query_cypher::reach::lift` over the lowered plan: one scan of a node by id (literal or string parameter, no label), one variable-length
  expansion `*1..n` (`out` or `in`, no properties, optional end label, an unbounded `*` or a bound above the request's `maxHops` is not lifted, at most 64 hops), then only
  operations that read the far end and what they computed, and a deduplication (`DISTINCT`, or `count(DISTINCT x)`) before any `SKIP`, `LIMIT`
  or `ORDER BY`; `SKIP` and `LIMIT` only after an `ORDER BY` whose key is the far end or its id (a total order), since the store's set has no order of its own. Any other plan, including one with a second traversal, is not lifted: blocks, no `continue`, `continuation: {used: false, reason: "notLifted"}`.
- **`demand.continue`** is offered by the demand of round 0 (`demand.round` 1) only, beside `blocks`; once the host repeats without `continued` it chose blocks and the engine
  offers nothing more. `limit` is `demand.maxDemand` (default 1,000). The token's `n` is the round of the demand; `q` is the query hash of the pages' tokens (ADR 0044).
- **`continued`** is sent with every later round of the query. Checks, in order: `q` (an error: "demand.continued is of another query"), the store revision (`stale`, with the current
  one, before anything else is read), then the plan hash and the rows (`continuationMismatch`: out of (level, id) order or a duplicate, a level not within 1 to `hops`, a kind that is not the end label).
  Then the engine demands blocks for the row ids that are not resident members with their adjacency (never the anchor, never the walked part); once they are loaded the rest of the plan runs
  on the rows (an `UNWIND` of the ids and a scan of each by id replace the scan and the expansion), so the answer is the full graph's up to the order the overlay already documents.
- **Paging.** `continued.more = {after}` (the rows so far, `after` the last of them) makes the engine answer a demand again with `continue.after` and the next `n`; its `blocks` is empty. The host that sends the
  whole walk at once leaves `more` out. The size of `rows` is not limited by the engine (the host's `maxNew` is the bound).
- **`progress`** is only on the answers of a request with `demand.continuation: true`, computed by `arqlet_query_json::progress`. The first demand of a liftable walk says `phase: "store"`, whatever the host can do: acceptance 13
  is read as "the host without the capability sees the same first record, and then `blocks`/`frontier` while it loads blocks". `resume` is the final partial answer of a page (`completeness.page.next`).
- **Not built:** the second traversal of one query, `maxRounds`, an estimate of rows, `both`, property filters; no measurement exists, so no cost is claimed.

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

