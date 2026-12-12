# ADR 0044: Queries and traversals on a scope session that demand their missing frontier and resume

Date: 2026-12-11.
Status: proposed. A design for review; stage 8a is built (addendum "Stage 8a as built" at the end), 8b to 8f are not. Provisional throughout. Issue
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
| 4 | Determinism | The demand of a round is a function of (session state, resident overlay set, query, parameters). Once a run reads no open end, its answer equals the full graph's for any block order, padding and round split; row order is defined only with `ORDER BY`, and `LIMIT` without it returns any `k` rows. |
| 5 | Budgets | `maxSteps` stays per run and defines the answer; `maxRounds`, `maxDemand` and an overlay size bound stop the loop; a stop is an error, or with `allowPartial` a flagged partial answer. Eviction never runs during a query. |
| 6 | Partial semantics | Three classes, carried **as a type of each value**: exact, **subset** (positive patterns), **lower bound** (`count` and degrees). Only monotone uses of a lower bound keep it; everything else is refused or demanded, never answered partially. A partial answer is never `complete: true`. |
| 7 | Protocol | The step 1 envelope, `blocks` and `round`, on the `query` request; `queryWith(text, loadBlocks)` in `@arqlet/engine-client`; stateless, so it runs in all three modes. |
| 8 | Visibility | The host filters before it builds blocks; counts after the filter; no stub for a hidden node. A host obligation, checked as far as the engine can. |
| 9 | Latency | p95 under 1 s needs at most about 6 level-by-level rounds at 100 to 150 ms, or one to two rounds with a reach hint. Unmeasured. |
| 10 | Build plan | Step 8a to 8f. 8a builds the executor-side open flag (in `Adjacency`, not at the store seam) with expand, then var-length with budgets, `count`, `shortestPath`, `EXISTS`, then the client, hint and promotion. Each with an equivalence oracle. |

## 1. Mechanism: repeat, not suspend

**Today's state, in code.** The executor does not read the store once per use. It reads adjacency through the per-run lazy cache
`Adjacency` (`crates/query/src/adjacency.rs`): `Run::adj_range` calls `Adjacency::range`, which calls `GraphStore::edges_into` **once
per (node, direction) per run** and serves every later read from a flat array. Expand, var-length, `shortestPath` and `EXISTS` all go
through `adj_range`. Two planner paths read more than the outer rows need: the degree pass (the maximum degree per direction, a direct
`edges_into` of every node, outside the cache) and `multi_build` (the multi-source `EXISTS`, a reverse breadth-first search from
all targets, through `adj_range`). The property demand wraps the store in
`Watching` (`crates/query/src/demand.rs`): an unknown property reads as null, is remembered, and the run goes on; its result is
discarded and the host loads what was remembered. That works for properties because a property read is a read of the store each
time. For adjacency it does not: **a wrapper at the store seam sees only the first read of a (node, direction)**. It cannot say
which later decision used an open end (taint, section 6), and it cannot say at which walk depth a read happened. The runtime already
keeps nothing between rounds.

**Decision.** The same loop for structure, with the open flag in the executor, not at the store seam. This is the main design item of
step 8a.

- The store seam gets one optional method, `open_end(node, direction) -> bool` (default `false`: complete), true for a stub that no
  block has resolved. `Adjacency` asks it when it loads a (node, direction) and keeps the answer **per node and direction** beside
  the offset. `Run::adj_range` returns it with the range, and **every use of `adj_range` checks it**: the expansion of a pattern
  step, the var-length walk, `shortestPath`, `EXISTS` (including `multi_build`, section 2). A use that has the flag records the node
  in the run's frontier set with the smallest walk depth at which it was read, and sets a bit on the decision that used it (the
  `read_open` of section 6). The walk depth of a read is known where the read happens: the depth of a var-length level, the BFS
  depth `dist` of `shortest_search`, zero for one hop.
- An open node's `edges_of` returns the edges the session knows (section 3), never an invented edge.
- The run **continues** with what is resident. It does not abort at the first miss. One round therefore collects the whole frontier
  that the resident part exposes to this query, which is the breadth-first level of the walk. The result of a run that read an open
  end is discarded unless the decision it made is independent of it (section 6: a found `EXISTS`, `LIMIT` reached).
- Next round: the host loads, the request repeats with all blocks and `round + 1` (section 7).
- `Frontier` (beside `Watching`) is the type that holds the recorded set. It keeps **sorted sets only** (`BTreeSet`, `BTreeMap`),
  never a hash iteration order, so the demand has no locale, hasher or `usize` difference between native and WASM.
- **Rounds are monotone**: more resident nodes never remove a row that an earlier round found (a positive pattern only gains
  matches), and the open set is finite, so the loop terminates at the latest when no open end is read, or at a budget (section 5).

**Cost of repeating.** Let a query cross `d` levels beyond the resident part. It needs `d + 1` runs, the last of which answers.
**Each run re-walks the resident prefix**: round `r` has the work `W_r` of everything resident, which is everything that rounds
`0..r` loaded. For a chain (`f = 1`, the case of a path through modules) `W_r` grows by one level per round, so `W_r` is about
`r * w` for the work `w` of a level, and the total is about `w * d^2 / 2`, not `(d + 1) * w`: **quadratic in the depth**. For a
fan-out `f > 1`, `W_r` grows geometrically and the sum is at most `W_last * f / (f - 1)`; that figure is an **upper bound**, because
with dedupe the fan-out saturates and the levels grow more slowly than `f^r`. A second cost is volume: every round resends and
re-validates all blocks (step 6 notes `O(h^2)` for a tree of height `h`). Both are cut by a host that answers with more than
asked (the protocol allows it) and by the reach hint (section 7). Neither is measured; step 8a measures the engine side first
(section 9).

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

A demand names **adjacency of nodes that are not members and not resolved in the overlay**. A member is not demanded: the session
holds every boundary edge of a member with its far end's id (section 3), so a member's adjacency is complete. All blocks are the step 1 `{on: "adjacency", ids, direction: "both"}`. What each operator demands:

