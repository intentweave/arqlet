# ADR 0044: Queries and traversals on a scope session that demand their missing frontier and resume

Date: 2026-12-11.
Status: proposed. A design for review before anything is built; nothing here is built. Provisional throughout. Issue
[#582](https://github.com/intentweave/arqlet/issues/582) (milestone 0.16 for the ADR; building belongs to 0.17 with the rest of the
partial graphs, and depends on the measurement in section 9).

**Relation to other ADRs.** [ADR 0043](0043-partial-graph-sessions.md) defines the scope session, the stubs, the block contract
(section 4 and the addenda "Step 1" to "Step 6 as built"), completeness (section 5) and eviction (section 6). It says that a query
that reaches a stub "must demand" (section 5) and that resume is a repeat, not a continuation (section 4), but it builds the demand
only for expansion by the user (step 4). This ADR is the structural counterpart of the property demand
([ADR 0023](0023-primary-store-replicas-and-change-stream.md) addendum 2026-11-29, #278) for **queries and traversals**: what a
query on a scope session demands, how the host answers, where the loaded blocks go, what an answer may claim while the frontier is
open. It adds step 8 to the step plan of ADR 0043. [ADR 0042](0042-storage-adapter.md) is the host-side contract the blocks come
from; [ADR 0021](0021-cypher-query-layer.md) is the query layer and its limits.

## Why

Some uses follow dependencies across a hierarchy: an effect chain, a signal followed through many modules, "what depends on this,
transitively". The part of the graph such a question touches is **not known before it runs**: it depends on the data. A scope
declared up front (a neighbourhood or a subtree) is either too small (the chain leaves it) or the whole graph. Today a query on a scope
session reads the members only, never demands, and flags `reason: "scope"` (step 2). A host that needs the real answer has to open a
full session. The ask: the query names the adjacency it is missing, the host loads it, the query resumes, and the answer says what it
did not load.

## Decisions at a glance

| # | Question | Decision (proposed) |
|---|---|---|
| 1 | Mechanism | Abort and **repeat from round 0**, as the property demand does; each round is a fresh pure run; the run is **not stopped at its first miss** but finishes on the resident part, so one round collects the whole frontier it touched. No suspension. |
| 2 | Operators | Expand, var-length, `shortestPath`, `EXISTS`, and an id seek that finds no member can raise a structure demand; a scan of a kind cannot (it is a whole-graph question). Batch: every open node the run read, once, sorted. |
| 3 | Where blocks go | A **query-local overlay**, discarded with the request; the session, its revision, change log and replicas are untouched. Promotion to members is a second, explicit step (`expandScope` with the blocks the host already holds). |
| 4 | Determinism | The demand of a round is a function of (session state, resident overlay set, query, parameters). Answers equal the full graph's for any block order, padding and round split; row order is defined only with `ORDER BY`. |
| 5 | Budgets | `maxSteps` stays per run and defines the answer; `maxRounds`, `maxDemand` and an overlay size bound stop the loop; a stop is an error, or with `allowPartial` a flagged partial answer. Eviction never runs during a query. |
| 6 | Partial semantics | Three classes: exact when complete, **subset** (positive patterns), **lower bound** (`count`). Everything non-monotone is refused, never answered partially. A partial answer is never `complete: true`. |
| 7 | Protocol | The step 1 envelope, `blocks` and `round`, on the `query` request; `queryWith(text, loadBlocks)` in `@arqlet/engine-client`; stateless, so it runs in all three modes. |
| 8 | Visibility | The host filters before it builds blocks; counts after the filter; no stub for a hidden node. A host obligation, checked as far as the engine can. |
| 9 | Latency | p95 under 1 s needs at most about 6 level-by-level rounds at 100 to 150 ms, or one to two rounds with a reach hint. Unmeasured. |
| 10 | Build plan | Step 8a to 8f, expand first, then var-length with budgets, `count`, `shortestPath`, `EXISTS`, then the client, hint and promotion. Each with an equivalence oracle. |

## 1. Mechanism: repeat, not suspend

**Today's state, in code.** The executor reads adjacency through `GraphStore::edges_of` and `edges_into`
(`crates/query/src/exec.rs`: expand, var-length, `shortestPath`, `EXISTS`, and the planner's degree pass) and the store has no way to
say "this adjacency is incomplete". The property demand wraps the store in `Watching` (`crates/query/src/demand.rs`): an unknown
property reads as null, is remembered, and the run goes on; its result is discarded and the host loads what was remembered. The
runtime already keeps nothing between rounds.

**Decision.** The same for structure.

- The store seam gets one optional method, `open_end(node, direction) -> bool` (default `false`: complete), true for a stub. A
  wrapper (`Frontier`, beside `Watching`) records every open end the executor **reads** (not the planner's cost passes), with the
  smallest walk depth at which the read happened. An open node's `edges_of` returns the edges the session knows (its boundary
  entries whose far end is resident in the overlay), never an invented edge.
- The run **continues** with what is resident. It does not abort at the first miss. One round therefore collects the whole frontier
  that the resident part exposes to this query, which is the breadth-first level of the walk. The result of a run that read an open
  end is discarded unless the decision it made is independent of it (section 6: a found `EXISTS`, `LIMIT` reached).
- Next round: the host loads, the request repeats with all blocks and `round + 1` (section 7).

**Cost of repeating.** Let a query cross `d` levels beyond the resident part. It needs `d + 1` runs, the last of which answers.
Each run costs the work `W_r` on the resident part of round `r`. Where the fan-out per level is `f > 1`, `W_r` grows geometrically and
the sum is at most `W_last * f / (f - 1)`: the last round dominates and the rework is a small factor. For a chain (`f = 1`, the case of
a path through modules) `W_r` is about constant and the total is `(d + 1) * W`: rework is linear in rounds, and it is the round trips
that cost, not the runs (section 9). A second cost is volume: every round resends and re-validates all blocks (step 6 notes
`O(h^2)` for a tree of height `h`). Both are cut by a host that answers with more than asked (the protocol allows it) and by the
reach hint (section 7). Neither is measured; step 8a measures the engine side first (section 9).

**Rejected.**

- *Suspend and resume inside the engine* (a coroutine, or the executor's state kept in the session). It breaks the pure, synchronous
  core and the determinism argument (ADR 0043 "Alternatives considered"), does not work across the WASM boundary without a second
  execution model (the module is a function from request to answer), and would hold state between rounds that a refresh, an
  eviction or a second reader can invalidate. A partial result kept between rounds is exactly the stale part we refuse to apply.
- *Abort at the first miss.* One id per round: `d` becomes the number of missing nodes. The continuing run is the same code with
  a recorder, and it gives the level.
- *Memoise run results across rounds in the session.* Possible later as a cache that may be dropped without changing any answer
  (a validated-block cache keyed by store revision and block); not part of the semantics, and not before measurement (8f).

## 2. Which operators raise a structure demand

A demand names **adjacency of nodes that are not members and not resolved in the overlay** (members' adjacency is complete; step 4
relies on it). All blocks are the step 1 `{on: "adjacency", ids, direction: "both"}`. What each operator demands:

| Operator | Reads an open end when | Demands | Not demanded |
|---|---|---|---|
| Expand (one hop) | the start node of the step is open | every open start node of this step, over all rows | the nodes it reaches (their identity is in the block's `nodes`, kind and label included) |
| Var-length `*a..b` | the walk reaches an open node at depth `< b` | every open node reached at depth `< b`, with its depth | nodes at depth `b` (the walk reads no adjacency there); with `*` the bound is `maxHops` (default 64) |
| `shortestPath`, `allShortestPaths` | the search expands an open node | the open nodes the **exactness rule** of section 6 requires, in BFS depth order | open nodes further out than the rule needs |
| `EXISTS { ... }`, pattern predicates | the subquery reads an open end and decides `false` | the same as expand inside; a subquery that finds a match demands nothing | |
| `MATCH (n {id: $x})` or `WHERE id(n) = $x` of a non-member | the id seek finds no member | that id (`ids: [x]`); the block answers the node, or lists it in `missing`, which makes absence certified | |
| Scan of a kind (`MATCH (n:Kind)`) with no id anchor | never | nothing: a scan over a partial session ranges over the members and says so (`rows: "subset"`, reason `scan`); it is a whole-graph question and belongs to the store (ADR 0043 section 5) | |

**Batch.** One round demands **every open node the run read**, once each, sorted by id, as one `blocks` entry (the host may split it
across store calls). It is not one step at a time and not one node: the continuing run exposes the whole level, and the level is the
unit that bounds the number of rounds by the depth. A demand larger than `maxDemand` ids loads nothing (section 5). The **hub rule**
of ADR 0043 section 3 applies per node: a node whose boundary count exceeds `maxBlockNodes` is refused with its count before
anything loads, and the query stops with `reason: "hub"` naming it.

**Interaction with properties.** A query that demands structure and properties asks in one envelope: `blocks` first. A property of a
node that only becomes resident in this round cannot be asked before it is resident, so properties are demanded in the next round
(`columns` and `rows` of the existing demand). A traversal with a property filter on every hop therefore costs two demands per level
unless the host's block carries the properties (it may: `loadBlocks` may answer with the content of those nodes through the
existing `payload` path). This is the argument for the host answering with more than asked.

**Planner passes are not reads.** The degree pass of the planner (`exec.rs`, the loop over `node_count()`) and the seeks read the
resident store directly and do not record open ends. A seek by property or label over a partial session is skipped in the same way
it is skipped in partial runs today; the scan it falls back to is flagged `scan`.

## 3. Where the loaded blocks go: a query-local overlay

**Decision (recommended):** the blocks of a query form an **overlay** beside the session's members for the duration of the request,
and are discarded with it. Promotion to members is a separate explicit step.

How it reads. The run's store is the session's members plus the overlay, indexed with the overlay's nodes after the members, all
ordered by id (section 4). A member's adjacency is its internal edges plus those of its boundary entries whose far end is
resident in the overlay; a block that contradicts the session's boundary entry of a member is `blockMismatch` (as step 4: a block
that states the adjacency of a member must equal the session's). The overlay is built from the blocks of the request, certified by
the step 1 contract; the engine keeps it only for the run.

**Why not members.**

- A query is a **read**. Letting it grow the session makes it a write in effect: the revision moves (an `expectedRevision` of
  another caller then fails), the change log is cleared and every replica resyncs (step 4), `moves_revision` drops the overview
  cache, and layout runs on nodes the query only passed through. The concurrent reads of ADR 0033 assume a read does not change the
  session.
- Eviction (step 6) is built for an expansion the user asked for, with the declared scope and the visible part pinned. A traversal
  that loads two thousand nodes and then evicts them again to fit would turn every query into a merge and an eviction, in the
  middle of the query that reads them.
- A replica can run the same query with the same blocks and get the same answer, because the overlay is carried in the request, not
  in the session. A replica never claims more than its primary.

**What the overlay costs.** Blocks are resent and parsed on every round (section 1), and the next query does not find them. For the
second there is the promotion: the host, after an answer it wants to keep, calls `expandScope` with the blocks it already holds
(`at`: the ids; no further round, because the blocks are complete for what is named). The expansion is the step 4 and step 6 path
unchanged: patch, revision, pinned `at`, eviction under the budget. `queryWith(..., {retain: true})` is only that call after the
answer. Both together are therefore offered, one by default and one explicit; the engine has a single new mechanism.

**Pinning and eviction during a query.** None: the overlay is not evictable and no member is evicted by a read. The overlay has its
own size bound (section 5). Members are never removed under a running query because the query is one request over one session
revision (the client passes `expectedRevision`, section 7).

**Rejected.** *Members by default* (above). *A session-held overlay cache between queries*: it is state that a refresh must
invalidate and a snapshot must not carry; it may come as a droppable cache (section 1) once a measurement asks for it.

## 4. Determinism

**Claim.** For a query `Q` with parameters `P` on a scope session `S` at store revision `R`, with a host whose blocks are certified
and complete for what they state:

1. **The demand of a round is a function of** `(S, the set of resident overlay nodes and edges, Q, P)`: the sorted set of open
   nodes the run read. It does not depend on the order of the blocks, their grouping, or duplicates. Two hosts that have the same
   resident set at round `r` get the same demand.
2. **The answer, once the run reads no open end, equals the answer of a full session at `R`** for any block order, any block sizes
   (padding: a block may carry more than asked), any split into rounds and any host. A host that pads reaches the answer in fewer
   rounds; the demand sequences differ, the answers do not. This is the load-order independence of ADR 0043 section 4, applied to
   queries.
3. **No parallelism** enters: the query layer is synchronous and single-threaded; thread count does not exist for it.

**Rows.** Node indices of the run are assigned in **id order over members and overlay together**, so the scan order and the order of
expansions (edges in order of their ids, as the store contract says) are functions of ids, not of arrival. Then:

- *With `ORDER BY`* on a total key (ties broken by the query): the rows equal the full graph's, in order.
- *Without `ORDER BY`*: the rows equal the full graph's **as a multiset**. Their order is deterministic for one resident set, and the
  relative order of two rows is the same in any resident set that contains both, but ids of a full session need not be ordered, so
  the order is **not** guaranteed equal to a full session's. openCypher gives no order either.
- *`LIMIT` without `ORDER BY`*: any `k` valid rows. Which `k` depends on the resident set, so it is not independent of the round
  split. This is stated, and it is what makes `LIMIT` cheap (section 6). A caller who needs a reproducible choice adds `ORDER BY`.
- *Aggregation* groups in order of first appearance; the same rule as rows without `ORDER BY`.

**What is tested** (section 10): the equivalence oracle on random graphs and cuts with block order shuffled, blocks padded with
nodes beyond what was asked, and the demand answered in one round, one level per round, and one node per round; text path = value
path; and that the sequence of demands is the same for two hosts with equal resident sets.

## 5. Budgets and what a stop answers

| Budget | Where | Meaning | Default (provisional) |
|---|---|---|---|
| `maxSteps` | per **run** (core, as today) | work of one run; it **defines the answer**: the final run over complete data is judged as today (error, or `overBudget: "answer"`) | 20,000,000 (ADR 0021) |
| `maxRounds` | the request, **checked in the core** | the round at which the core stops demanding | 16 |
| `maxDemand` | the request, per round | ids one round may name; larger loads nothing | 10,000 (as step 1) |
| `maxOverlay` | the request | `{nodes?, bytes?}` of the overlay after the next demand, in the step 6 model (112 per node, 96 per edge, plus string lengths): portable, so native = WASM | 200,000 nodes |
| time | the host | deadline per round and per query (`signal`, ADR 0042 section 6) | the host's |

Why `maxSteps` stays per run: if it summed over rounds, the same query would hit the budget or not depending on how the host split
its blocks, and determinism (section 4) would be lost. The rework of discarded runs is bounded instead by `maxRounds * maxSteps`
(worst case, not typical) and by the host's time. The demand answer reports the `steps` of its run so a host can account.

`maxRounds` is checked **in the core**, not only in the host loop (as step 1 leaves it to the host), because the core must be the one
that produces the stop answer: only it can run the query once more on the resident part and describe what it left out. The host
still caps its own loop.

**Memory budget of step 6.** It applies to the **session** and to promotion, not to the overlay. The overlay has `maxOverlay`. No
eviction runs during a query (section 3); a query that needs more than the overlay bound stops. If the host then promotes, step 6's
budget and its refusal `budget` apply.

**The stop answer.** When a bound is reached (`maxRounds`, `maxDemand`, `maxOverlay`, a hub, or a work stop on a run that touched
open ends), the core does not demand again. It does one of two things:

- *by default* it answers `{ok: false, error: "frontier", completeness, demandSize?}`: a refusal that names what stopped and what is
  open, with no rows (the stance of ADR 0043 section 5: demand or refuse);
- *with `allowPartial: true`* (section 6) and only for a query of the classes that allow it, it runs once on the resident part and
  answers rows with a completeness record that says they are partial.

```
"completeness": {
  "complete": false,
  "storeRevision": "...",
  "reason": "frontier" | "rounds" | "demandSize" | "overlay" | "hub" | "work" | "scan",
  "rows": "subset" | "lowerBound",              // only when rows are returned
  "open": {"nodes": n, "ids": [first 32 by id]}, // open ends the last run read: the frontier not loaded
  "rounds": r,
  "loaded": {"nodes": n, "edges": m}
}
```

`complete` is true only when the final run read no open end whose result it used. The record is omitted for a full session and for a
scope session answer of an old-style request (without `demand`), so existing answers are byte-identical. Answers without the
`demand` option keep today's behaviour (members only, `reason: "scope"`); the structure demand is **opt-in** through the request
(`demand: {structure: true, ...}`), so no existing caller changes meaning.

`overBudget: "answer"` (ADR 0021) keeps its meaning for `maxSteps`: rows found at the step limit and `truncated`. On a scope session
it also carries the completeness record, and the two flags are independent.

## 6. Semantics over a partial frontier

The rule: **a partial answer is never presented as complete, and a result that cannot be given meaning on partial data is not given.**
Each plan is classified by its operators (the lowered plan is available, as for `demand::analyze`); the first match wins.

| Construct | While the frontier is open | After the demand is answered | Partial answer allowed |
|---|---|---|---|
| Positive pattern: `MATCH`, `WHERE` without negation, var-length, `DISTINCT`, projection | each row found is a true row; rows may be missing | exact | **subset** |
| `LIMIT k` with no `ORDER BY` over such a pattern | if `k` rows were found, they are a valid answer: **no demand**; fewer than `k`: demand the open ends | exact (any `k` rows) | subset |
| `ORDER BY ... LIMIT k` | the top `k` of a subset is not the top `k` | demands every open end the pattern can reach (bounded by the pattern, `maxHops`, `maxDemand`) | **no** |
| `count(x)`, `count(DISTINCT x)` | a lower bound | exact | **lowerBound** (`lowerBound: true`) |
| `sum`, `avg`, `min`, `max`, `collect` | meaningless as a bound | demands the open ends | **no** |
| `shortestPath` / `allShortestPaths` | the length found is an **upper bound**; a shorter path may pass an open end | demands per the rule below | **no**: only a found path with the rule satisfied is exact; otherwise refused |
| `EXISTS { }` true | exact (found) | | |
| `EXISTS { }` false, and every `NOT EXISTS`, `OPTIONAL MATCH` that found nothing, `NOT`, `<>` against an aggregate | **absence is what incompleteness destroys**; false is tainted when the subquery read an open end | demands those open ends | **no** |
| `UNION` | each branch classified; the answer takes the weakest | | the weakest |
| `UNWIND`, `WITH` | pass the class through; a `WITH ... LIMIT` or `WITH ... ORDER BY` is classified as the `LIMIT` rows above | | |
| Scan of a kind without an id anchor | ranges over members only | cannot be completed by demand | subset, reason `scan` |

**Taint, not blanket refusal.** A result is tainted only if the run read an open end *that the result depended on*. A positive
`EXISTS` that found its match did not depend on an unread branch; a `NOT EXISTS` that found nothing, while the subquery read an open
end, did. The executor therefore carries one bit per evaluated decision (`read_open`), and a plan whose negative decisions are all
untainted answers `complete: true` even on a session with stubs. This is also why a query that stays inside complete parts is complete
(ADR 0043 section 5: the record is about what the answer read).

**`shortestPath` exactness rule.** Let the search expand from the start in BFS order, and let `d(s)` be the distance from the start
at which an open node `s` was reached in the partial graph. If a path of length `L` is found, a shorter path (length `< L`) has to use
an unknown edge of some open node `s` and costs at least `d(s) + 1`. So the path of length `L` is the shortest **if no open node has
`d(s) <= L - 2`** (for `allShortestPaths`, no open node has `d(s) <= L - 1`, since a path of equal length also counts). The demand
is the open nodes with `d(s)` at or below that bound, in depth order; each round either lowers the bound's open set to empty or
finds a shorter path. When no path is found, the answer "no path" is exact only if no open node was reached at all; otherwise it is
demanded, up to `maxHops`. The rule is conservative (it ignores the other end's distance) and exact in the sense that it never
returns a path as shortest that is not. A bidirectional variant that also uses the distance from the target is an optimisation of
the demand size, not of correctness (open question 5).

**`allowPartial`.** `allowPartial: true` is the only way to get rows from an open frontier, spelled so that it cannot be set by
accident: it is a request key with no default, not an option bit, and an answer produced under it always carries
`completeness.rows`. It never applies to the "no" rows of the table. The alternative of answering a lower bound by default is
rejected: a caller that did not ask for it would read it as exact. (Closes ADR 0043 open question 4 for queries.)

**Global questions** (components, a count of every node of a kind, an unbounded path) are the store's, as ADR 0043 section 8 says;
this ADR makes more questions answerable on a part, not all of them.

## 7. Protocol

**Request** (the `query` operation, on a session or stateless with a `snapshot`):

```
{op: "query", query, params?, maxSteps?, ...,                 // as today
 demand: {structure: true, maxRounds?, maxDemand?, maxOverlay?},
 blocks: [ ...the blocks loaded so far... ], round?,           // as openScope / expandScope
 revision?: <store revision the blocks are of>, storeRevision?, expectedRevision?,
 allowPartial?: true}
```

**Demand answer** (the step 1 envelope, with the property demand's `columns` and `rows` in the same object):

```
{ok: false, error: "demand",
 demand: {blocks: [{on: "adjacency", ids, direction: "both", reach?: {hops, types?}}], columns?, rows?, round},
 demandSize, steps}
```

`round` is the request's plus one. `reach` is an advisory **hint**: the run may read up to `hops` further levels from these ids
(from the remaining bound of a var-length, or `maxHops`). The host may answer with the closure to that depth, as complete blocks
for every node in it, in one store call (a recursive read); the engine accepts it as it accepts any larger answer, because every
block is certified alone. It never changes semantics; it changes the number of rounds from `d + 1` to two.

**Refusals** are step 1's: `stale` (a block of another store revision; the loop repeats from round 0 at the new revision, ADR 0043
section 7), `blockMismatch` (a block that lists an id but drops edges, counts that differ, a block that contradicts the session's
boundary; nothing applied, **no answer is derived from a refused block**), and `demandTooLarge` (a demand over `maxDemand` loads nothing).

**Host loop** in `@arqlet/engine-client`, beside `openScopeWith` and `expandScopeWith` (#571):

```ts
session.queryWith(text, loadBlocks, init?)   // init: params, limits, demand, allowPartial, maxRounds (default 16), signal
// loadBlocks(demand, {round, revision}) -> blocks | referenceBlocks answer, as for expandScopeWith
// loadProperties may be given as well; a demand with both kinds is answered with both
```

The loop repeats the request with all blocks so far (deduplicated by id set) and the demand's `round`, pins
`expectedRevision` of the session at the first round so that the whole loop runs over one session revision (a refresh or an expansion
meanwhile makes the next round `stale` and the loop restarts, bounded), and stops at `maxRounds` as the core does. The result is the
query answer plus `rounds` and `loaded`. `retain: true` calls `expandScope` with the blocks the loop holds after a complete answer.
It adds a `.d.ts` beside the module (CLAUDE.md).

**Three deployment modes.** The operation is a pure function of request and session, like `openScope`, so:

- *Backend-only:* the backend loops over its adapter and answers the browser.
- *Split:* the backend (which has the store) answers a replica's demand; the replica runs the query on its partial replica with the
  blocks it receives, and the demand message is the open transport question of ADR 0032 (question 11). A replica never claims more
  than its primary.
- *Browser-only:* the page's own adapter loads, and the WASM engine runs the same requests.

**Text path and value path.** The text path (`run`, the WASM ABI) parses all blocks again each round; the value path (`run_value`,
in-process) does not. Both must give the same answers and the same demands (tested as in step 4). The `O(h^2)` block volume of
section 1 is paid on the text path; the remedies, in order: a host that pads, the reach hint, a droppable validated-block cache (8f).

## 8. Visibility and the block contract

The engine can only be as exact as the blocks. The obligations of the host, which belong to the adapter contract (ADR 0042) and are
restated because a traversal makes them matter more than a view does:

1. **Filter first, then build the block.** The host applies its visibility rules (the principal's, ADR 0042) **before** it builds
   a block. An edge to a hidden node is not in `edges`; the hidden node is **neither in `nodes` nor in `missing`**, and there is **no
   stub** for it.
2. **Counts after the filter.** `counts` of a block (`{id: {out, in}}`) and the boundary counts of a scope are the numbers of
   **visible** edges. The engine checks `counts` against `edges` (step 1), so a host that filtered edges but counted the unfiltered
   total is refused as `blockMismatch`.
3. **The engine cannot tell hidden from absent**, and that is intended: the answer is exact over **what the host shows**. A path
   "through" a hidden node does not exist, a `shortestPath` is the shortest over the visible graph, a `count` is of visible nodes.
   Whether a traversal should stop at a hidden element or skip it is the host's policy, applied when it builds blocks.
4. **One principal per request.** The principal is part of `sourceId` (ADR 0042). The overlay is request-local, so no block of one
   principal can serve another's query through a cache; a droppable validated-block cache (8f) is keyed by `sourceId` and revision.
5. **A demand is a request, not an authority.** The client can ask for any id; the adapter decides what to answer for the
   principal. The engine neither enforces nor weakens it.
6. **The limit stays as in step 1 and 5a**: a host that drops an edge *consistently* (edge, count and the other end's block)
   cannot be told from a store that never had it; the cross-check and the single revision are the guard, not the host's honesty.

## 9. Latency target and what must be measured

**Target.** A traversal of a typical effect chain, reaching a few modules, answers **under 1 s at p95**, end to end from the host's
call to the rows.

**Model.** `T = R * (t_net + t_store + t_parse + t_run)`, with `R` the number of rounds.

- `R`: level by level, `R = d + 1`, where `d` is the number of levels the chain crosses beyond the resident part. A few modules is
  likely several hops (each module crossing may take two to four), so `d` of 6 to 12 is plausible: **level by level this does not fit
  at 100 ms a round**, and it is why the reach hint exists. With the hint and a host that answers the closure, `R` is 2 (one demand,
  one answer), or a few when the chain's depth exceeds the hint's cap.
- `t_store`: the one figure in the repository is `benchmarks/results/storage-pg-jsonb-20261210.md`, a `loadScope` of depth 2 to 3 at
  1M nodes in 2 to 5 ms on a developer machine, a machine under load, the store local (no network). It is a floor for a depth-`k`
  read, not for a block of a hub, and says nothing of production.
- `t_net`: unknown, and decisive for level-by-level (a round trip of 20 ms makes 12 rounds 240 ms before any work).
- `t_parse + t_run`: the repeat. Step 8a measures it on the resident sizes of a chain and a fan-out, native and WASM, with the
  engine's counted steps (`execute_counted`).

**Gate.** No claim before a results file with machine, build, seed and revision exists (CLAUDE.md). The gate for building past 8a:
(a) the engine-side cost of rounds on a 20-level chain and a fan-out graph, text and value path; (b) the store's per-round cost for
a block of a typical node and of a hub, over the adapter of step 7; (c) the p95 of a recorded set of effect-chain queries with and
without the hint. If level by level meets 1 s, the hint stays a hint; if not, it becomes the default of `queryWith`.

## 10. A staged build plan

Step 8 of the ADR 0043 step plan, split by operator. Each stage is a PR and carries the common gates of that table (fmt, check,
tests in `--profile fast` and once in debug, default answers byte-identical, native = WASM through `platform-parity.mjs`, the
playground build when the protocol changes).

| Stage | What | Tests beyond the common gates |
|---|---|---|
| 8a | The seam (`open_end`, `Frontier`), the overlay store, the `demand: {structure}` request and the demand answer on **expand and var-length expand over positive patterns**, on neighbourhood and subtree scopes, stateless and in a session. Engine-side measurement (section 9a). | **Equivalence oracle** and its companions, below |
| 8b | Var-length with bounds, `LIMIT` early stop, the budgets (`maxRounds`, `maxDemand`, `maxOverlay`), the stop answer and `allowPartial` for the subset class | Stop at each bound gives the flagged answer, never `complete: true`; `LIMIT k` demands nothing once `k` rows exist and demands while fewer; `maxSteps` independent of the round split |
| 8c | `count` as a lower bound; refusal of the "no" rows; the classification table as a function of the plan, with `EXPLAIN`-style output of the class | A table-driven test of every row of section 6 against the corpus: refused or flagged, never silent |
| 8d | `shortestPath` and `allShortestPaths` with the exactness rule | Against an independent BFS on the full graph over random graphs: exact length, never a longer path as shortest; a graph where the shorter path goes through an open node at the bound; "no path" only when exact |
| 8e | `EXISTS`, `NOT EXISTS`, `OPTIONAL MATCH` with taint; id seeks of non-members; certified absence by `missing` | Taint: a `NOT EXISTS` over an open end demands, over complete parts it answers `complete: true`; an unknown id is certified absent by the block, not guessed |
| 8f | `queryWith` in `@arqlet/engine-client` (+ `.d.ts`), the reach hint, `retain`, the playground control, the droppable validated-block cache if 8a measured the need, the measured gate of section 9 | Loop tests as for `expandScopeWith`; `retain` equals `expandScope` with the same blocks; the three modes; a results file |

**The equivalence oracle (8a, extended per stage).** Over random graphs with cycles, self-loops, parallel edges, containment and
unresolved edges, random scopes (neighbourhood and subtree) and the supported cases of the corpus in `examples/cypher/` plus a
generated set of traversals:

- `query on a partial session with demand` **equals** `query on the full graph`: same rows as a multiset, in order with a total
  `ORDER BY`, same columns, same errors; for `count`, the same number.
- With the block order shuffled, blocks padded with unasked nodes, the demand answered whole, one level per round, and one node per
  round; text path = value path.
- **Minimality:** the union of the ids demanded over the rounds is a subset of the nodes the full-graph run reads (never a node the
  query does not need), for monotone queries without `LIMIT`.
- **Never silent:** for every query and every cut, either `complete: true` and the answer equals the full graph's, or `complete:
  false` and the rows are a subset (or the count a lower bound) of the full answer. No third outcome.
- The session is **byte-identical** after the query: `export`, revision, layout version, change log (`changesSince` unchanged),
  `memory` of members.

**Block tampering** (as steps 1, 4, 5a): a block that drops an edge but keeps the count; counts that differ from `edges`; an edge
the session's boundary does not have, or one missing that it has; a far end in neither `nodes` nor `missing`; a block of another
store revision, or two revisions in one request; a duplicated or a parent-cyclic node; a block that claims a node `complete` that
the session holds as a member with other adjacency; a host that never resolves (`maxRounds` reached). Each: refused or stopped, the
session unchanged, and **no row derived from a refused block**.

## Alternatives considered

- **Suspend and resume** (section 1). Rejected: breaks the pure core; the repeat costs rounds, not correctness.
- **Loaded blocks become members by default** (section 3). Rejected for queries: a read must not move the revision, clear the log or
  trigger layout; it stays available as `retain` over the step 4 path.
- **Summing `maxSteps` over rounds.** Rejected: the answer would depend on the round split.
- **Demand one id per round, or truncate a large demand to its first `maxDemand` ids and continue.** The first multiplies rounds by
  the width of a level; the second is deterministic but turns a question the host could refuse into a long loop. A demand over the
  limit stops with its size, as in step 1.
- **A lower bound by default** for `count` and a subset for rows. Rejected: a caller who did not ask for it would read it as exact.
- **Partial `min`, `max`, `sum`, `avg`, top-`k`, negation with a flag.** Rejected: there is no bound that means something; refuse
  and demand.
- **Evaluate the whole traversal in the store** (a recursive query) and send rows. The right answer for unbounded and global
  questions and for a store that has the question's own language; it does not give the engine's semantics, functions or limits, and
  not the same answer in all three modes. The reach hint is the middle: the store does the cheap part (adjacency closure), the
  engine does the query.
- **Predict the scope** from the query. The engine does not guess (ADR 0043 section 8).

## Consequences

- A host that follows chains across a hierarchy can run its query on a part of the graph and get an answer that equals the full
  graph's, or one that says what it did not load. If the measurement of section 9 fails, the rounds go to the store and this ADR costs
  a document and 8a's measurement.
- The query layer gains one optional seam method and an overlay store; the core stays synchronous, pure and without I/O.
- Every query operation has a class (table of section 6) that is tested against a full session.
- A query that stays inside complete parts is complete even on a session with stubs; callers that use `demand` see `complete: true`
  more often than `reason: "scope"` allowed. Callers that do not pass it see no change.
- Block volume per round is the cost of statelessness; the three levers are listed in section 7.
- Row order without `ORDER BY` is not promised to equal a full session's; `LIMIT` without `ORDER BY` returns any valid `k`.

## Open questions for the host

1. **What does a typical effect chain look like?** Hops per module crossing, modules reached, fan-out per hop, and the size of the
   largest hub on it. This decides level by level against the hint (section 9), and whether the hub rule stops real queries.
2. **Which edge types does a traversal follow?** If nearly all of them are excluded (containment, reference edges), blocks complete
   **per type** would cut block volume sharply. ADR 0043 section 2 records stubs per direction and type; the block contract as built
   is both directions and all types. A typed block `{types}` with typed `counts` is a contract extension (and a conformance case
   in ADR 0042) that this ADR does not take; the host's answer decides whether to.
3. **Visibility policy at a hidden element** (section 8): does a chain stop there, or does it skip over it? And may the demand
   itself (which ids a query reads) be shown to the principal?
4. **Is a partial answer ever acceptable** (subset, lower bound), or must the user get exact or a refusal? This decides whether
   `allowPartial` is built (8b, 8c) or only the refusals.
5. **Latency in numbers:** the round trip between the engine's host and the store, the p95 a block of a hub costs, and whether the
   reach hint's closure is one recursive read in the store or several calls.
6. **Retention:** does the user usually ask a follow-up around the same part (then `retain`, with step 6's budget and pinning), or
   is each chain a one-off?
7. **Which other reads belong here?** `trace`, `neighbourhood` and `find` are typed reads with `completeness` today. The same seam
   serves them (a traversal is a traversal); is the Cypher `query` enough for the host, or are the typed reads wanted first?
8. **Row order and `LIMIT`:** is "any `k` rows, `ORDER BY` for a reproducible choice" acceptable, or must a caller get a stable
   first page without a sort key?
9. **Writes during a query:** the session is pinned to one store revision per loop (section 7); a store change mid-loop restarts the
   loop at the new revision. Is a restart acceptable to a user, or should the answer be given at the old revision with its
   revision stated?

## Not decided here

- The typed block (open question 2) and a directional block (a stub's adjacency per direction is recorded, a block is both).
- The transport message of a replica's block demand (ADR 0032 question 11; step 7).
- The validated-block cache (8f, only on measurement).
- Queries that write (frozen, ADR 0039); a write on a scope session stays refused (step 2).
- Distributed or multi-session queries (ADR 0043 section 8).
