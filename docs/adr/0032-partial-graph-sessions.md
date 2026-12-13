# ADR 0032: Partial-graph sessions: scope, frontier, block loading, completeness

Date: 2026-11-30.
Status: proposed; the detail reference for partial-graph sessions. **Decisions, the customer's questions, the demand protocol and what is built are in [ADR 0043](0043-partial-graph-sessions.md)**, which wins where the two differ; read it first. Building started in 0.16 (steps 1 to 4 of the ADR 0043 plan: `openScope`, a session on a scope, open ends in the scene, `expandScope`); the owner's position below (building deferred) is superseded by the addendum of 2026-12-05. Provisional. Issue #326 (milestone 0.14). Builds on
[ADR 0031](0031-in-memory-graph-for-views.md) (the session as a cache per source; section 8 left "a partly loaded structure"
open), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (primary store, change stream, S2 recovery, the demand
protocol addendum), [ADR 0019](0019-engine-interface.md) (columnar data path, interned ids; decision 4 and the #262
addendum), [ADR 0021](0021-cypher-query-layer.md) (`GraphStore`, read-only queries), [ADR 0024](0024-concurrent-sessions-in-a-backend.md)
(admission by `estimate`).

Related issues: #314 (CSR on interned ids and block loading via demand), #304 (columnar content), #279 (sources stuck to
pods, warm start; #305 built), #262 (interned ids), #278/#301 (demand protocol for properties), #250/#308 (session recovery).

**Owner's position (2026-11-30): the direction is agreed, building it is deferred.**