| Operator | Reads an open end when | Demands | Not demanded |
|---|---|---|---|
| Expand (one hop) | the start node of the step is open | every open start node of this step, over all rows | the nodes it reaches (their identity is in the block's `nodes`, kind and label included) |
| Var-length `*a..b` | the walk reaches an open node at depth `< b` | every open node reached at depth `< b`, with its depth | nodes at depth `b` (the walk reads no adjacency there); with `*` the bound is `maxHops` (default 64) |
| `shortestPath`, `allShortestPaths` | the search expands an open node | the open nodes the **exactness rule** of section 6 requires (`d(s)` from the `dist` map of `shortest_search`), in BFS depth order | open nodes further out than the rule needs |
| `EXISTS { ... }`, pattern predicates | the subquery reads an open end and decides `false` | the same as expand inside, **per outer row**; a subquery that finds a match demands nothing | |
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
existing `payload` path). This is the argument for the host answering with more than asked. A predicate on an **edge** property
(`edge_fits`) needs the property demand of the edge too, and the edges of a boundary entry carry only kind and weight (section 3), so
a filter on an edge property adds a third round to a level-by-level walk or to a hinted one (about 3 rounds, not 2: structure,
then properties, then the run). `min 0` and `from == to` (a zero-length path) read no adjacency and are unaffected.

**Planner passes and strategy.** The degree pass and `multi_build` read adjacency of nodes unrelated to the outer rows, so they are
not "no reads" and not simply skippable:

- The **degree pass** (`exec.rs`, the loop over `node_count()`) reads the resident store directly and does not go through
  `Adjacency`, so it records no open end. It only chooses a strategy (the cost gate `cost <= max_steps / 8`). Its result depends on
  the resident sizes, which change from round to round, so **the strategy may switch between rounds**. A strategy never changes an
  answer, only the steps; this is why `maxSteps` needs the rule of section 5.
- **`multi_build`** (a multi-source `EXISTS`: one reverse BFS from all targets, its `reaches` bits shared by every outer row) reads
  open ends unrelated to any one row and gives each row a bit that depends on all of them. It would be tainted wholesale. The
  decision: **`EXISTS` on a store that has open ends runs the per-row path**, so a row's taint is its own. The shared search is
  used only when `has_open_ends()` of the run's store is false (the overlay has resolved every node it may read). The strategy
  gates on `edge_count` (the shared-search limit `2 * edge_count`, the first-k gate) are as above: a function of the resident set,
  never of the answer. The cost is that a query with `EXISTS` and a large resident part is slower on a partial session than on a
  full one; step 8e measures it.
- A seek by property or label over a partial session is skipped as it is in partial runs today; the scan it falls back to is flagged
  `scan`.

## 3. Where the loaded blocks go: a query-local overlay

**Decision (recommended):** the blocks of a query form an **overlay** beside the session's members for the duration of the request,
and are discarded with it. Promotion to members is a separate explicit step.

What `edges_of` returns. The session (ADR 0043 sections 2 and 3) holds, per member, every **boundary edge as an entry with its far
end's id**: `{edge, kind, source, target, member, direction, end, other, weight?}`, with `end` one of `stub`, `unresolved` or `noTarget`
(`crates/runtime/src/scope.rs`), and the stubs as nodes with id, kind, label and parent but with the adjacency `notLoaded`. The counts
are derived from those entries. Not held: the properties of a boundary edge beyond kind and weight (property demand), and any edge
between two stubs. So, on the run's store (members, stubs and overlay together):

- **A member** returns its internal edges plus **all** its boundary entries whose end is `stub`; the far end is the stub node. The
  member is complete: it is **not** an open end, whatever its boundary count. An entry whose end is `unresolved` or `noTarget` is a
  certified dangling edge (not a node the walk can reach) and is excluded as an unresolved edge is today.
- **A stub** that no block has resolved is an **open end**: its `edges_of` returns exactly the boundary entries that name it (the
  edges to members), and `open_end` is true. A walk may arrive at it and match its kind and label; it cannot leave it.
- **A stub after its block loaded** is resolved: its adjacency is the block's, which must contain every boundary entry that names it
  and no member edge that the session lacks (`blockMismatch` otherwise, as step 4). The block's far ends that are not members
  become stubs of the overlay (open) or are already resolved.
- **An edge between two stubs** is not in the session. It exists only in the block of one of them, and appears when that block is
  loaded. Before that, the walk cannot see it, which is the open end.

The run's store is the session's members, its stubs and the overlay's nodes, all ordered by id (section 4). The overlay is built from
the blocks of the request, certified by the step 1 contract; the engine keeps it only for the run.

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
answer. Both together are therefore offered, one by default and one explicit; the engine has a single new mechanism. What `retain`
means for the answer: **the answer is already given and is never changed by it.** If the budget of step 6 refuses the promotion, the
answer stays valid and the result reports the retention as failed (`retained: false`, with the refusal). If the store revision moved
meanwhile the promotion is `stale` (as any expansion) and is reported the same way, without a restart of the query. A successful
promotion only **shrinks the overlay of the next query**: nodes that are members need no block. Who holds the blocks: the host loop
holds them (it passes all of them every round). In Split mode the replica is sent the blocks every round, and the replica's own host
loop is the one that keeps them for a promotion.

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
expansions (edges in order of their ids, as the store contract says) are functions of ids, not of arrival. The merge of the members
and the overlay by id costs `O(resident)` per round, on top of the run. Then:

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

**`maxSteps` under an open frontier.** Work is **not monotone in the graph**: a `LIMIT` stops early once enough rows exist, an
`EXISTS` stops at its first match, and the strategy switches with the resident sizes (section 2). A run on the resident part may
hit `maxSteps` where the same query on the full graph, or on a larger resident set, finishes in a few steps (a block that
satisfies the `LIMIT` is not loaded yet). So a `maxSteps` stop in round `k` on a run that **read open ends** is never presented as
"the full run would also exceed". The core does one of two things: it demands the open ends the run read before the stop (when
there are some and a demand is within the bounds), and repeats; or, when it cannot, it answers `{ok: false, error: "frontier",
reason: "work"}` with `undetermined: true`: the budget was spent on a part, and nothing is said of the whole. Only a `maxSteps`
stop of a run that read **no** open end is the `maxSteps` error of ADR 0021.