- Until a session reaches its memory limit, the answer to a graph that does not fit is the **backing store**: global and
  very large questions go to the host's database, and a session holds what fits. Memory per session can be raised a long
  way (#304, #314 and larger hosts) before partial sessions are needed.
- Partial sessions are built only when measurements show that limit is near for real sources (section 7), and then from
  the use cases known by then. Real sources already show natural cut points (separate subgraphs and the transitions
  between them), so the first scope kinds are expected to follow those rather than generic ones.
- Until then this ADR fixes the rules any partial session must keep (never answer silently from an incomplete graph,
  one source revision per session, demands in the envelope of the property protocol), so that nothing built meanwhile
  contradicts them.

## Context

ADR 0031 fixed what a session is for one source: the **structure is always complete** (ids, parents, edges, kinds, labels),
properties are loaded on demand, and the host's database stays the source of truth. Section 8 of that ADR names the one
case it does not cover: a source whose structure alone does not fit one session's byte budget.

What exists today and bounds how a session sees a graph:

- **Property demand (#278/#301).** `crates/query/src/demand.rs` watches a run on a store that never reads an unknown property
  as a value; the answer is `{ok: false, demand: {columns, rows, round}, demandSize}`. Marks of what was loaded (`loaded`
  columns by key and kinds or ids, rows, `complete`) live in the content (`crates/runtime/src/content.rs`), patches put added
  and changed elements into the exceptions of whole-column marks, and the marks are in the change log. The size of a demand is
  bounded (`maxDemand`, `maxDemandIds`), rounds are bounded by the host (`maxRounds`), and each round is a fresh deterministic
  run whose result is discarded when something unknown was read.
- **Bounded imports.** A flat graph over the `limit` is cut to a selection for the *view*, and the snapshot says so
  (`sourceBounded`, the node count of the graph). *Amended by #349:* the session also holds the whole graph (`fullGraph`) and
  every request that reads the graph sees it; only the drawing is the selection. Before that the source graph was the selection,
  the engine refused `diff` as not expressible and the cache imported again. A hierarchical
  graph with `levelOfDetail` does not drop anything: containers are collapsed in the view, the whole source graph stays in the
  session, and `liftEdges` shows the edges between collapsed containers as aggregates at their outermost differing
  containers. Both mechanisms bound the *view*, not what the session holds.
- **Memory.** Counted heap of a resident session at 1M generated nodes after an import: 516 MB (about 0.5 KB per node, structure
  and view, no content), peak 802 MB for the import
  (`benchmarks/results/memory-1m-20261128.md`, one machine, a counting allocator; 100k: 54 MB, 300k: 157 MB). Interned ids
  (#262) and the columns of #304 and #314 are meant to lower that; they are not measured at 5M or 10M, and no figure below
  is a claim for them.
- **Recovery and warm start.** A lost or evicted session is reloaded from the host at its latest revision (ADR 0031, section 4;
  #250 recovery in `packages/engine-client/session.js`, journal plus checkpoint of a lean export; warm start from a stored
  snapshot #305).

The open question is whether a *defined part* of a source should be what a session holds, and what a session then may answer.
The risk is plain: a graph query over an incomplete graph that answers as if it were complete is a wrong answer, and wrong
answers are worse than refusals. So this ADR starts with the rule and builds the rest on it.

## Decision

### 0. The rule, and the gate

**A session never answers silently from an incomplete graph.** An answer that read, or could have read, something not
resident is either a demand (the host loads and the run repeats), a refusal, or an answer that carries an explicit
completeness flag (section 4). This holds for every operation, including `details`, `find`, `trace`, Cypher, overview and the
projection of a view.

**Partial sessions are built only if the measurement of section 7 says one full session does not reach the sizes hosts need.**
Until then this ADR is a design on the shelf. Decisions 1 to 6 are deliberately small extensions of existing mechanisms so
that the design is cheap to build if the gate opens and costs nothing if it does not.

### 1. Scope: what a session holds

A session is opened with a **scope**, a declaration of which part of the source it is responsible for. The default scope is
`{kind: "all"}`, which is today's session: nothing in this ADR changes it, and a session without a scope serializes and
behaves byte for byte as now (omitted when default, like layout options).

| kind | meaning | members |
|---|---|---|
| `all` | the whole source (default) | every node and edge |
| `subtree` | containment subtrees | the nodes under the listed roots (roots included), plus their ancestors as stubs-with-identity so that containment paths resolve |
| `labels` | label (kind) set | the nodes whose label is in the set; the edges among them |
| `neighbourhood` | k-hop neighbourhood of anchors | nodes within `k` hops of the anchors, over the listed edge types and a `direction` (`out`, `in`, `both`); `k` at most a limit |
| `query` | the result of a read-only query | the nodes and edges a Cypher query returns (ids only), evaluated by the host's store at the revision; the query text is part of the scope |

Rules:

- A scope is defined **by the source, not by the session**: it is a function from (source graph at revision R) to a set of
  nodes and edges, and it is the host's store that evaluates it (`loadScope`, section 3). The engine only receives the result.
  This keeps the core free of I/O and keeps one meaning for a scope whichever host evaluates it.
- Edges are members when **both** ends are members. An edge with exactly one member end is a **boundary edge** (section 2),
  an edge with none is not in the session.
- A `query` scope is a snapshot: its members are fixed at the revision it was evaluated at. It is not re-evaluated on a
  source change; it is re-evaluated by a refresh (section 6), because membership may change.
- **Canonical serialization.** The scope is part of the cache key `(source, revision, scope)` (ADR 0031 source cache). The
  canonical form is JSON with sorted keys, no whitespace, lists that are sets sorted by id bytes (roots, anchors, labels, edge
  types), defaults omitted (`direction: "both"`, no edge-type filter, `k` as given), and a `query` scope carrying the query
  text byte for byte plus its parameters as canonical JSON (parameters sorted by name). Its digest is a SHA-256 of that text,
  hex, as the snapshot record's digest already is. Two scopes with the same members but different declarations are different
  keys: equivalence of scopes is not decided, so the cache may hold both. A host that wants sharing declares scopes in a normal
  form of its own (for example subtree roots reduced to a minimal antichain; the engine reduces nothing).
- **Containment closure is explicit.** A `labels` or `neighbourhood` scope may hold a node without its parent. The parent is
  then a stub (section 2), so that `parentId` is never dangling and the containment path of a member is complete up to the
  root. Members of a hierarchy keep their `parentId`; an ancestor outside the scope is a stub and not drawn as a container's
  complete content.

### 2. The frontier: stubs and boundary edges

The graph model gets two notions, both **per revision and per scope, never in the canonical `Graph` that other sessions and
snapshots exchange without them** (the canonical graph, the view projection and the scene stay separate types):

- **Stub node.** A node whose identity (id, parent chain, label, kind) is known and whose adjacency is **incomplete**. The
  incompleteness is recorded per direction and per edge type: a stub says "outgoing `CALLS` edges: not loaded; incoming:
  loaded", not just "incomplete". Stubs come from the scope's border, from containment closure, and from the far ends of
  boundary edges.
- **Boundary edge counts.** For a member node with edges leaving the scope, the session keeps **counts per (direction, edge
  type, outside container)**: the same aggregates `liftEdges` computes for collapsed containers, plus a count of edges to
  stubs. Counts are exact at the revision they were loaded for; the host supplies them with the scope (`loadScope` returns
  them, they cost one aggregate query per boundary). A count is never a sample.

Rules for what a stub and a boundary edge are in each consumer:

- **Layout view.** A stub is never drawn as if it were complete: it carries a flag in the scene (a stub style, no ports for
  edges it does not know, an "expand" affordance that issues a demand or a `reveal`), and its boundary edges are drawn as the
  **aggregated edges** the view already has for collapsed containers (one edge with a weight, to the outside container or to the
  stub), through the existing `liftEdges` path, not as individual edges that are not resident. Logical direction is preserved
  in each aggregate, as for lifted edges today. Cycles, self-loops and parallel edges inside the scope work as now. A
  boundary edge whose two ends are both outside the scope does not exist for the session.
- **Layout is not a completeness argument.** A layout of a partial session is the layout of the part, its quality gates
  (valid geometry, edges in logical direction, 0 line-node hits) apply to the part, and its metadata says `scoped: true`
  (below), so nobody reads a crossing count of the part as the graph's.
- **Overview and communities.** The overview over a partial session is over the scope and says so; communities computed on a
  scope are not the communities of the source. Both carry the completeness flag of section 4.
- **Stubs are not nodes for counting.** `count(n)` over a partial session counts members; stubs are counted separately
  (`stubs`), and a count that must include them is a lower bound (section 4).

Unresolved edges are excluded before selection as now: the full export is unchanged. A stub is not an unresolved edge's end;
an edge whose end does not exist in the source is excluded before scope evaluation.

### 3. Structural demand: blocks

A traversal, a `reveal`, a `details` or a view operation that reaches a stub in an incomplete direction answers with a
**structural demand**, the counterpart of the property demand and in the same envelope:

```
{ok: false, error, demand: {blocks: [{on: "adjacency"|"subtree"|"range", ...}], round}, demandSize}
```

`demand.blocks` is ordered and deduplicated like `demand.columns`; `round` is the request's round plus one; `demandSize`
and `maxDemand` bound it as for properties (a larger demand is refused, loads nothing). A demand may carry property parts
(`columns`, `rows`) and structure parts (`blocks`) at once so that one round trip serves both.

**Block granularity (decision proposed, to be validated by measurement; the three options are real alternatives):**

1. *Adjacency of a node set* (`on: "adjacency"`, `ids`, optional `direction`, `types`). The unit the traversal needs: the
   edges of those nodes in that direction and type, with the far ends as stubs (identity) or members. Fits the executor (it asks
   `GraphStore::edges_of`), is exact (no over-loading), and matches the #314 design where adjacency is the first thing that
   is missing. It is what a k-hop expansion demands, one frontier per round.
2. *Containment subtree* (`on: "subtree"`, `root`, optional `depth`). Fits the hierarchical views (`reveal`, `toggle`) and
   the `subtree` scope; one block carries the nodes, their internal edges, and the boundary counts of the new frontier. It
   over-loads for a traversal that needs one neighbour, and under-loads for a traversal across containers.
3. *Id ranges of interned ids* (`on: "range"`, `from`, `to`). Fits columnar storage and a store that pages by primary key;
   the unit is cheap to address and to evict. It carries no graph meaning, so a traversal needs several ranges per hop, and the
   ids are interned **per session and per revision** (ADR 0019 decision 4; #262: positions renumber when something is removed),
   so a range is not a stable name across sessions or revisions. A host would address ranges by its own keys, not by ours.

The proposal: **adjacency blocks are the demand unit the engine emits** (exact, no coupling to interning), and a host may
satisfy a demand with a **larger block than asked** (a whole subtree, a page of ids) as long as what it returns is complete
for what was asked (it "reports" more, below). Ranges and subtrees are *storage* and *eviction* units inside the session's
block table (section 5), not demand names. The rationale is that a demand names what the *query* needs, which is the only
thing the engine knows, and a host knows its store's cheap unit.

**How a block is reported complete.** A block is loaded by `blocks` in `payload`, with the same shape as `loaded`:
`{blocks: [{on, ids|root|range, direction?, types?, complete: true}], ...}`. The `complete` marks are *the host's statement*
that for those nodes, directions and types **every** edge in the source at this revision is now resident (members or
boundary) and every stub the block created is either a member or a stub with its own incompleteness recorded. The engine
checks what it can (ends exist or are stubs, counts of loaded edges equal the host's count for that node, no duplicates of an
edge id, revision equal to the session's) and refuses the block otherwise (`blockMismatch`, nothing applied, all or nothing as
`diff` is). The marks are exceptions-capable like the property marks: a patch that adds an edge touching a node with a
complete mark leaves the mark valid for the edges that were there and records the new edge's ends as exceptions until
re-marked, so no query reads "absent" where it means "unknown".

**Bounding rounds and sizes.**

- Rounds are the host's (`maxRounds`, default 8 for properties; the structural default is its own, because a traversal of depth
  d needs up to d rounds): beyond it the error `demand` is returned, nothing is applied that was not loaded.
- Per round: at most `maxBlocks` blocks and `maxBlockNodes` nodes demanded (defaults to be set by the measurement); a larger
  demand is refused with `{ok: false, error, demandSize, maxDemand}` and loads nothing, and the host may raise it per request.
- A **high-degree node** is the denial-of-service case (`MATCH (hub)-[]-(m)` on a node with millions of edges). Its adjacency
  is demanded as a block with a size (its count, known from the boundary counts), so the refusal rule fires before any load:
  a query is refused when what it *actually* reads would not fit, as with the property demand ("a query whose actual reads fit
  is never refused").
- A traversal with `LIMIT` or a bounded path length demands only what the bounded run reads. An unbounded traversal over a
  frontier is refused with a demand size, not looped.

**Determinism.** Each round is a fresh run on the resident part; a run that touched an incomplete part is not an answer and is
discarded, exactly as in #278. Once every part a query reads is complete, **the answer is identical to the answer from a
complete session at the same revision, whatever the load order, the block sizes the host chose, and the thread count**: the
executor reads adjacency in the order of the full graph's edge order (edge order is an attribute of the source revision, carried
in the block, not the load order) and results are ordered as today. This is a testable property: a test loads the same scope
in several block orders and sizes and compares every answer, and against a full session. Nothing in a layout depends on
scheduling; blocks are applied in fixed order within a round (sorted), as `parallel_map` results are.

### 4. Completeness in answers

Every answer of a partial session carries a completeness record, extending `sourceBounded` (which says a *snapshot* was cut by
the limit). Proposed (a field omitted when the session is complete, so complete sessions are byte-identical to today):

```
"completeness": {
  "scope": "<digest>",
  "complete": false,
  "reason": "frontier" | "scope" | "stubs",
  "stubs": <n>,            // stub nodes the answer touched, or exist in the part it covers
  "boundary": <n>          // boundary edges (counted) the answer does not include
}
```

`sourceBounded` stays for the limit-cut selection and means the same; `completeness` is the statement for the scope. A session
with a scope other than `all` always states one; a session with scope `all` and a `sourceBounded` import is as before.

Which operations may do what:

| operation | partial session behaviour |
|---|---|
| Cypher query with a pattern that reaches a stub in an incomplete direction | **demand** (never a partial answer) |
| Cypher query that stays inside complete parts | answer, `complete: true` for that answer even though the session has stubs (the record is about what the answer read, not the session) |
| `count`/`size` aggregates that include stubs or boundary | **may answer a lower bound** with `complete: false` and `{lowerBound: true}` only if the query asks for it (`allowPartial: true`); by default a demand or a refusal |
| `MATCH ... RETURN` of rows, paths, `shortestPath`, `exists`, negative patterns (`NOT EXISTS`, `OPTIONAL MATCH` absence) | **must demand**; a negative answer over an incomplete part is never given (absence is exactly what incompleteness destroys) |
| `min`, `max`, `avg`, `sum`, `collect`, `ORDER BY ... LIMIT` over incomplete adjacency | **must demand** (a lower bound is meaningless for these) |
| `details`, `find`, `trace` | `details` of a member answers; `find` answers over members with `complete: false` if the scope is not `all`; `trace` demands at the frontier |
| layout, scene, overview, communities | answer over the part with `completeness`; stubs and boundary aggregates are in the scene (section 2) |
| `diff`, `patch`, `change` | refused if an end is neither a member nor a stub (`unresolved`), as an unresolved edge today |
| `export`, `snapshot` for a browser | carries the scope, stubs and counts: a replica of a partial session is a partial session, and says so |

A **replica** that follows a partial primary's change log is partial in the same way (the blocks and marks are in the log, like
the `loaded` marks), and may demand locally what its own part misses; a replica never claims to be more complete than its
primary.

The flag is also the contract with **clients**: a UI renders stubs as stubs, and an "answer from a partial session" badge is
the client's decision, not the engine's silent default.

### 5. Memory budget and eviction

- **Blocks are the unit of eviction.** The session keeps a **block table**: each loaded block is a storage unit (a subtree, an
  id page, or the adjacency of a node set, as the host delivered it) with bytes counted by `memory()` and `estimate`
  (`blocks` as a part beside content). Blocks are **evicted least recently used within a byte budget** (`blockBudgetBytes`),
  where "used" means read by a run that was an answer. A block that is the **scope's own members** (the anchors, the subtree
  roots and what the scope declared) is **pinned**: only blocks loaded by demand beyond the scope are evictable, so the
  scope is a floor.
- **Eviction restores the frontier.** An evicted block turns its nodes back into stubs (identity kept where cheap: ids and
  parent chain stay unless the budget is under the identity floor, then the node leaves and its neighbours' boundary counts
  go up), and its marks are removed (the exceptions model of #278 in reverse), so the next read of it demands again. A
  view that shows an evicted node redraws it as a stub; **a view in use blocks eviction of its visible nodes**, the same
  rule as ADR 0031's idle sources ("a source with a call running or queued is never evicted").
- **The process budget of ADR 0031 section 4 is unchanged**: the session is a source cache item with an estimate; `budgetBytes`
  admission and LRU among idle sources stay. Block eviction is inside a session; source eviction is between sessions. When a
  session's blocks cannot be evicted far enough (scope floor plus pinned views exceed the budget) the demand is refused
  (`budget`), as ADR 0031 refuses a load.
- **Recovery (#250).** Recovery journal and checkpoint carry the **scope, the revision and the block marks that were loaded**,
  not the blocks' content, because the host can load them again; a recovered session opens its scope at the recorded revision
  (or the latest, with a diff of the part, section 6) and re-demands the blocks that were resident only if the first request
  after recovery needs them. The journaled requests replay as before and may demand again; replay is deterministic by section 3.
  A checkpoint of a partial session is a lean export of the part (stubs and counts included) and is smaller for it.
- **Warm start (#305).** A stored snapshot record includes the scope digest and the revision as part of its key, so a record is
  used only for the same scope. A warm start of a partial session starts from the pinned part and the record's resident
  blocks; what is missing is demanded. The record does not carry properties (as today) and does not carry the block table's
  LRU order (the order restarts).

### 6. Revision consistency

- **All blocks of a session belong to one source revision.** A block is loaded for `(source, revision, scope)`; the engine
  refuses a block with another revision (`stale`, nothing applied). This is ADR 0031's rule for properties extended to the
  structure, and "the revision `loadRevision` reports is the one it read" applies to blocks: a host loading a block must read
  at the session's revision (a snapshot read, or the revision stamped on the rows), or refuse.
- **A source change** (`latestRevision` differs): the session either **diffs the loaded part** or **reloads the scope**.
  - *Diff of the loaded part:* the host gives the delta of the part (changes to members, to blocks resident, and the changes to
    boundary counts); the engine applies it as one logged change through the incremental path, as `diff` does, so layouts
    stay continuous. A block the delta touches is re-marked complete only if the delta is complete for it; otherwise the
    marks are dropped for the nodes it touches (they become stubs of unknown adjacency until demanded again). Changes outside
    the loaded part that affect it (a new edge whose one end is a member) change the boundary counts and the stub's
    adjacency; the host must report them or declare it cannot, which forces the reload.
  - *Reload:* the scope is evaluated again at the new revision, the session is replaced, and views derived from it restart as
    after an import. A `query` scope is always reloaded unless the host can re-evaluate and diff its member set.
  - **Which one is a host adapter decision with a safe default: reload.** The engine never guesses that a block is still valid.
- **In-flight demands.** A demand is a statement about `(revision, round)`. The host answers a demand with the revision the
  session had when it asked. If a refresh moved the session past that revision before the host answers, the block is
  **refused as `stale`** and the request that demanded it **repeats from round 0 at the new revision** (never resumed from a
  half-loaded state); nothing is applied silently. This is the same discipline as "a result computed before a refresh is never
  applied after it" (ADR 0031) and the stale-response rejection of the demo. A request in flight when the revision changes
  therefore ends either with an answer at one revision or with `stale`; there is no mixed-revision answer.
- **Minimum revision.** `minRevision` applies to blocks as to the session: a request that must see a write is refused when
  the session's blocks are behind.
- **Cross-session consistency is not a goal.** Two sessions on the same source at different revisions are two different
  sessions; nothing coordinates them (non-goal, section 8).

### 7. The measurement gate: before anything is built

Build order is the other way round: **measure how far one full session reaches**, then decide. The measurement, a benchmark
under `benchmarks/` with a results file (machine, build, seed, options, load recorded, as the project rules require):

1. **What is measured.** A session holding the complete structure plus the content of N properties (as #304 columns would),
   for **1M, 5M and 10M generated nodes**, at the average degree and nesting of the reference generator and at one high-degree
   shape (a few hubs), with and without the prebuilt CSR (#314), without and with interned ids (#262) and columns (#304):
   counted heap after import (`kept`), peak during import, import time, warm start time (#305), recovery time (#250),
   time of a selective query, a `reveal` and a 3-hop traversal, and the peak of a `diff` of 0.1 % of the nodes. Native
   (`@arqlet/node`) and WASM both, because WASM does not give memory back (ADR 0023 item 8) and has a 4 GiB ceiling.
2. **What was measured so far.** At 100k, 300k and 1M nodes the counted heap kept after an import is 54, 157 and 516 MB
   (`memory-1m-20261128.md`): roughly linear, about 0.5 KB per node, before #304, before the CSR and without content. A linear
   extrapolation would be about 2.6 GB at 5M and about 5 GB at 10M; **this is an extrapolation of a trend, not a result**, and
   the gate is exactly the measurement that replaces it.
3. **Thresholds.** The gate opens (partial sessions are worth building) only if **at least one** of the following holds with
   all of #262, #304 and #314 in place, on the machine class hosts run (the figures below are proposed thresholds, decided by
   the owner when the measurement exists, not claims):
   - the kept heap at the **size a host reports needing** exceeds a **per-process budget a host can give one source**
     (proposed: more than 25 % of the process budget, so that fewer than four sources fit);
   - the cold load (import) or the recovery of one session exceeds the interactive budget the product needs (proposed: more
     than 30 s, because recovery is a reload and a user waits for it);
   - WASM cannot hold it (4 GiB linear memory, no release), so a browser-only or split deployment cannot hold the source;
   - the peak of a `diff` or an import exceeds what the process can allow even when the steady state fits.
   If none holds at 10M, partial sessions are **not built**; a source over that is a source whose structure belongs to the
   backing store, and ADR 0031's "the structure is never loaded in part" (section 1) stands.
4. **What the measurement also gives**: the break-even between a block's load cost (demand round trip to the store) and a
   full import, at several scope sizes, and the cost of demand rounds (`maxRounds`) for a k-hop traversal on a partial session
   against the same traversal in the backing store (recursive CTE on the same data, as #314 proposes). This decides block
   granularity (section 3) and whether the answer for a deep traversal is "demand" or "go to the store".

### 8. Non-goals

- **Distributed queries across sessions or pods.** No session asks another session; no query is split by scope and merged. A
  partial session knows its scope and its frontier and nothing about other sessions' scopes. **Global questions belong to the
  backing store**: PageRank, connected components of the whole graph, an unbounded path search, a count of every node of a
  kind. The engine answers what the part can answer completely and says `complete: false` otherwise, or demands, or refuses.
  Routing a source to a pod (#279) is the host's, and the host may choose different pods for different scopes; the engine
  never coordinates them.
- **No transactions across blocks, no writes through a partial session beyond patches** (ADR 0031 section 2): Cypher writes
  still produce patches for a partial session; a patch that adds an edge whose end is outside the scope needs that end as a
  stub or is refused.
- **No persistent partial graph in the engine, no multi-writer.** The database is the source of truth.
- **No automatic scope choice.** The host declares the scope; the engine does not guess what a user will look at.
- **No guarantee of completeness for operations that cannot be bounded.** They are refused, not made to work.

## Alternatives considered

1. **Memory-mapped full graph.** The structure lives in a file mapped into the process (the "natively" bullet of ADR 0019
   decision 4: memory-mapped only if a measurement asks for it); the OS pages it in and out and there is no partial *semantics*.
   *For:* no incompleteness problem, queries are exact, the access pattern is the CSR, one process can address more than RAM.
   *Against:* it exists on native only (not on WASM, the browser-only mode of `CLAUDE.md`), paging is invisible to the engine
   so latency has no bound and no "demand" to refuse, a mutable graph (patches, diff, recovery) does not map onto an immutable
   file without a second structure, and determinism across platforms (the byte-identical rule) forbids layouts that depend on
   file layout. A reasonable **complement** for the native structure of a very large *read-only* source, and the first thing
   to measure if the gate in section 7 fails on memory rather than on time. It does not replace this ADR for WASM.
2. **An external graph database as the executor.** Run Cypher in the store (Apache AGE #282, a native graph database) and use
   the session only for layout and views. *For:* no engine work, exact answers at any size, native indexes. *Against:* the
   query layer (ADR 0021) is what lets views, overviews and layout derive from the same graph without a store round trip; a
   host without such a database (files, PostgreSQL without AGE) gets nothing; latency per interactive step is a network trip
   and a query plan. It is the **right home for global questions** (non-goal 1) and remains the fallback this ADR points to.
3. **Sharding by containment.** Cut the source into containment subtrees, one session or pod per shard, and ask the shards.
   *For:* simple routing (by root), natural unit for hierarchical graphs, fits #279 (stick a source or shard to a pod).
   *Against:* edges across shards are the whole difficulty (the frontier problem of section 2 appears per shard), and a
   query across shards is a distributed query, the explicit non-goal. A shard is, in this design, simply a `subtree` scope of
   one session; routing shards to pods is the host's. So this alternative is **contained** by the proposal, minus any
   coordination between shards.
4. **Query pushdown to PostgreSQL only.** Keep the session complete for views and push every traversal and filter to SQL
   (recursive CTEs, indexes). *For:* nothing new in the engine, exact, SQL planners are mature. *Against:* a traversal in a CTE is
   a round trip per query, with no incremental reuse across interactive steps; the engine's determinism, limits and demand
   rounds are replaced by the host's planner; and graphs that exceed one session's structure still have no view layer. It is
   what #314 measures against, and it is a **decision input** (section 7, point 4): where it wins, the engine should not build
   block loading for that query shape.
5. **A partly loaded structure by silently dropping what does not fit** (the `limit` behaviour of a flat import today). Rejected
   by decision 0: it was `sourceBounded` without a way back (since #349 the whole graph stays in the session; the view alone
   is bounded).

## Consequences

- Nothing changes for any host that does not open a scope: scope `all`, no `completeness` field, no block marks; the default
  path stays byte-identical, fingerprints unaffected, deployment modes unchanged.
- If built, the demand protocol grows from "which properties" to "which blocks", in the same envelope, with the same bounds and
  determinism rules, so the three deployment modes work without new graph semantics (any new operation goes through `dispatch`).
- A partial session has a smaller floor than a full one, but every operation needs a decision (section 4's table), and the
  executor must report what it read as the property demand already does: `Watching` extends from properties to adjacency.
- Views over a scope are views of the part (stub styles, aggregated boundary edges) and not of the graph: a UI must show it.
- Costs: a block table, completeness marks with exceptions, boundary counts supplied by the host (an aggregate query per
  boundary), and a second consistency discipline (blocks and revisions). These are why the gate comes first.
- Test obligations if built: same scope loaded in several block orders and sizes gives identical answers, and equal to a full
  session's; no operation answers from an incomplete part without a flag (a test per row of the section 4 table); eviction and
  recovery at every step of a scenario (as S2 tests do); in-flight demand across a revision change; byte identity for scope `all`.

## Open questions

1. **Block unit.** Adjacency of a node set as the demand name, with subtrees and ranges as storage units (section 3), or one
   of the others as the name? Decided by the break-even and the round counts of section 7.
2. **How a store reports that adjacency is complete** (the edge count per node and direction at the revision): is that a
   cheap query in PostgreSQL/AGE (a degree column, a materialized count), or does it force a count per demand? Hosts without
   it can only use `subtree` blocks that carry whole containers.
3. **Boundary counts' cost and freshness.** One aggregate per boundary at load, maintained by the change stream, or recomputed
   at refresh? Per-(direction, type, outside container) may be too fine at high degree; coarser counts lose the lifted-edge
   fidelity.
4. **Containment closure.** Are ancestors outside the scope stubs with identity only, or do they bring their own boundary
   counts so a collapsed ancestor draws correctly?
5. **Query scopes.** Is a `query` scope re-evaluated on every revision change (reload) or can its member set be diffed? Can
   a Cypher query be canonicalized well enough to share scopes, or only by text?
6. **Lower-bound aggregates.** Which functions, if any, may answer a lower bound (`count`, `exists`) and how is it spelled in
   the query API (`allowPartial`) so a caller cannot get one by accident?
7. **Edge order across blocks.** Carrying the source's edge order in a block keeps answers load-order independent; is the
   edge's position in the source revision available from a store, or must the host's order define "the order" (changing
   answers against a full session)?
8. **Interning across blocks.** With positions renumbering on removal (#262), does a block table with stable block ids survive
   patches, or do we need per-revision handles or tombstones first (the question #262 left open)?
9. **Eviction versus open views.** How much of a view's visible and ancestor set is pinned, and what a view does when the
   budget cannot hold it (shrink the view, refuse the demand, or evict into stubs).
10. **In-flight demands and `minRevision`.** Is "repeat from round 0 at the new revision" the right behaviour for a long
    interactive traversal, or should the request be allowed to finish at the old revision and say so?
11. **Replica semantics.** May a browser replica demand a block from its primary (a new transport message), or only from the
    host? Interacts with the split deployment mode and ADR 0023 replicas.
12. **Do hosts need this at all?** The gate (section 7) may say no. The first deliverable is the benchmark, not the feature.

## Addendum (2026-12-05): open ends, loading a reachable context, and the storage adapter

Status: proposed. This addendum records decisions only; nothing here is built. The layout and scene parts are planned for
0.16. The owner's position of 2026-11-30 changes in one point. Partial graphs are now a goal, not only a last resort: a
session holds a **reachable context** of a graph of any size, as much as the memory budget allows, and the rest stays in the
persistent store. The rules of this ADR still hold: never answer silently from an incomplete graph, one source revision per
session, and demands in the envelope of the property protocol.

### A1. Three kinds of open end (#447)

An edge end can be open in three ways. They differ in what is known, so they are drawn differently:

| Case | What is known | Who decides | Drawn as (0.16) |
|---|---|---|---|
| **Not loaded**: the end exists in the store but lies outside the scope | id, label, kind, parent chain | the store, through `loadScope` / block loading (section 3) | a **stub**: a full node, greyed out, at its place in the hierarchy, offering "load" (a demand or `reveal`) |
| **Unresolved**: the edge names an id that the store does not have | the id only | the store: an id that is neither a member nor reported as existing outside the scope | a **short stub segment with a thick end point** at a port of the known end, in flow direction, with the id as label or tooltip; no node |
| **No target**: the edge has no `target` | nothing | the import (`target: None` in the canonical graph) | as unresolved, without an id |

- **Why two drawings.** A greyed node needs a place in the hierarchy, and only a stub has one. Placing a node without a
  parent would invent structure. An open end costs the layout one short segment at a port; it shows where the edge leaves
  and keeps its logical direction.
- **Aggregation.** Many open ends at one node become one stub segment with a count, in the way lifted edges are counted.
  Many stubs inside one outside container become one aggregated edge to that container (section 2, unchanged).
- **The sentence "Unresolved edges are excluded before selection" becomes an option.** The default stays as now, so default
  answers and fingerprints are unchanged. The option name is decided when it is built. With the option set:
  - the view projection keeps unresolved edges as open ends;
  - selection counts them in the edge budget of their known end;
  - the scene carries them as their own element kind.

  The canonical graph is unchanged in both cases (`target: Option<String>`; the full export keeps every edge).
- **An open end can close.** If a later revision or a block load brings the missing node, the open end becomes an ordinary
  edge through the patch path, with a new revision; nothing changes silently. A stub that is loaded becomes a member in the
  same way.
- **Queries.** An open end is not a node, so `MATCH (a)-[r]->(b)` does not return it, as today. Counts that must include open
  ends say so: they are separate counters next to `stubs`, as section 4 does for stubs. Whether there is a query spelling for
  open ends (for example a function on `r`) is open.

### A2. Loading a reachable context (#448, #326)

The scope kinds of section 1 (`subtree`, `labels`, `neighbourhood` by hops, `query`) are how a context is loaded. Two
additions:

- **Expansion.** A session can grow its scope step by step: load the stubs of a frontier, or `k` more hops from a node, or the
  result of a new query added to the current members. Each expansion is one demand round and gives one new revision of the
  session. Eviction (section 5) can turn far members back into stubs when the budget is reached. The pinned part is what open
  views show and their ancestors (open question 9). This is how a graph without a size limit can be explored: the session
  always holds a connected, reachable part of it.
- **From a snapshot.** A scoped session's snapshot carries its scope, its frontier (stubs, open ends, boundary counts) and the
  source revision. Restoring it gives the same session without asking the store, provided the revision still matches;
  otherwise the snapshot is refused or caught up, as other snapshots are. A browser replica can therefore receive a scoped
  context from the backend (the split mode) and expand it through the backend.

### A3. The storage adapter

Today's adapter is the `GraphSource` of `examples/graph-store` (`latestRevision`, `loadRevision`, `loadProperties`; types in
`packages/engine-client/source-cache.d.ts`). It covers a complete structure with properties loaded on demand. Partial graphs
and write-through need more. They need one host-side adapter contract for the persistent store, used for both read-through
and write-through. The core stays free of I/O: the engine names what it needs (demands) and what changed (changes), and
the adapter talks to the store.

This is decided in its own ADR, to be written (#446). Its contract grows from `GraphSource` by:

- **Reads:**
  - `loadScope` (members, stubs, open ends, boundary counts at a revision);
  - `loadBlocks` (frontier expansion, section 3);
  - `loadProperties` (as today).
- **Writes:** `commit(change, expectedRevision)`, which writes one `change` (a patch plus a payload, as `queryWrite` with
  `apply: false` answers it) in the store's own transaction and returns the new revision. A refusal leaves the session
  untouched.
- **Changes from outside:** `changesSince(revision)` or a subscription, which become patches through `diff` or the change log.
- **Reference adapters:** the file adapter (tests and examples), PostgreSQL / Apache AGE (#282), and an in-memory adapter for
  property tests.

## Open questions of this addendum

1. ~~The option name and its levels~~ **Answered (2026-12-13, #447, provisional).** `appearance.openEnds`, with three levels, in
   `LayoutOptions` (so it travels with the snapshot and is omitted when default): `"hidden"` (the default: exactly the scene
   without the option, byte-identical answers and fingerprints), `"unresolved"` (edges whose target id the graph does not have,
   and edges without a target, as one short segment per node, direction and kind of end, with a count, from the known end in the
   flow direction and ending in a thick end point; the missing ids are `farEnds`, none for a target-less edge) and `"all"`
   (additionally the stubs of a scope session, the ends that exist in the store and are not loaded, as greyed nodes at their
   place in the store's hierarchy, listed in `scene.stubs`, with their boundary edges drawn as ordinary edges in their logical
   direction). The option is a drawing option: the canonical graph is unchanged and keeps every edge. Built details and limits:
   ADR 0043, "Step 3 as built", and its addendum of 2026-12-13.
2. How open ends are placed in the layout: always on the side of the flow direction, or on the side facing the outside
   container of the missing id when the id's parent is known.
3. The order of work: the adapter ADR first, then open ends in layout and scene, then expansion. Or open ends first, because
   they need no store changes.

## Addendum (2026-12-11): step plan and step 1

The order of work (open question 3 above), the step plan for #448 and the first built step (`openScope`, stubs and boundary edges
from adjacency blocks) are in the addendum of 2026-12-11 of [ADR 0043](0043-partial-graph-sessions.md). Open question 3 is answered
there: the store-free steps first (scope from blocks, then a session on a scope), open ends in layout and scene before expansion.