`overBudget: "answer"` (ADR 0021) keeps its meaning for `maxSteps`: rows found at the step limit and `truncated`. On a scope session
it also carries the completeness record, and the two flags are independent.

## 6. Semantics over a partial frontier

The rule: **a partial answer is never presented as complete, and a result that cannot be given meaning on partial data is not given.**
Each plan is classified by its operators (the lowered plan is available, as for `demand::analyze`); the **first match wins, in the
order of the table**, so the negative rows come before the positive pattern.

| Construct | While the frontier is open | After the demand is answered | Partial answer allowed |
|---|---|---|---|
| `OPTIONAL MATCH` | a null row from an empty optional match is **not in the full answer** if the match exists beyond the frontier: absence, as `NOT EXISTS`; a row that found a match is true | demands the open ends the optional pattern read | **no**, unless every open end it read was resolved |
| `EXISTS { }` false, and every `NOT EXISTS`, `NOT`, `<>` against an aggregate | **absence is what incompleteness destroys**; false is tainted when the subquery read an open end | demands those open ends | **no** |
| `SKIP k` | the first `k` rows of a subset are not the first `k` rows of the answer | demands every open end the pattern can reach | **no** |
| `ORDER BY ... LIMIT k` | the top `k` of a subset is not the top `k` | demands every open end the pattern can reach (bounded by the pattern, `maxHops`, `maxDemand`) | **no** |
| `sum`, `avg`, `min`, `max`, `collect` | meaningless as a bound | demands the open ends | **no** |
| `shortestPath` / `allShortestPaths` | the length found is an **upper bound**; a shorter path may pass an open end | demands per the rule below | **no**: only a found path with the rule satisfied is exact; otherwise refused |
| `count(x)`, `count(DISTINCT x)`, a degree, `size((n)-->())`, a pattern comprehension, `count { }` in value position | a **lower bound** (a value of that class, below) | exact | **lowerBound** (`lowerBound: true`) |
| `LIMIT k` with no `ORDER BY` over a positive pattern | if `k` rows were found, they are a valid answer: **no demand**; fewer than `k`: demand the open ends | exact (any `k` rows) | subset |
| `ORDER BY` without `LIMIT` over a positive pattern | the rows found, sorted, are a sorted subset: sorting does not break the class | exact | subset |
| Positive pattern: `MATCH`, `WHERE` without negation, var-length, `DISTINCT`, projection | each row found is a true row; rows may be missing | exact | **subset** |
| `EXISTS { }` true | exact (found) | | |
| `UNION` | each branch classified; the answer takes the weakest | | the weakest |
| `UNWIND`, `WITH` | classified by the values they carry (below); a `WITH ... LIMIT` is the `LIMIT` row, a `WITH ... ORDER BY` the `ORDER BY` rows above | | |
| Scan of a kind without an id anchor | ranges over members only | cannot be completed by demand | subset, reason `scan` |

**Values carry their class.** The class is not a property of the clause that passes a value through. It is a **type of each value**:
*exact*, *subset* (a collection that may miss elements) or *lower-bounded* (a number that may be too small). `WITH` and `UNWIND` do
not "pass the class through"; they pass the values, and each value keeps its class. A lower-bounded value used **monotonically**
(`>`, `>=`, `+` with an exact or lower-bounded value, `count` of it as a number) stays lower-bounded and, in a predicate, a result
that is true stays true. Anything else uses it non-monotonically and is refused or demanded: `WITH count(*) AS c WHERE c = 0`,
`WHERE c < 3`, `RETURN c = 0`, `<>`, `NOT c > 2`, an `IN`, any function of it. The same holds for every construct that produces a
lower-bounded value: `count(*)` (aggregate), `size((n)-->())` and a degree expression, a pattern comprehension (a subset list, whose
`size` is lower-bounded and whose `[0]` is not meaningful), and `count { }` in value position. A subset collection used in `size`,
`IN` or `collect` is classified the same way. The classification is a function of the lowered plan: it follows each slot from the
operation that binds it to the operations that read it, as `demand::analyze` does for properties.

**Taint, not blanket refusal.** A result is tainted only if the run read an open end *that the result depended on*. A positive
`EXISTS` that found its match did not depend on an unread branch; a `NOT EXISTS` that found nothing, while the subquery read an open
end, did. The executor carries one bit per evaluated decision (`read_open`). It is set where `Run::adj_range` returns the open flag
(section 1): the flag lives in `Adjacency` per node and direction, so a **later** read of an already loaded open node sets it
again, which a wrapper at the store seam could not do. A plan whose negative decisions are all untainted answers `complete: true`
even on a session with stubs. This is also why a query that stays inside complete parts is complete (ADR 0043 section 5: the record
is about what the answer read).

**`shortestPath` exactness rule.** Let the search expand from the start in BFS order, and let `d(s)` be the distance from the start
at which an open node `s` was reached in the partial graph. If a path of length `L` is found, a shorter path (length `< L`) has to use
an unknown edge of some open node `s` and costs at least `d(s) + 1`. So the path of length `L` is the shortest **if no open node has
`d(s) <= L - 2`** (for `allShortestPaths`, no open node has `d(s) <= L - 1`, since a path of equal length also counts). The demand
is the open nodes with `d(s)` at or below that bound, in depth order; each round either lowers the bound's open set to empty or
finds a shorter path. When no path is found, the answer "no path" is exact only if no open node was reached at all; otherwise it is
demanded, up to `maxHops`. The argument, spelled out: a path shorter than `L` that is not in the partial graph must contain an edge the partial graph does not
have, and every missing edge is incident to an open node (a resolved node has all its edges), so it contains **the first open node on
that path**, reached from the start by edges the partial graph has. That node `s` is at a partial distance `d(s)` (from the `dist` map of
`shortest_search`), and the rest of the path has at least one more edge, so its length is at least `d(s) + 1`. `d(s)` is exact for the first open
node on the path, because the prefix before it is in the partial graph. Predicates on edge properties in `edge_fits` need the property
demand of the edges first (section 2); until they are resident the search skips those edges, so the same rule applies after the
properties are loaded. A zero-length path (`min 0`, `from == to`) reads no adjacency and is unaffected. The rule is conservative (it ignores the other end's distance) and exact in the sense that it never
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
 demand: {blocks: [{on: "adjacency", ids, direction: "both", reach?: {hops, direction?, types?, maxNodes?}}], columns?, rows?, round},
 demandSize, steps}
```

`round` is the request's plus one. `reach` is an advisory **hint**: the run may read up to `hops` further levels from these ids
(from the remaining bound of a var-length, or `maxHops`), over `direction` (the pattern's: `out`, `in` or `both`) and `types` (the
pattern's edge types), and `maxNodes` is a **cap on the size of the closure** the host should return (the engine's `maxDemand` and
`maxOverlay` apply as always). What the host needs for it is **a recursive adjacency read bounded by hops, direction and type,
returning complete blocks for every node of the closure, the last level included** (the engine reads the adjacency of a node at
depth `hops - 1`, so the nodes at the last level need their blocks too, or the walk meets open ends again). The engine accepts the
answer as it accepts any larger one, because every block is certified alone. It never changes semantics; it changes the number of
rounds from `d + 1` to two, and to about three where a filter on an edge property needs its property round (section 2). With `*`
the hops are `maxHops` (64): the closure is **close to the whole component**, which is why `maxNodes` exists and why the hint of an
unbounded `*` is not given unless the host asked for it. The default `maxRounds` of 16 is **below 64**: an unhinted `*` stops at
`maxRounds` with the stop answer of section 5 (`error: "frontier"`, `reason: "rounds"`, and with `allowPartial` the flagged subset),
not with the full answer.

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
query answer plus `rounds` and `loaded`. `retain: true` calls `expandScope` with the blocks the loop holds after a complete answer (what it means for a refusal, a `stale`
revision and the next overlay is in section 3).
It adds a `.d.ts` beside the module (CLAUDE.md).

**Three deployment modes.** The operation is a pure function of request and session, like `openScope`, so:

- *Backend-only:* the backend loops over its adapter and answers the browser.
- *Split:* the backend (which has the store) answers a replica's demand; the replica runs the query on its partial replica with the
  blocks it receives, and the demand message is the open transport question of ADR 0032 (question 11). A replica never claims more
  than its primary.
- *Browser-only:* the page's own adapter loads, and the WASM engine runs the same requests.

**Text path and value path.** The text path (`run`, the WASM ABI) parses all blocks again each round; the value path (`run_value`,
in-process) does not. Both must give the same answers and the same demands (tested as in step 4). The `O(h^2)` block volume of
section 1 is paid on the text path, and in WASM the blocks cross the module boundary as a copy **every round** (all blocks, not only
the new ones); the measurement of section 9 includes that copy; the remedies, in order: a host that pads, the reach hint, a droppable validated-block cache (8f).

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
- `t_store`: the one figure in the repository is `benchmarks/results/storage-pg-jsonb-20261210.md` (findings 1 and 2): `loadScope`
  with k = 2 through an overlay of depth 3 (the lateral form) takes **2.3 to 5.1 ms**, on the base tables 0.7 to 1.7 ms, at 1M nodes on
  a developer machine under load, the store local (no network). It is a **local floor on an assumed schema** (the adapter's own
  SQL, finding "the read has to be written per id"), for a depth-`k` read, not for a block of a hub, and says nothing of production.
- `t_net`: unknown, and decisive for level-by-level (a round trip of 20 ms makes 12 rounds 240 ms before any work).
- `t_parse + t_run`: the repeat. Step 8a measures it on the resident sizes of a chain and a fan-out, native and WASM, with the
  engine's counted steps (`execute_counted`), **and the copy of all blocks across the WASM boundary each round**, not only the
  native run.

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
| 8a | **The executor-side open flag**: `open_end` on the store, the flag per node and direction in `Adjacency`, checked at every `adj_range` use, the walk depth of a read, the `read_open` bit per decision, and `Frontier` (section 1). This is the main item of the stage: taint (8e) and `shortestPath` (8d) depend on it. With it: the overlay store, the `demand: {structure}` request and the demand answer on **expand and var-length expand over positive patterns**, on neighbourhood and subtree scopes, stateless and in a session; the `multi_build` and strategy rule of section 2 (`EXISTS` on open ends runs per row). Engine-side measurement (section 9a). | **Equivalence oracle** and its companions, below; the demand is the same for the cached and an uncached read of a node (a node read twice by two steps is demanded once, and tainted at both); the strategy switch changes no answer |
| 8b | Var-length with bounds, `LIMIT` early stop, the budgets (`maxRounds`, `maxDemand`, `maxOverlay`), the stop answer and `allowPartial` for the subset class | Stop at each bound gives the flagged answer, never `complete: true`; `LIMIT k` demands nothing once `k` rows exist and demands while fewer; `maxSteps` independent of the round split; **a query that hits `maxSteps` on the resident part but completes in a few steps once a block that satisfies its `LIMIT` is loaded: the answer is the demand (or `undetermined`), never the `maxSteps` error** |
| 8c | `count` as a lower bound; refusal of the "no" rows; the value classes of section 6; the classification table as a function of the plan, with `EXPLAIN`-style output of the class | A table-driven test of every row of section 6 against the corpus: refused or flagged, never silent; **oracles for the propagation of a lower bound through `WITH` aggregates (`WITH count(*) AS c WHERE c = 0`, `c > 0`, `RETURN c = 0`), for `SKIP`, for `OPTIONAL MATCH` (a null row that the full graph does not have), and for degree expressions (`size((n)-->())`, pattern comprehensions)** |
| 8d | `shortestPath` and `allShortestPaths` with the exactness rule (on the `dist` map and the flag of 8a) | Against an independent BFS on the full graph over random graphs: exact length, never a longer path as shortest; a graph where the shorter path goes through an open node at the bound; "no path" only when exact |
| 8e | `EXISTS`, `NOT EXISTS`, `OPTIONAL MATCH` with taint (the bit of 8a); id seeks of non-members; certified absence by `missing` | Taint: a `NOT EXISTS` over an open end demands, over complete parts it answers `complete: true`; an unknown id is certified absent by the block, not guessed; a multi-source `EXISTS` on a store with and without open ends gives the same rows |
| 8f | `queryWith` in `@arqlet/engine-client` (+ `.d.ts`), the reach hint, `retain`, the playground control, the droppable validated-block cache if 8a measured the need, the measured gate of section 9 | Loop tests as for `expandScopeWith`; `retain` equals `expandScope` with the same blocks, and its refusal or a `stale` leaves the answer unchanged; **an interleaving test of property demand and structure demand (`Watching` layered with `Frontier`: a property of a node that arrives in round `r`, a filter on an edge property per hop)**; the three modes; a results file |

**The equivalence oracle (8a, extended per stage).** Over random graphs with cycles, self-loops, parallel edges, containment and
unresolved edges, random scopes (neighbourhood and subtree) and the supported cases of the corpus in `examples/cypher/` plus a
generated set of traversals:

- `query on a partial session with demand` **equals** `query on the full graph`: same rows as a multiset, in order with a total
  `ORDER BY`, same columns, same errors; for `count`, the same number.
- With the block order shuffled, blocks padded with unasked nodes, the demand answered whole, one level per round, and one node per
  round; text path = value path.
- **Minimality:** the union of the ids demanded over the rounds is a subset of the nodes the full-graph run reads (never a node the
  query does not need), for monotone queries without `LIMIT`. **Caveat:** the strategy of the run depends on the resident sizes
  (section 2), so a strategy that reads more nodes than the full graph's would break the property while changing no answer. The oracle
  compares the demand with the nodes read by the **per-row strategy** (which `EXISTS` on open ends already runs), and a failing case
  is a strategy finding, not a wrong answer.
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
  for the queries that anchor and traverse, more often than `reason: "scope"` allowed. A **scan** of a kind never reaches
  `complete: true` on a scope session (section 2). Callers that do not pass it see no change.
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

## Addendum 2026-12-12: stage 8a as built

Issue [#582](https://github.com/intentweave/arqlet/issues/582). What 8a builds is what the stage table of section 10 names: the open
flag in the executor, the overlay, the `demand: {structure: true}` request and the demand answer, for **expand and variable-length
expand** (and, because they go through the same adjacency read, `shortestPath`, `EXISTS` and pattern predicates, conservatively),
on neighbourhood scopes (tested; the overlay reads only the scope record and the step 1 contract, so subtree and labels scopes
use the same code, but 8a has no test of them), in a session and stateless (a `snapshot` that carries `partial`). Provisional, opt-in. Where the ADR left a
choice the simplest was taken; every such choice is listed.

**The open flag (section 1).**

- `GraphStore::open_end(node, direction) -> bool` (default `false`, so every existing store and answer is unchanged).
  `Watching` forwards it. `ModelStore::with_open_ends(ids)` marks nodes by id (`has_open_ends`, `has_node`).
- `Adjacency` (`crates/query/src/adjacency.rs`) asks it once per (node, direction) when it loads the edges, keeps the flag per
  direction, and records the node in a sorted set on **every** read of an open end, the first or a later one (the point of putting it
  in the executor, not at the seam). `execute_frontier` (beside `execute_counted`) returns `(result, steps, Frontier)`; `Frontier`
  (`arqlet_query::demand`) is a `BTreeSet<NodeId>`. A run that is repeated for the `1` against `1.0` rule (#414) gives the union of
  both runs.
- **Not in 8a:** the walk depth of a read and the `read_open` bit per decision. Both serve later stages (the exactness rule of 8d,
  taint of 8e); 8a needs neither, because **every run that read an open end is discarded, whatever it decided**: its rows and its error
  are not an answer, only the frontier is. That is the conservative end of the taint rule: no `LIMIT` early stop (8b), no found
  `EXISTS` (8e), no partial answer. A run that reads no open end is exact. `shortestPath` demands every open node its search read, not
  the nodes the exactness rule needs (8d narrows it); `multi_build` (a multi-source `EXISTS`) records the open ends it reads, so the
  wholesale-taint problem of section 2 does not arise (the whole run is discarded), at the cost of demanding more than the per-row path
  would. The degree pass still reads the store directly and records nothing (it only chooses a strategy).

**The overlay (section 3).** `crates/runtime/src/scope/overlay.rs`: from the session record and the request's blocks, for this request
only, a graph of the members (with the parent the store has, from `reparented`), the stubs, the nodes of the blocks, every edge the
session or a block states, ordered by id. Certification beyond step 1's `load_blocks` (one revision, counts, `missing`): a block that
names a **member** must list exactly the session's edges of it; the block of any other node must list every boundary entry that names
it and may reach a member only by an edge the session holds; a block's node and edge must equal the session's; else `blockMismatch`
(a block of another store revision, or a request for one, is `stale`). Boundary entries whose end is `unresolved` or `noTarget`
are certified dangling and are not edges of the graph, as on a full session. Open nodes: every node that is not a member and that no
block resolved (listed in the block's `ids`). `PartialEnds {open, absent}` (the ids a block declared missing) is what `arqlet_query_json::run_partial`
takes. The session, its revision, change log and replicas are untouched (tested: `export` is byte-identical after a query that
demanded and loaded); the blocks are not kept (the next request finds none). Promotion (`retain`) is 8f.

**The request and the demand (sections 5, 7).** `demand: {structure: true, maxDemand?}` and `round` on the `query` request, with
`blocks`, `storeRevision` (or `revision`). Without `structure` the request is as before (`reason: "scope"`); on a session without a
scope `demand` is ignored (a host can run one loop against both). The answer while a run reads an open end:

```
{ok: false, error: "demand", demand: {blocks: [{on: "adjacency", ids, direction: "both"}], round: round + 1},
 demandSize, steps}
```

`ids` are the open nodes the run read, once each, sorted, **plus the ids the plan names** (`{id: 'x'}`, `{id: $x}`, a literal or a
string parameter) that the overlay neither has nor has certified absent: this is the id-seek demand of section 2 (row 5), done in 8a
because without it a query anchored at a node outside the scope would read as an empty answer; the host's `missing` certifies absence.
More than `maxDemand` ids (default 10 000) is `{ok: false, error: "demandTooLarge", demandSize, maxDemand, steps}`, as in step 1. A
request key of the ADR that is not built (`maxRounds`, `maxOverlay`, `allowPartial`) is **refused, not ignored**. The reach hint is not
built (8f). A property demand and a structure demand in one run: structure first (no `columns` in that answer); with
a source that loads on demand the property demand follows once the structure is resident.

**The answer once no open end is read.** The rows are those of `run`, plus
`completeness: {complete, storeRevision, rounds, loaded: {nodes, edges}, rows?, reason?}`. `complete` is false when
(a) the plan has a **scan** that no constant id anchors (`demand::scan_anchors`: a label scan, a scan of every node, an id computed
per row, a scan inside an `EXISTS`): `rows: "subset"`, `reason: "scan"`, because a scan ranges over the nodes the overlay holds; or
(b) the run read a property of a node or edge outside the session (a stub or a node of a block has no content in the session): `reason:
"properties"`, so that an absent value is never read as if the node had none. The ADR's value classes (exact, subset, lower bound),
the refusal of the non-monotone rows and `allowPartial` are 8b and 8c; in 8a a delivered answer is **always exact** (anchored,
`complete: true`) or flagged as above, and everything else was a demand.

**Exact means the same rows, not the same order or pick.** The overlay orders nodes and edges by id (`BTreeMap::into_values`), the
full graph by store order. A `complete: true` answer therefore has the full graph's rows up to **row order and tie-breaks**: row
order, `LIMIT k` without `ORDER BY`, `collect()`, `head()` and the first path `shortestPath` picks may differ, unflagged. A query
needs a total `ORDER BY` for an identical sequence. Tested with the full graph as the oracle: anchored `OPTIONAL MATCH`, `NOT EXISTS`,
`count`, `collect` (lists compared sorted), `UNION` (and `ALL`), `DISTINCT`, and `LIMIT`/`SKIP` with a total `ORDER BY` (identical
sequence).

**Known gap of 8a: non-monotone plans over a scan.** `rows: "subset"` holds only for a monotone plan. A plan with an aggregation
(`count`, `min`, `max`, `avg`, `collect`), a negation or existence test (`NOT EXISTS`, `EXISTS`), `OPTIONAL MATCH`, `LIMIT`, `SKIP` (so
also `ORDER BY ... LIMIT`) or `shortestPath` over a scan that no id anchors can change or add a row when nodes are missing, so its rows are
not even a subset. Such an answer is `complete: false, rows: "unknown", reason: "scan"`. 8a still delivers it, flagged; stage 8c refuses it
or demands the scan, as the table of section 6 says. Tested for both labels (`rows_are_a_subset_over_a_scan_only_for_a_monotone_plan`).

**Smaller points.** `explain: true` or `EXPLAIN` together with `demand` is refused (nothing runs, so there is no completeness to tell).
A run that the host cancelled (`stop`) after it read an open end answers the cancel, not the demand. `scan_anchors` also reads the
expressions of expansion properties and node checks. When a request has both a scan and a read of an outside property, `reason` names
only the first (`scan`). A request without `storeRevision` and without blocks is read against the session's revision (nothing to compare
it with); a host that sends `storeRevision` with every round gets the `stale` refusal of a changed store, so it should. A resolved
member's block must agree with the session on the parent too, not only kind and label.

**Choices.** `maxRounds` is the host's loop in 8a (a block that resolves every demanded id guarantees progress). The 8a test loop cap
is 40 rounds. `Frontier` depth is deferred (above). The shared-read path (`run_shared`) declines these requests, so they take the
exclusive way that builds the overlay.

**Tests.** `crates/query-json/tests/partial.rs` (the open flag and the demand: once, sorted, both directions, a node read by two steps,
an error of a run that read an open end is not an answer, the request keys, structure before properties) and
`crates/runtime/tests/scope_query_demand.rs`: over a graph with a cycle, a self-loop, parallel edges, a container, an edge to an id
the store lacks and an edge without a target, **14 traversals** (one hop from a member and from a stub, both directions, bounded and
unbounded var-length, var-length against the direction from a non-resident node, a two-hop mix, `count`, `EXISTS`, `shortestPath`,
an isolated node, an id the store lacks) from three scopes; each repeated answer equals the full graph's rows and columns and is
`complete: true`; the answer is the same for a reversed block order, blocks padded with unasked nodes and any split into rounds; the
first demands name exactly the frontier the walk read (`c`, then `d`); a query that reads no open end loads nothing; a scan is
flagged `subset`; the outside property is flagged; block tampering (an edge dropped with its count adjusted, counts that differ,
another revision, a forged member block) is refused; the session is byte-identical after the loop; stateless equals session;
`parity` line in `tools/platform-parity.mjs` ("scope session": the demand, the resumed answer and a stale block).

**Not built in 8a (so the next stage knows):** `LIMIT` early stop and the budgets other than `maxDemand` and `maxSteps` (8b);
`count` as a lower bound, the classification table and `allowPartial` (8c); the exactness rule of `shortestPath` (8d); taint and
`OPTIONAL MATCH`/`NOT EXISTS` over a partial frontier (8e); `queryWith`, the reach hint, `retain`, the engine-side measurement of
section 9a and the playground control (8f). No performance claim is made: nothing was measured.

## Addendum 2026-12-12: the first page when the demand is too large

Owner decision 2026-12-12. Provisional, opt-in. A traversal on a scope session whose demand is over `maxDemand` answers
`demandTooLarge` and no rows. The measurement ([serve-targets-20261212](../../benchmarks/results/serve-targets-20261212.md)) shows it
for `[*1..3]` from a hub that is not a member (the demand of a later round is thousands of adjacencies). The refusal stays the
default. With the key below the query returns **the first page** of its answer, marked incomplete, and the client decides whether to
fetch more. The second page is built here because it is cheap (see "The continuation"); full paging beyond it is the same mechanism
repeated.

**The request.** `demand: {structure: true, maxDemand: k, onTooLarge: "page"}`. The name follows `expansionTooLarge` and the paging of
`expandScope` (#584: `limit`, `after`, `page.next`, `page.storeRevision`): `onTooLarge` is the answer to "too large", and `"page"` the
only value besides the default (`"refuse"`, today's behaviour; any other value is an error). Without the key (or with `"refuse"`) the
refusal is byte-identical to today's (the refusal of a later-stage key keeps the 8a text). Three more keys exist only with
`onTooLarge: "page"` (else an error): `leftOut`, `after` and `maxLeftOut`, below. **In page mode `maxDemand` defaults to 1,000, not
10,000** (the measurement: 1,000 is about 6 times cheaper in instructions than 10,000 for the hub walk); the sweep that would choose it
(k = 250 to 5,000 on an idle machine) is still open.

**What the first page is.** Rounds run as in 8a (the demand, the host's blocks, the repeat). The one change is in a round whose
demand `D` (the open ends the run read plus the ids the plan names that are neither known nor certified absent, sorted by id) has
more than `k` ids: instead of refusing, the engine demands **the first `k` ids of `D` in id order** and puts the others in the
**left-out set** `L`. `L` travels with the request: the demand answer carries it as `demand.leftOut = {n, ids, storeRevision}` and the
host sends it back as `demand.leftOut` with the next round (a pure function of the request, as the rest of the protocol). In every later
round `D` is computed without the ids of `L` (their open ends are still read and are not demanded), cut again to `k` if it is still too
large, and the cut ids join `L`. The page ends when `D \ L` is empty: **the run on what is loaded is the answer.** So every round
names at most `k` ids, the rounds of a page are bounded by the walk (the hops of the pattern, `maxHops`) and by the host's own round cap,
and the page is a deterministic function of the query, the store revision and `k`: the order is the id order, not the order of
blocks, of rounds or of threads. Left-out ids that the host loaded anyway (padding) are not open any more and do not count.

**Rows and their class.** The rows of the page are those of a run that read open ends (the left-out ones). They are claimed as
ADR 0044 section 6 and 8a already define, and no more:

- `rows: "subset"` for a monotone plan (`MATCH`, `WHERE` without negation, variable length, `DISTINCT`, projection, `ORDER BY` without
  `LIMIT`): each row is a true row of the full answer, rows may be missing;
- `rows: "unknown"` for a plan with an aggregation, `OPTIONAL MATCH`, `LIMIT`, `SKIP` (so `ORDER BY ... LIMIT`), `shortestPath` or an
  existence test: fewer loaded nodes can change a row or add one. The rows are delivered, flagged, as 8a delivers them over a scan; 8c
  refuses or demands them. (Same classification as `Anchors::non_monotone`; nothing new is decided.)

**`ORDER BY` and `LIMIT` with pages.** A page of a query with `ORDER BY` is sorted, and a sorted subset when monotone. With a
`LIMIT` or `SKIP` it is `unknown`: the top rows of a part are not the top rows of the whole, and a later page can reorder them. A page
is **not a prefix** of the full answer even for a total `ORDER BY` (a later page inserts rows anywhere in the order); only the final,
complete answer equals the full graph's rows, up to row order and tie-breaks as in 8a. Without a total `ORDER BY` the row order and
the pick of `LIMIT k` follow the overlay (ids), as in 8a.

**The marker.** An answer from a page that left ids out has, in 8a's `completeness` record:

```
"completeness": {"complete": false, "reason": "demandSize", "rows": "subset" | "unknown",
                 "storeRevision": ..., "rounds": r, "loaded": {"nodes": n, "edges": m},
                 "page": {"n": 1, "limit": k, "left": 2, "leftIds": [first 32 by id],
                          "next": {"n": 1, "storeRevision": ...}}}
```

`left` is the number of left-out ids the final run still read as open ends, `leftIds` the first 32. `reason: "demandSize"` is the name
section 5 already has for "more ids than one round may name". When a scan or an outside property also applies, `reason` names
the first of `demandSize`, `scan`, `properties` and `rows` takes the weaker class. A run that reads no left-out id is not marked
(`complete: true` as before); from the second page on a complete answer carries `page: {n, left: 0}` so that a client sees the
page it ended on. The demand answers of page mode carry `demand.leftOut`.

**The continuation (second page).** `next` is a cursor naming what is left: `{n, storeRevision}`. The client sends the same
request again with all the blocks it holds and `demand.after: next`. The engine checks the revision, forgets `L`, and the first round's
demand is the open ends the run reads, which are exactly the ids left out (all else is loaded): the first `k` of them are demanded,
the rest go to `L`, and the page ends as above, with `n + 1`. A page is therefore the answer for a larger part, **not a disjoint slice**:
its rows contain the rows of the page before (for a monotone plan, a superset), and the client replaces, not appends. This is cheap
because it needs no state beyond the blocks the host already holds; it is built now. Paging **beyond** this (a page size apart from
the demand limit, a cap on blocks per page, partial blocks, a server-held cursor) is not designed here and answers `notYet` where asked.

**Consistency.** A page belongs to one store revision, the session's. `storeRevision` in a request, and the one in `leftOut` and in
`after`, are compared with the session's as in 8a: another one is `{ok: false, error: "stale", storeRevision}`, rows are never
derived from a stale cursor, and the client starts again from page 1 at the new revision. A block of another revision is
`stale` as before. `leftOut` and `after` do not name the query: a client that sends a cursor of another query gets the page of the
query it sends, correctly marked (it only has a wrong cut). `leftOut` carries every left id, so its size grows with the demand
(about the id lengths times `D - k`): it is **bounded**, by `maxLeftOut` (default 10,000 ids) and 1 MiB of ids; over either the page answers
`{ok: false, error: "leftOutTooLarge", leftOut, maxLeftOut, leftOutBytes, maxLeftOutBytes}` and nothing is loaded (a client asks
with a smaller query or a larger limit), and a request whose `leftOut` is over the limit is an error.

**Not changed.** The default refusal; the demand without the key; `allowPartial`, `maxRounds` and `maxOverlay` stay refused as
requests; `explain` with `demand`. Determinism: ids are sorted, no clock, no thread: the answer is identical at any `threads` value and
the same in native and WASM (the text path takes the same JSON; `tools/platform-parity.mjs` gets a line for it).

**Acceptance criteria** (as `dispatch` requests and answers, committed before the code; `crates/runtime/tests/scope_query_page.rs`, with
`--features query`). Graph: a member `m`, a hub `H` that is not a member (`m -> H`), `H -> c1..c4`, `ci -> di` (`i` in 1..4); scope
`neighbourhood` of `m` with 0 hops; `maxDemand: 2`; query `MATCH (n {id:'H'})-[*1..3]->(x) RETURN DISTINCT x.id ORDER BY x.id`.
The expected values are derived by hand from the graph, not from the engine:

1. Without the key: the round after `H` is loaded answers `{ok: false, error: "demandTooLarge", demandSize: 4, maxDemand: 2}` and no rows.
2. With `onTooLarge: "page"` the same round answers the demand `["c1","c2"]` with `demand.leftOut.ids == ["c3","c4"]`; the next
   demands `["d1","d2"]`; then the first page: rows `c1 c2 c3 c4 d1 d2`, `complete: false`, `reason: "demandSize"`,
   `rows: "subset"`, `page: {n: 1, limit: 2, left: 2, leftIds: ["c3","c4"]}`, `next: {n: 1, storeRevision: 7}`.
3. The same with `RETURN count(DISTINCT x) AS c` answers the loaded 6 with `rows: "unknown"` (the full answer is 8).
4. `after: next` demands `["c3","c4"]`, then `["d3","d4"]`; the final answer has rows `c1..c4 d1..d4`, `complete: true`,
   `page: {n: 2, left: 0}`, equal to the full graph's rows (the same query on a full session).
5. `after` or `leftOut` with a `storeRevision` other than the session's: `stale`, no rows. `after` without `onTooLarge`: an error.
6. The answers are the same for reversed and padded blocks, for `threads` 1 and 4, and as text and as value.
7. Native equals WASM: a line in `tools/platform-parity.mjs` (the scope session section of that script has the frontier query).

### Review corrections to the addendum (2026-12-12)

- **What `left` counts.** The ids of the left-out set that the final run still stands for: an open end it read, **or an id the graph
  neither has nor certified absent** (an anchor the plan names, as in a `UNION` of more anchors than `maxDemand`; or an id in a forged
  set). A page is `complete: true` only when none is left; a forged or stale set can only make an answer incomplete, never complete.
- **Properties.** A page that read a property of a node outside the session (`WHERE m.x IS NULL`, `<>`, `NOT =` on unloaded properties can
  add rows, because an absent value is not a null) answers `rows: "unknown"` and `reasons: ["demandSize", "properties"]` (`reason` stays the
  first). A complete answer still gets `reason: "properties"` as in 8a.
- **Tokens.** `leftOut` and `after` require `storeRevision` (a missing one is an error, not accepted unchecked), `q` (an FNV-1a hash of the
  query text, so a token of another query is an error; the parameters are not part of it, a client that changes them gets a correctly marked
  page with a wrong cut) and `n` from 1 to 1,000,000. **Only the store revision is compared with the session's**, and that is enough: the
  tokens carry no claim about the session's members. Every request re-certifies its blocks against the session as it is now (members from
  `expandScope` or `evictScope` change what is a member, a stub or an open end, and the next request sees that), and the left-out set is
  only a list of ids not to demand: an outdated set can leave out an id that has become a member or is loaded (it is not open then and not
  counted) or an id that is still open (counted, the answer is incomplete). It never makes an incomplete answer complete.
- **Termination.** The left-out set only grows within a page; every demand names ids that are not in it, each round loads at least one new
  block (a demand names only ids the graph neither has nor resolved), and the graph is finite, so a page ends. The next page demands at least
  one new id (the ids left out are open ends and not loaded) or ends complete. **Work is not bounded for an unbounded `[*]`**: the rounds of a
  page are bounded by the hops of the pattern (`maxHops`, 64) times blocks of at most `maxDemand` ids per round, which is the component; a
  host must cap the rounds of a page itself (`maxRounds` is not built, 8b) and a `maxSteps` stop still applies per run.
- **Cost, a follow-up that is not built.** The blocks of the round that was cut are validated again by every later round of the page (the
  text path parses and certifies all blocks each round): that repeat is most of the instructions of a page (`hub-first-page-20261212.md`).
  Keeping the validated blocks between rounds (8f) is the cheaper lever.
- **Criteria added.** A `UNION` of four anchors with `maxDemand` 2 (`left` 2, the next page complete); a forged left-out set; `OPTIONAL MATCH`,
  `NOT EXISTS`, `LIMIT` and `SKIP` are `unknown`, `DISTINCT` with and without `ORDER BY` is `subset`; a page that reads an outside property
  is `unknown`; `maxLeftOut`; tokens without a revision, of another query or with a wrong number are errors; the default of 1,000; four
  generated graphs (a hub, parallel edges, self-loops, padding) where each page contains the page before, is a subset of the full answer,
  and the last equals a full session (`scope_query_page::`).
