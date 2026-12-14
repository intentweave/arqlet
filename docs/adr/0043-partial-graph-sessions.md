# ADR 0043: Partial-graph sessions: the decisions to take, and the protocol over the storage adapter

Date: 2026-12-10.
Status: proposed. A draft for review with the customer before anything is built; nothing here is built. Provisional throughout.
Issues [#326](https://github.com/intentweave/arqlet/issues/326) and [#448](https://github.com/intentweave/arqlet/issues/448)
(milestone 0.16 for the ADR; building depends on the measurement in section 9).

**Relation to ADR 0032.** [ADR 0032](0032-partial-graph-sessions.md) is the design: scope kinds, stubs, boundary counts, block
kinds, completeness table, eviction, revision rules, the measurement gate. It stays the reference for the detail. This ADR does
four things on top of it: it puts the **questions a customer must answer** first; it fixes the **demand and resume protocol**
over the host-side contract of [ADR 0042](0042-storage-adapter.md); it states which parts of 0032 it **narrows or proposes to
decide** (marked "proposed here"; the status of this ADR is proposed); and it names what **must be measured** and what it **depends on** (#521, ADR 0042). Where this ADR and
0032 differ once this one is accepted, this one wins; nothing in 0032 is deleted.

Builds on [ADR 0031](0031-in-memory-graph-for-views.md) (source cache), [ADR 0041](0041-revisions-as-versions.md) (revisions as
versions), [ADR 0023](0023-primary-store-replicas-and-change-stream.md) (change log, replicas), and the property demand
protocol of #278/#301. Related: #314 (CSR, interned ids), #304 (columns), #447 (open ends in layout and scene), #521 (structural
sharing), #250 (recovery).

## Decisions for the customer

Read the one-page list "Questions to answer first" at the top of [ADR 0042](0042-storage-adapter.md#questions-to-answer-first)
first: it holds the must-answer subset of both ADRs. The questions below are the detailed ones for partial sessions. The
recommendations are the defaults the rest of the ADR is written around.

1. **How big is the real graph, and what does a user look at?**
   - Number of nodes and edges, nesting depth, degree distribution (are there hubs?), growth rate; and the typical working
     context of a user (a subsystem, a neighbourhood of one item, a query result).
   - Recommend: bring these numbers before any decision below. If a session holding the whole structure fits the budget, none of
     this is built. Trade-off: none; it decides whether the rest matters. [section 9; ADR 0032 section 0]
2. **How is a scope declared?**
   - (a) A query evaluated by the store; (b) containment (a subtree, an area, a named part); (c) a neighbourhood of k hops around
     anchors; (d) a set of kinds or labels.
   - Recommend (b) and (c) as the interactive ones (open an area; expand around an item), and (a) for saved or computed contexts,
     always evaluated by the store, never by the engine. Trade-off: a query scope is a snapshot and is reloaded, not diffed, when
     the source changes. [section 1]
3. **What is the unit of loading when a user expands?**
   - One node's adjacency; a container's subtree; a page of ids.
   - Recommend: the engine asks for adjacency, and the host may answer with more (a subtree, a page). Trade-off: the host's
     choice may over-load; it can never under-load. [section 4]
4. **What happens at a hub?** A node with very many edges.
   - Refuse to expand; show the count and load by page or by filter; or load everything.
   - Recommend: show the count at once (it is a boundary count), expand by page or filter, and refuse an unbounded expansion with
     its size. Trade-off: a user cannot "see everything around a hub" in one step, which is also what the screen cannot draw.
     [sections 3, 4]
5. **What may an answer be when the part is not enough?**
   - Demand more and repeat; refuse; or answer a lower bound that says so.
   - Recommend: demand or refuse by default, a lower bound only when the caller asks for one, and never an answer that is silent
     about it. For questions about the whole graph, is there a store-side query the host will use? Trade-off: some questions
     (global counts, absence, shortest paths) cost round trips or go to the store. [section 5]
6. **Consistency or freshness?**
   - Pin one store revision per session and offer a refresh; or follow the latest revision automatically.
   - Recommend pinning: all blocks of a session belong to one revision, the user sees "a newer revision exists", and refresh is a
     diff of the part or a reload. Trade-off: a session can be behind the store until refreshed. [section 7]
7. **What is the memory budget, and what goes first when it is reached?**
   - Budget per session and sessions per process; evict least recently used blocks back to stubs, or refuse to load more. What an
     open view shows is kept.
   - Recommend: evict far blocks to stubs within a byte budget, never what is on screen, refuse when even that does not fit.
     Trade-off: a user can lose context that is out of sight; it comes back by a demand. [section 6]
8. **Can the store give degrees and boundary counts cheaply?**
   - A stored degree per node and direction (or per edge type); a count query per demand; or nothing.
   - Recommend: a maintained degree or count, because "open ends counted, not dropped" and the hub rule depend on it. Without
     it every frontier costs an aggregate query and hub protection is weaker. Trade-off: the store maintains a number on every
     write. [sections 3, 4]
9. **Visibility: what may a stub or a count reveal?**
   - The same question as Q8 of ADR 0042 (what a user may see, including through a stub or a count); answer it there once. For
     partial sessions it matters in one more way: no in-memory part is shared between users with different visibility.
     [section 1; ADR 0042 Q8 and section 2]
10. **Dangling edges.** An edge that names an id the store does not have (or has no target).
    - Hidden (today's default); or drawn as an open end with its id and a count.
    - Recommend: an option, default as today, because it is data-quality information some users want and others find noisy.
      Trade-off: the option and its drawing are a layout and scene change. [section 3; #447]

## Context

A session today holds the complete structure of one source and loads properties on demand (ADR 0031). Counted heap of a resident
session after an import: 54, 157 and 516 MB at 100k, 300k and 1M generated nodes (`benchmarks/results/memory-1m-20261128.md`).
Caveats that belong to these figures: they were measured after the memory changes of 2026-11-28, on one machine, with a
counting allocator, before the columns of #304 and the CSR of #314. The "about 0.5 KB per node" is derived from them (516 MB
over 1M nodes), not measured on its own. Nothing is measured at 5M or 10M; an extrapolation is not a result.

ADR 0032 asked for a gate before building: measure how far one full session reaches. The owner's position since then
(addendum of 2026-12-05, ADR 0032) makes partial graphs a goal and not only a last resort: a session holds a **reachable
context** of a graph of any size, and the rest stays in the store. The same release introduces the storage adapter (ADR 0042),
which is the host-side half of everything loaded here.

The rule that carries the whole design, unchanged: **a session never answers silently from an incomplete graph.** Every answer
that read, or could have read, something not resident is a demand, a refusal, or an answer with an explicit completeness
record.

## Decision

### 1. Scope: how it is declared, and the cache key

- A session is opened with a **scope** (ADR 0032 section 1): `all` (default, today's session, byte-identical), `subtree`,
  `labels`, `neighbourhood` (k hops, direction and edge types, `k` bounded) or `query`. A scope is a function from the source
  graph at revision R to a set of nodes and edges, and **the store evaluates it** through `loadScope` (ADR 0042). The engine
  only receives the result.
- Edges are members when both ends are members. An edge with one member end is a **boundary edge** (section 3).
- **Cache key.** `(sourceId, storeRevision, scopeDigest)`, where the digest is the SHA-256 of the scope's canonical JSON (sorted
  keys, sets sorted by id bytes, defaults omitted, a query's text and parameters byte for byte; ADR 0032 section 1). The
  principal is part of `sourceId` (ADR 0042). Two scopes with the same members but different declarations are different keys;
  equivalence is not decided and the host normalises if it wants sharing.
- **Proposed here: expansion is session-private.** A session grows past its declared scope by expansions (section 4). The cache
  entry stays keyed by the **declared** scope, so a shared entry is never changed by one user's expansion. An expanded session
  is a private session that started from that entry; its snapshot records the declared scope, the revision and the expansions
  (which blocks, as marks), so it can be restored. Promoting an expanded state to a shared scope is the host declaring a new
  scope. Why: a key that moves with every click would never be a hit, and sharing would need equivalence of scopes.

### 2. Frontier: stubs

- A **stub** is a node whose identity (id, parent chain, label, kind) is known and whose adjacency is incomplete, recorded **per
  direction and per edge type** (ADR 0032 section 2). Stubs come from the scope's border, from containment closure (an ancestor
  outside the scope, so `parentId` is never dangling) and from the far ends of boundary edges.
- Stubs live per revision and per scope, never in the canonical `Graph` that snapshots exchange without them. Canonical graph,
  view projection and scene stay separate types.
- A stub is **never drawn as if it were complete** (ADR 0032 section 2; the drawing is #447): a stub style, no ports for
  edges it does not know, and a way to expand.
- Layout of a partial session is the layout of the part, and its metadata says so; a crossing count of the part is not the
  graph's.

### 3. Open ends: counted, not dropped

- For every member with edges leaving the scope the session keeps **counts per direction, edge type and outside container**,
  exact at the loaded revision and supplied by the store with the scope (`boundary` in ADR 0042). A count is never a sample.
  Boundary edges are drawn as the aggregates `liftEdges` already makes for collapsed containers, with logical direction kept.
- Three kinds of open end (ADR 0032 addendum A1): **not loaded** (the end exists outside the scope: a stub), **unresolved** (the
  edge names an id the store does not have) and **no target**. The first is a stub with a "load" action; the other two are a
  short segment with a thick end point at a port, with the id as label. Open ends at one node aggregate to one segment with a
  count. When the missing node arrives, the open end becomes an ordinary edge through the patch path and a new revision.
- The rule "unresolved edges are excluded before selection" stays the default; showing them is an option (customer question 10;
  #447 names it).
- Counts are not nodes: `count(n)` counts members; stubs and open ends are separate counters, and a count that must include
  them is a lower bound (section 5).
- **Hub rule.** A node whose count exceeds `maxBlockNodes` is not expanded by one demand: the demand would be refused with its
  size before anything loads (ADR 0032 section 3), and the user expands by page or by filter. The count is shown either way.

### 4. Block loading: the demand and resume protocol

The structural counterpart of the property demand (#278/#301), in the same envelope (ADR 0032 section 3):

```
engine → host:  {ok: false, error: "demand",
                 demand: {blocks: [{on: "adjacency", ids, direction?, types?}, ...], columns?, rows?, round}, demandSize}
host → adapter: loadBlocks(sourceId, demand.blocks, {revision, signal, deadlineMs})
host → engine:  the same request again, with `payload.blocks` (the loaded blocks, each marked `complete`) and `round`
engine → host:  an answer, or another demand with round + 1
```

- **Resume is a repeat, not a continuation.** The engine does not suspend a query. Each round is a fresh, deterministic run on
  the resident part; a run that touched an incomplete part is discarded, never answered (as #278). The host loads, applies the
  blocks in one step, and sends the request again. This keeps the core synchronous and pure, and it is the same protocol in all
  three deployment modes.
  Queries and traversals use this protocol over a query-local overlay: [ADR 0044](0044-scope-demand-queries.md) (proposed, #582).
- **Demand unit (proposed here, as ADR 0032 proposed):** the engine names **adjacency of a node set**; a host may return a
  larger block (a subtree, a page) as long as it is complete for what was asked. Subtrees and ranges are storage and eviction
  units inside the session, not demand names. Reason: the engine knows only what the query needs; the host knows its store's cheap unit.
- **A block is applied all or nothing.** The engine checks what it can: the revision equals the session's, ends exist or are
  stubs, no duplicate edge ids, loaded counts equal the host's count for each node, edge order carried from the source. A block
  that fails is refused (`blockMismatch`, nothing applied). A block for another revision is `stale`.
- **Bounds.** `maxRounds` (host), `maxBlocks` and `maxBlockNodes` per round (a larger demand loads nothing and is refused with
  its size), and a time budget. A query whose actual reads fit is never refused for a bound it did not reach. A traversal with a
  `LIMIT` or a bounded path demands only what the bounded run reads; an unbounded traversal over a frontier is refused with its
  demand size, not looped.
- **Load-order independence (a test, not a hope).** Once every part a query reads is complete, the answer is identical to the
  answer of a full session at the same revision, for any block order, any block sizes the host chose, and any thread count.
  The conformance suite of ADR 0042 runs exactly this.
- **Expansion is the same protocol** started by the user instead of a query: "load the stubs of this frontier", "k more hops",
  "add this query's result". One round gives one new **session revision**; the **store revision** does not change (section 7).
  Views redraw from the new session revision.
- **Where the host loads.** In backend-only and split modes the backend calls the adapter. A browser replica that needs a block
  asks its backend (a transport message, open: ADR 0032 question 11); in browser-only mode the page's own adapter loads. A
  replica never claims to be more complete than its primary.

### 5. Completeness: an answer is never silent about it

Every answer of a session with a scope other than `all` carries a completeness record, omitted when complete so complete
sessions are byte-identical to today (ADR 0032 section 4; extends `sourceBounded`):

```
"completeness": {"scope": "<digest>", "complete": false, "reason": "frontier"|"scope"|"stubs", "stubs": n, "boundary": n}
```

The record is about **what the answer read**, not about the session: a query that stays inside complete parts is
`complete: true` even when the session has stubs. Rules, in short (the full table is ADR 0032 section 4):

- Rows, paths, `shortestPath`, negative patterns (`NOT EXISTS`, `OPTIONAL MATCH` absence), `min`, `max`, `sum`, `avg`,
  `collect`, `ORDER BY ... LIMIT` over incomplete adjacency: **must demand.** Absence is exactly what incompleteness destroys.
- `count` and `exists` that include stubs or boundary: demand by default; a **lower bound** (`complete: false`,
  `lowerBound: true`) only when the request says `allowPartial: true`.
- Layout, scene, overview and communities answer over the part and say so; communities of a scope are not the communities of the
  source.
- `export` and `snapshot` carry the scope, stubs and counts: a replica of a partial session is a partial session.
- A client renders stubs as stubs and decides on any badge; the engine never hides the flag.

Global questions (components of the whole graph, an unbounded path, a count of every node of a kind) belong to the store;
the engine answers what the part can answer completely, or says it cannot (customer question 5).

### 6. Eviction: within a byte budget

- The session keeps a **block table**; blocks are counted by `memory()` and `estimate`. When `blockBudgetBytes` is reached,
  blocks loaded by demand **beyond the declared scope** are evicted **least recently used**, where used means read by a run that
  became an answer. The declared scope's own members are pinned: they are never evicted, so the declared scope is the
  smallest part a session ever holds.
- **Eviction restores the frontier.** The evicted block's nodes become stubs (identity kept where cheap), its completeness marks
  are removed, and the neighbours' boundary counts go up; the next read demands again.
- **What an open view shows, and its ancestors, is pinned.** When the pinned part plus the declared scope exceed the budget, the demand is
  refused (`budget`), as ADR 0031 refuses a load. The process budget of ADR 0031 (between sessions) is unchanged.
- **Recovery and warm start** carry the scope, the revision and the marks of loaded blocks, not their content; the host loads
  them again (#250, #305). A stored snapshot is used only for the same scope digest.
- Eviction must keep default (full) sessions byte-identical: it is off for scope `all`.

### 7. Consistency: one source revision per session

- **All blocks of a session belong to one store revision.** The engine refuses a block for another revision as `stale`; the
  adapter must read at the session's revision or fail with `revisionGone` (ADR 0042 section 2).
- **Two revisions, kept apart.** The store revision is fixed for the session until a refresh. The session revision moves with
  every applied change, edit or expansion. Expansion changes the second, not the first.
- **A store change** is handled by the host as in ADR 0042 section 5: `changesSince` restricted to the part (and the changes to
  boundary counts and stubs it causes), a diff of the part, or a reload of the scope. **The safe default is reload**; the engine
  never assumes a block is still valid. A `query` scope is reloaded unless the host can diff its member set.
- **In-flight demands** are statements about `(store revision, round)`. If a refresh moved the session first, the host's answer is
  refused as `stale` and the request repeats from round 0 at the new revision. No mixed-revision answer exists. `minRevision`
  applies to blocks as to the session.
- Cross-session consistency is not a goal.

### 8. Non-goals

- **Distributed queries across sessions or pods.** No session asks another; no query is split by scope and merged. Global
  questions belong to the store.
- **No guessing of scope.** The host declares it; the engine does not predict what a user will look at.
- **No persistent partial graph and no multi-writer in the engine.** The store is the source of truth; writes go through
  `commit` (ADR 0042) with one writer per scope (ADR 0041).
- **Writes through a partial session** are patches or `queryWrite` changes whose every touched element is a member or a stub
  with known identity; a change that touches an element outside the part is refused before `commit`.
- **No completeness guarantee for what cannot be bounded.** Such an operation is refused with its size, not made to work.
- **Nothing here requires `SharedArrayBuffer`** or cross-origin isolation.

### 9. What must be measured before building

The gate of ADR 0032 section 7 stands, with the customer's numbers added. A benchmark under `benchmarks/` with a results file
(machine, build, seed, options, load recorded, as the project rules require):

1. **Reach of one full session at 1M, 5M and 10M generated nodes**, at the reference generator's degree and nesting and at one
   high-degree shape, with and without the CSR (#314), interned ids (#262) and columns (#304): counted heap after import, peak
   during import, import time, warm start (#305), recovery (#250), a selective query, a `reveal`, a 3-hop traversal, and the peak
   of a `diff` of 0.1 % of the nodes. Native and WASM (WASM has a 4 GiB ceiling and does not give memory back). Existing: 100k,
   300k and 1M only (`memory-1m-20261128.md`).
2. **Break-even** between loading a block through the adapter and a full import, at several scope sizes, and the cost of demand
   rounds for a k-hop traversal on a partial session against the same traversal in the store (a recursive query, #314). This
   decides the block unit (section 4) and whether a deep traversal demands or goes to the store. The adapter's round trip
   against PostgreSQL/AGE is part of it (ADR 0042 section 9); the existing store comparison
   (`benchmarks/results/oracle-stores-20261208.md`) has in-process stores only and flat graphs of mean degree 3.
3. **Cost of expansion on a shared session** with and without structural sharing (section 10): what one demand round costs at
   100k and 1M, with a reader holding the revision.
4. **The customer's shape:** the same measurements on a synthetic graph with the customer's size, degree distribution and
   nesting (question 1), not on the customer's data.
5. **Hub behaviour:** the demand size and the refusal path at degrees from 10^3 to 10^6.

**Thresholds** (proposed in ADR 0032, decided by the owner when the measurement exists, not claims): partial sessions are built
only if at least one holds with #262, #304 and #314 in place: the kept heap at the size a host needs is more than 25 % of the
process budget one source may use; cold load or recovery exceeds the interactive budget (proposed 30 s); WASM cannot hold it; or
the peak of a diff or import exceeds what the process allows. If none holds at 10M, this is not built.

### 10. Dependencies

- **ADR 0042 (storage adapter).** Everything loaded here arrives through `loadScope`, `loadBlocks` and `loadProperties`, and
  every refresh through `changesSince` or a reload. Without that contract there is no host to fulfil a demand. ADR 0042 is
  therefore decided first; the in-memory adapter and its conformance suite come with the first build.
- **#521 (structural sharing between revisions).** Each expansion or eviction changes the session, which means a new revision.
  Today a write copies the whole graph when a reader holds the current revision, which is the normal case for a shared session
  (an estimate from issue #521, not a measurement of this design: about 0.5 to 1 s at 1M, O(graph)). With that cost, an expansion that adds a few thousand elements would
  cost O(graph) and interactive exploration at 1M would not be interactive. With chunked structural sharing a round costs O(blocks
  touched). So #521 is a **prerequisite for large partial sessions on shared sources**; it is not needed for a private,
  single-owner session that takes its graph out for the write (ADR 0041 decision 5, opt-in) and it is not needed at sizes where a
  copy is cheap. The measurement in section 9, item 3 decides which case applies; the copy cost already measured for the
  pointer-swap design is in `benchmarks/results/publish-pointer-20261209.md`.
- **ADR 0041.** One writer per scope; revisions as versions; a block application is a write that publishes one revision.
- **#447 (open ends in layout and scene).** Needed for stubs and open ends to be drawn; it needs no store change and can go
  first. **#314 and #304** lower the per-node cost and are part of the gate, not of this protocol.

## Alternatives considered

- **Load by id range as the demand name.** Cheap for a store that pages by key, but ids are interned per session and revision, so a
  range is not a stable name, and a traversal needs several ranges per hop. Ranges stay a storage unit.
- **Containment subtree as the demand name.** Right for hierarchical views, wrong for a traversal that crosses containers.
  Kept as a scope kind and as something the host may return.
- **Suspend and resume a query inside the engine.** Needs a coroutine or a stored executor state, which breaks the pure,
  synchronous core and the determinism argument. Repeat from round 0 is simple and testable, at the price of rework per round.
- **A moving cache key** (scope grows with expansion). Never a hit; replaced by session-private expansion (section 1).
- **Follow the latest revision automatically.** Gives mixed-revision answers unless every block is re-validated; pinning with an
  explicit refresh is the one that can be stated and tested.
- **Do nothing; answer from the store.** The right answer for whole-graph questions and for sources that fit; this ADR does not
  change that (section 8).

## Consequences

- If the gate opens, a session can hold a connected part of a graph that does not fit one session, and say what it does not
  know. If it does not open, this ADR costs a document and the conformance suite of ADR 0042.
- Every query operation on a partial session needs a classification (may answer, must demand, lower bound), tested against a
  full session.
- Repeat-from-round-0 makes deep traversals cost rounds; the break-even measurement may send them to the store.
- Snapshots of partial sessions are smaller and carry scope and marks; a replica of a partial session is partial.
- Sharing of in-memory parts between principals with different visibility is given up (question 9).

## Open questions

1. The block unit, final, after the break-even (section 9, item 2).
2. Whether the store can report completeness of adjacency cheaply (customer question 8; ADR 0032 question 2).
3. Containment closure: do outside ancestors carry boundary counts, so a collapsed ancestor draws correctly?
4. Which aggregates may answer a lower bound, and how `allowPartial` is spelled so it cannot be set by accident.
5. Transport of a browser replica's block demand to its backend (ADR 0032 question 11).
6. How a view behaves when the pinned part exceeds the budget: shrink the view, refuse the demand, or evict into stubs.
7. The option name and levels for open ends, and where they are placed in the layout (ADR 0032 addendum, open questions 1 and 2).
8. Whether expansion state is stored per user or per view descriptor (ADR 0033 addenda).

## Addendum (2026-12-11): the step plan for #448, and step 1 as built

Status: steps 1, 2, 3, 4, 5a, 5b and 6 are built (provisional, opt-in; step 3 in part, see "Step 3 as built", "Step 4 as built", "Step 5a as built", "Step 5b as built" and "Step 6 as built"); the other steps are a plan (step 8 is designed in ADR 0044). Issues #448 (the whole), #446 (the contract, steps 1 and
7), #447 (steps 3 and 5). The order below follows risk: what needs no session first, then the session, then growth, then memory.
Each step is a PR and is only done when its gates hold. Gates that apply to every step: `cargo fmt --all -- --check`, `cargo check
--workspace --locked`, `cargo test --workspace --profile fast --locked`, new tests also in the debug profile, default answers and
snapshots without a scope byte-identical (the stored fingerprints of `benchmarks/results/fingerprints-20261210-default-0.15.0.jsonl`
through `benchmarks/fingerprint_compare.py` on a release build whenever a default path is touched), native = WASM
(`tools/platform-parity.mjs`), `sh apps/playground/build.sh` whenever the protocol or the ABI changes, no performance claim without a
results file.

| Step | What | Gates beyond the common ones |
|---|---|---|
| 1 (built) | `openScope`: a neighbourhood scope (anchors, hops, direction, edge kinds) from adjacency blocks the host supplies, stubs and boundary edges, stale and malformed blocks refused; `referenceBlocks`, the in-memory reference adapter | Members and internal edges equal an independent reachability; every cut edge once with its direction; answer identical for any block order, chunking and padding; cycles, self-loops, parallel edges across the border; stale and mismatching blocks refused with nothing applied; parity |
| 2 (built) | A **session on a scope**: `openScope` with `open: true` (or the same blocks to `import`) makes a session over the members with the scope, the store revision, the stubs and the boundary counts kept beside the snapshot (not in the canonical graph). Only the neighbourhood kind exists in step 2; scope `all` does not exist yet (it arrives with the other kinds in step 5, and a session without a scope is the ordinary one). `completeness` on the reads `details`, `find`, `neighbourhood`, `trace` and `query` of such a session. Not built in step 2: `completeness` on layout metadata (step 3) and a query that reaches a stub demanding or refusing (it flags `reason: "scope"` instead; demand belongs to step 4). **Scoped snapshot:** `export`/`load` carry scope, stubs, counts and store revision, so a replica (split mode, browser) restores without the store and says it is partial | A scoped session's layout equals the layout of an ordinary import of the same members (stubs add nothing yet); a scoped snapshot restored equals the session it came from; a snapshot without a scope is byte-identical to today; a replica never claims completeness |
| 3 (built in part) | **Open ends in layout and scene** (#447), behind an option (`appearance.openEnds`), default off. Stubs as greyed nodes at their place in the hierarchy (needs the ancestor chain, which `reparented` and the ancestor stubs of step 1 already carry); unresolved and no-target ends as one short segment per node with a count, in flow direction; boundary edges to stubs as aggregated edges (`liftEdges` path). **Built:** the segments with counts, for all three kinds of end including stubs. **Not built:** stubs as nodes, the aggregation via `liftEdges`, and therefore the quality gates on lifted edges below (nothing is lifted yet; the segments are placed after the layout and move nothing). See "Step 3 as built" | Quality gates of lifted edges: valid geometry, edges in logical direction, 0 line-node hits, crossings and bends against the same view without the option; default fingerprints identical |
| 4 (built) | **Expansion** (`expandScope`): the stubs of a frontier, or k more hops from a node, as one demand round and one new session revision. The loaded block is merged through the patch path under `expectedRevision` and `expectedLayoutVersion`; a block of another store revision is `stale`, and the request repeats from round 0 (section 7). Session-private: the declared scope's cache key does not move (section 1) | Opening scope S then expanding to T gives the same members, stubs and boundary as opening T at once, and the same scene after the patch path's own validity gates; stale and torn blocks refused; a replica expands through its backend |
| 5 (5a built: `subtree`; 5b built: `labels`; `query` open) | **Scope kinds by the store:** `subtree`, `labels`, `query` through `loadScope` (the store evaluates, the engine receives members, stubs, open ends and counts); the unresolved and no-target ends as their own counters; refresh by reload (the safe default), diff of the part where the host can give one | A scope's answer equals the same scope evaluated over the full graph by an independent evaluator; the cache key is `(source, revision, scope digest)` with the digest as in section 1 |
| 6 (built, refined) | **Eviction to stubs** within a budget (`budget: {nodes?, bytes?}` of `openScope`; refined in "Step 6 as built": distance from the anchors instead of least recently used, the declared scope pinned, `evictScope`), originally within `blockBudgetBytes`: the block table, least recently used among blocks loaded beyond the declared scope, pinned views, refusal `budget` when the floor does not fit | An evicted block's nodes are stubs again with their boundary counts raised; the visible part is never evicted; the answers after eviction and reload equal those without eviction; memory counted by `memory()` and `estimate`; measured before any claim (section 9) |
| 7 | **The host adapter for a real store** (PostgreSQL jsonb first, `benchmarks/results/storage-pg-jsonb-20261210.md`), the conformance suite of ADR 0042, and the three deployment modes' transport (backend loads and the browser asks it; browser-only loads in the page) | The conformance suite on the reference adapter and on the store; the round-trip cost per demand round measured on the machine and revision recorded |
| 8 (proposed) | **Queries and traversals that demand their missing frontier and resume** (#582): the structure counterpart of the property demand on the `query` operation, over a query-local overlay of blocks, with budgets, a completeness record and the classification of what may be answered partially. Design and stages 8a to 8f in [ADR 0044](0044-scope-demand-queries.md) | The equivalence oracle (query on a partial session with demand = query on the full graph), block tampering, the session byte-identical after a query; measured before any latency claim (ADR 0044 section 9) |

### Step 1 as built

- **Operation `openScope`** (stateless, through `dispatch`, so it runs natively and in WASM; `crates/runtime/src/scope.rs`).
  Request: `{op, scope, revision?, blocks?, round?, maxDemand?}`; `scope` is `{kind: "neighbourhood", anchors, hops (at most 16),
  direction?: "out"|"in"|"both" (default both, omitted when default), edgeTypes?}`. Traversal follows `direction` and `edgeTypes`;
  the boundary is always complete in both directions, so a cut edge is never hidden by the traversal filter. Other scope kinds are
  refused (`error: "scope"`) and not guessed.
- **Demand and resume** exactly as section 4: `{ok: false, error: "demand", demand: {blocks: [{on: "adjacency", ids, direction:
  "both"}], round}, demandSize}`, one round per depth (a scope of `hops` hops takes `hops + 1` rounds with a host that answers
  exactly what is asked; a host that answers with more needs fewer). The host repeats the request with all blocks it has and
  `round`. The engine keeps nothing between rounds. A demand over `maxDemand` ids (default 10000) loads nothing
  (`error: "demandTooLarge"`, `demandSize`, `maxDemand`). An anchor the store does not have is `unknownAnchor`.
- **Block** (the contract of `loadBlocks` for `on: "adjacency"`): `{on, ids, direction: "both", revision, complete: true, nodes,
  edges, counts, missing}`. A block **certifies itself**: nothing the engine cannot check is taken on trust, so an omission can
  never look like an absence ("never silently wrong").
  - `nodes` carries the identity of the ids that exist, of every far end that exists and of all their ancestors (so a parent chain
    is never dangling and never cyclic: a cycle or a self-parent is `blockMismatch`).
  - `missing` (alias `dangling`) lists every id of the block and every far end of its edges that the store does **not** have.
    Every id and every far end is in `nodes` or in `missing`, never in both; an id in neither is an omission and is refused. A far
    end in `missing` is what makes an edge *unresolved*.
  - `edges` carries every edge incident to an id, in both directions.
  - `counts` is required for every id of the block (`{id: {out, in}}`, the edge counts as the store knows them; a self-loop counts
    on both sides) and is checked against `edges`; counts for an id that is not in `ids` are refused. This is what catches a block
    that lists an id but drops some of its edges.
  The engine refuses with `stale` (revision other than the request's, or blocks of two revisions; names the block) and
  `blockMismatch` (not complete, counts absent or different, an id or far end neither in `nodes` nor in `missing`, a node both in
  `nodes` and `missing` (also across blocks), a parent missing or a parent cycle, a node or an edge that differs between blocks,
  an edge missing from the complete adjacency of one of its ends (the block that carried the edge is named), an edge that touches
  no id of its block). Nothing is applied on a refusal.
  - **Rounds are the host's to cap.** The core echoes `round` unverified and keeps nothing between rounds; a host that loops must
    bound the number of rounds itself (a scope of `hops` hops needs `hops + 1`).
- **Answer:** `{ok: true, revision, scope (canonical), scopeKey (its canonical JSON), graph: {nodes, edges}, reparented, stubs,
  boundary, boundaryCounts, completeness, rounds}`.
  - `graph` holds the **members** and the edges whose two ends are members, sorted by id. Edge order of the source is not carried
    yet (open, as ADR 0032 section 3 asks); output is deterministic and independent of block order.
  - **Stub representation.** A stub is *not* in `graph`, not in the canonical graph, not an edge: `stubs: [{id, kind, label,
    parentId, reasons: ["boundary" | "ancestor"], adjacency: {out: "notLoaded", in: "notLoaded"}}]`, sorted by id. Reasons are the
    far end of a cut edge and/or an ancestor of a member or stub outside the scope (containment closure; the chain up to the root is
    complete). A member whose parent is a stub appears in `graph` with its `parentId` left out, and `reparented: [{id, parentId}]`
    names the true parent: the graph imports as it is and no structure is invented.
  - **Members' edges are the induced subgraph.** `graph.edges` holds every edge of the store whose two ends are members, whatever
    its type and direction: `edgeTypes` and `direction` filter only the traversal (which nodes become members), never the edges
    among members.
  - **Unresolved edges are excluded** from `graph.edges` and from the traversal (CLAUDE.md: "Unresolved edges are excluded before
    selection"); they are listed in `boundary` only, with `end: "unresolved"`.
  - **Boundary edges** (every edge with exactly one member end, once): `{edge, kind, source, target, member, direction, end, other?,
    weight?}`. `direction` is the member's side: `out` if the member is the source, `in` if it is the target; `source` and
    `target` stay as in the store (logical direction). `end` is `stub` (the other end exists, `other` is the stub), `unresolved`
    (the store has no such id; `other` names it, no stub, no node) or `noTarget` (the edge has no target). A boundary edge is
    never in `graph.edges`: it does not count as resolved. An edge with both ends outside is not in the session; an edge with
    both ends inside, a self-loop of a member included, is internal. `boundaryCounts: [{node, direction, end, count}]` sums to
    the list.
  - `completeness: {complete, reason?: "frontier"|"stubs", stubs, boundary}` is always stated for a scope; `complete` is true only
    when there is no stub and no boundary edge.
- **`referenceBlocks`** is the pure in-memory reference adapter: `{graph, revision, demands: [{on: "adjacency", ids}]}` answers
  `{ok, revision, blocks}` as above (with `counts` for every id and `missing`; a parent cycle in the graph is refused with
  `blockMismatch`). It stands for `loadBlocks` in tests, the playground and the Node package; a store adapter must
  give the same blocks (the conformance suite of step 7 compares them). It is not a store: it reads a whole graph from the request.
- **Not in step 1, by design:** a session, a snapshot field, layout or scene changes, `expandScope`, scope kinds other than
  `neighbourhood`, a SHA-256 scope digest (the `scopeKey` is the canonical text; the digest of section 1 comes with the cache in
  step 5), block kinds `subtree` and `range`, eviction. Expansion of step 4 is the same request with a larger `hops` or more
  anchors over the blocks already held; step 1 already gives the equal-to-opened-at-once property for any block set.
- **Deployment modes:** the operation is stateless and pure, so backend-only (the backend loads and answers), split (the backend
  loads, the browser can resolve with the blocks it receives) and browser-only (the page loads through its own adapter) all work
  with the same requests.
- **API status:** provisional. Names and shapes may change before step 2. No typed method and no `.d.ts` are added: `openScope`
  is reached through the generic request path (`run`/`dispatch`) like other operations without a typed method; typed methods come
  with the session in step 2.

### Step 2 as built

- **Opening.** `openScope` with `open: true` through a session (`EngineSession::run*`, so also `shared_sessions` and the WASM session
  handles); plus the import's `options`, `layout`, `scene`, `nextMark`; no `limit` (the scope is the bound). The stateless
  operation ignores `open` and answers as in step 1. While blocks are needed the answer is the demand (or a refusal: `stale`,
  `blockMismatch`, `unknownAnchor`, `demandTooLarge`) and the session is unchanged. When the scope resolves, its members are imported
  through the import path (no new graph semantics; stubs and boundary edges are not nodes and not edges) and the answer is the
  import's plus `scope`, `scopeKey`, `storeRevision`, `completeness`, `stubs`, `boundary`, `boundaryCounts`, `reparented`, `rounds`.
  Layout simply lays out the members.
- **What the session keeps** (`PartialScope`, beside the snapshot, never in the canonical graph): `scope` (canonical), `scopeKey`,
  `storeRevision`, `stubs`, `boundary`, `reparented`. A later `import` makes the session ordinary again.
- **Snapshots.** `export` stamps the scope into the snapshot it hands out (`snapshot.partial`, omitted for every other snapshot) and
  `load` takes it out again into the session, so a restored replica says it is partial; export after load equals the original export.
- **`completeness`** on `neighbourhood`, `details`, `find`, `trace`, `query` of a scoped session (absent in full sessions):
  `{complete, storeRevision, reason?: "boundary" | "scope", openEnds?, boundaryNodes?, boundary?}`.
  - `neighbourhood` and `details` are exact. `neighbourhood`: partial (`reason: "boundary"`) exactly when a member at a distance
    below `hops` has a cut edge on a side the request's `direction` follows and of an `edgeKinds` kind it follows; `openEnds` counts
    those edges, `boundaryNodes` names the members. The completeness uses the `hops` the request asked for: a walk that the
    request's budget cut short is signalled separately by `truncated`, and a truncated answer is not thereby flagged partial. `details` of a node: its cut edges are listed as `boundary` entries (the
    `boundary` shape of `openScope`), `openEnds` their count; `incoming`/`outgoing` count only resolved edges. `details` of an edge
    is complete (a boundary edge is never an edge of the session).
  - `find`, `trace`, `query` read the whole scope: `complete` false with `reason: "scope"` whenever the scope has a stub or a
    boundary edge; `openEnds`/`boundaryNodes` for the members a `find` match or a `trace` path names.
  - Errors carry no `completeness`.
- **Staleness.** A request may carry `storeRevision` (the revision the host knows to be current): another value than the session's is
  refused (`{ok: false, error: "stale", storeRevision}`), never applied. Every `completeness` carries the revision, so that the
  expansion of step 4 can refuse mixed revisions. Graph edits (`patch`, `change`, `diff`, `payload`, `queryWrite`, `batch`, `add`, and
  `release` of `content`) are refused on a scope session: the boundary would describe what is no longer there; step 4 merges
  blocks through the patch path. The refusal is one helper (`scope_write_refusal`) asked on both ways into the session: the value path (`run_value`) and the text paths of `run` that read a graph into its type (`payload`, and `diff` with a `graph`, which go the general way on a scope session). Every other session operation was checked on both paths: `import` and `load` replace the whole session (and set
  or clear the scope), `recall` restores a snapshot of the same revision (kept snapshots are cleared by `import`), `index`,
  `keep`, `columns`, `estimate`, `memory`, `export` and the reads change no graph, and the view operations (`toggle`, `move`,
  `filter`, ...) change the drawing only.
- **Older readers.** A reader of 0.15.0 or earlier cannot be made to refuse a scoped snapshot cheaply. Its `load` does not check
  `schemaVersion`; its reads (`find`, `details`, `neighbourhood`, `trace`, `query`, `export`) do not either (only edits and view
  requests refuse a `schemaVersion` other than 1, and an `engineVersion` other than their own); `Snapshot` has no
  `deny_unknown_fields`, so it ignores `partial` and answers as complete. A higher `schemaVersion` for scoped snapshots would
  therefore refuse only edits, and would touch every `schemaVersion != 1` check of the current reader, so it is not written:
  `schemaVersion` stays 1 and ordinary snapshots stay byte-identical. The limit: a host that sends a scoped snapshot to a reader
  of an earlier engine must check `snapshot.partial` itself. The release that ships step 2 changes `engineVersion`, which refuses
  the edits of an older reader on such a snapshot, but not its reads.
- **`load` validates the scope.** A `partial` with a `scopeKey` that is not a string, a null or missing `storeRevision`, `stubs` or
  `boundary` that are not arrays, a stub that names a node of the graph, or a boundary entry whose `member` is not in the graph is
  refused with a reason, and the session is unchanged.
- **Not in step 2:** open ends in layout and scene (step 3), `expandScope`, other scope kinds, eviction, a typed npm method (so no
  `.d.ts` yet: reached through the generic request path), `completeness` on stateless `dispatch` reads of a snapshot that carries
  `partial` (a replica loads it into a session, which flags).
- **API status:** provisional.

### Step 3 as built (#447, provisional)

- **Option.** `appearance.openEnds` (boolean, default false, omitted when false), passed as the import's `options` of `openScope` with
  `open: true`. It is a drawing option: it is read when the scene is built, never by the layout. Without it, or in a session that is not
  on a scope, the scene has no `openEnds` field and is byte-identical to today's. The levels the addendum of ADR 0032 leaves open stay
  open: this is the first level ("ends"); the greyed stub nodes at their place in the hierarchy (second level) are **not built**.
- **What is drawn.** Every boundary entry of the session (`stub`, `unresolved` and `noTarget` ends alike) becomes part of one scene
  item `openEnds[]` per **(node, direction, kind of end)**: `{id, node, direction: "out"|"in", end: "stub"|"unresolved"|"noTarget",
  count, kinds, farEnds, farEndCount, members?, points, label}`. `count` is the number of boundary edges it stands for (parallel edges
  to one far end, edges to several, and both kinds of an edge are summed; the counts of all items sum to the boundary list);
  `kinds` the sorted edge kinds; `farEnds` the sorted far-end ids (the stub's id, or the id the store does not have; at most 16, with
  `farEndCount` the number of different ones; none for `noTarget`). `points` are two points in the **edge's logical direction**: from
  the member's border to the free end for `out`, from the free end to the border for `in`, so incoming and outgoing segments are
  distinguishable by data and a renderer draws the arrowhead at the end of the points and a thick end point at the free end. `label`
  is the box for the count. A self-loop of a member is internal and never an open end; an edge between two outside nodes is not in
  the session. For a member hidden by a collapse the item is drawn at the collapsed container that stands for it (`node` = the
  container, `members` = the member ids); for a member hidden by `filter` (and for a hidden edge kind) it is left out. Limit: a member that `filter` hides but that lies inside a collapsed container is still counted at that container (the collapse stands for all its members; the scene does not know which of them the filter removed).
- **Stub nodes are not drawn as nodes.** The stubs of step 1 (`stubs`) stay in the answer and in the session's `partial`, and a far end that
  is a stub appears only as an id in `farEnds`. The scene has no node for them (placing one needs the ancestor chain and a layout region:
  the second level).
- **Placement and what is guaranteed.** The ends are placed on the finished scene (`arqlet_scene::open_ends::attach`), after the
  layout, so **no box, route, port, label or crossing of the members moves for them**: the members of a scope drawing are exactly where
  the layout of the same members (the induced subgraph) puts them, and the scene differs only in `openEnds`, `bounds` (grown to hold
  them) and the conflicts (below). This is stronger than "positions may change where the stubs need room": the room is found, not made.
  An outgoing end leaves on the side the flow runs to, an incoming one arrives from the side it comes from (the orientation of the
  member's area; for an area without one, such as an automatic or organic one, left to right). The segment is tried on that side, then
  across the flow, then on the other side, at lengths 24, 16 and 10, in seven slots along the side; it takes the first that meets no box
  (a clearance of 2) other than the member and its ancestors, stays inside the content area of its parent container (below the header),
  keeps 6 from other open ends and hub references, and meets the fewest route segments (a route crossing is allowed, a box hit is
  not). Where nothing is free the segment keeps 6 units on the middle of its first side and the scene reports a conflict
  `open-end-through-node` naming the node; no scene of the tests has one. Not a rectangle (circle): only the middle slot of a side. The box of the count is held to the same rules as the segment (no box hit, inside the content area of the parent); a candidate whose count box does not fit is not free. The count box is not checked against route segments, other open ends' count boxes or hub references, only against boxes.
- **Deterministic and portable.** Pure geometry on the scene (no host math beyond `min`, `max`, `+`, `-`, `*`, `/`; no `usize`
  arithmetic that can overflow; grid cells are `i64`), independent of the order of the input, blocks and threads (no parallel path). The
  scene of a replica restored from `export`/`load`, and the stateless `scene` of an exported snapshot, equal the session's.
- **Scope of the change.** `crates/scene` (`open_ends.rs`, the field `Scene::open_ends`), the option in `AppearanceConfig`
  (`crates/model`), `filter::scene_with` and the scene of the scope session (`crates/runtime`), the scene columns carry `openEnds` as they
  carry `hubRefs` (the `columns` description gets the key only when there are ends), the contracts (`packages/contracts`) are
  regenerated, the SVG viewer draws a dashed stub with an end point, the count and a tooltip (`packages/viewer/svg.js`). **Not built:**
  the WebGL scene renderer and the React Flow adapter do not draw open ends yet; the playground has no scope UI, so no control; layout
  that reserves room for the ends (the layered placement does not know them, so a tightly packed member can force a shorter stub or
  another side); stub nodes (above); the lifted aggregation of boundary edges to stubs inside one outside container (`liftEdges`).
- **Tests.** `open_ends::` in `crates/runtime/tests/open_ends.rs`: ends appear exactly for the boundary entries (counts sum to the
  boundary list, per node, direction and kind of end equal `boundaryCounts`); direction, kinds and far ends across a cycle, a
  self-loop, parallel edges of two kinds, an unresolved and a no-target edge; the members' scene equals the scene without the option
  (all of `nodes`, `routes`, `ports`, `labels`, `crossings`); no segment meets a box or another segment, inside a container it stays
  in the content area, and `validate_geometry` of the members is clean; the four flows; a node with ends of all kinds; the same bytes for
  any block order, on a replica and for the stateless `scene`; a collapsed container; a hidden edge kind; no field without the option.
  `packages/viewer/open-ends.test.mjs`. Native = WASM = Node module: the line `scope open ends` of `tools/platform-parity.mjs`.
- **API status:** provisional; the field names, the grouping and the option may change.

### Step 3, levels of `appearance.openEnds` (#447, 2026-12-13, provisional)

The boolean of the first level is replaced (the engine is provisional; `true`, `false` and `null` are refused, with an error that names `openEnds` and the three levels) by three levels, as decided by the owner:

| Level | What the scene draws |
|---|---|
| `"hidden"` (default, omitted from options and snapshots) | Nothing new: the scene of any graph. Default answers, snapshots and fingerprints are byte-identical to before. |
| `"unresolved"` | `openEnds[]`, as in "Step 3 as built", for the edges that have no target and the edges whose target id the graph or the store does not have. The stubs of a scope (ends that exist in the store) are neither nodes nor segments. |
| `"all"` | The same segments, and the stubs of a scope session as **greyed nodes at their place in the store's hierarchy** (ancestor stubs are greyed containers; a member that the scope had reparented to the root stands in its original parent again). `scene.stubs` lists their ids, sorted: the marker a host uses to load them (`expandScope` with `at: [id]`; once loaded a node is a member and leaves the list). The boundary edges to a stub are ordinary edges of the drawing, with routes, in their logical direction. |

- **Where the option lives.** `LayoutOptions.appearance` (as before): it travels with the snapshot, so a replica, `export`/`load` and
  the stateless `scene` draw the same, and the default is omitted. It is not part of the layout key of anything else.
- **Plain imports.** The import keeps, with a level other than `hidden`, the edges without a target and the edges to an id the
  graph lacks in `Snapshot::open_edges` (omitted when empty; an edge to a missing id is taken out of the graph, which the import
  refuses at the default level with `Missing target`; an edge without a target stays and is left out of the layout as always,
  `omittedUnresolvedEdges` unchanged). The graph the snapshot keeps (`sourceGraph`, `graph`) is the import's without the
  option: it does not contain the edges to a missing id, which live in `openEdges` (`export` and `load` carry it, and so does every
  operation that makes a snapshot from another: `inherit_bounds`). An edge whose source is missing is refused (`Missing source`) at every
  level: the option relaxes a missing target only. **Edits (chosen: refuse, not apply).** A `patch` (and `change`, `queryWrite`,
  `diff`, a deferred patch) on a snapshot with `openEdges` is refused, naming the reason, when it touches them: it removes an open
  edge or its source node (or a container above it), adds a node of the id an open edge lacks as its target, or adds or changes an
  edge of the id of an open edge (`patch::refuse_open_edges`). Any other patch applies and the open edges stay as they were.
  Applying such a patch to the open edges (moving an edge into the graph when its target arrives) is a follow-up. Risk: a stub whose
  parent chain the scope record lacks would make the second layout of `"all"` fail; the opening refuses such blocks (`blockMismatch`:
  a node names a parent the block does not carry), so a record has the chain, and the scene is not degraded. Limits: an edit (`patch`, `diff`) does not add to `open_edges`; a view over a shared source (ADR 0033) does not carry it
  yet; in a bounded import an open end whose source is not selected is not drawn.
- **Scope sessions.** The segments come from the boundary entries of kind `unresolved` and `noTarget` (as before); the entries of
  kind `stub` are drawn as nodes and edges at `"all"` and not at all at `"unresolved"`.
- **How the stubs are laid out.** At `"all"` the scene is built from a second layout: the session's graph with the reparenting undone, the
  stubs and the boundary edges to them, laid out with the session's options and collapsed containers, as a fresh import of that
  graph (so the members' positions come from that layout and may differ from the layout of the members alone; the placement
  guarantee of "Step 3 as built" holds for the segments of the unresolved ends on that scene). The session's own graph, its
  snapshot and its layout are not changed, and no read sees the stubs as members. The cost is one more layout per scene of such a
  session (not cached). Aggregation: parallel edges to stubs are drawn as the parallel edges they are; the aggregation of many
  stubs inside one outside container into one edge (ADR 0032 A1, `liftEdges`) is **not built**, and neither are quality gates
  against the lifted edges (open).
- **Tests.** `open_end_levels::` (`crates/runtime/tests/open_end_levels.rs`): import to scene at each level with a cycle, a self-loop,
  parallel edges, an edge to a missing id and one without a target, in a container and not; direction; default bytes; refusal of
  `true`; the stubs of a scope at each level, their hierarchy and their edges; the loaded stub that becomes a member; replica and
  stateless scene; `packages/viewer/open-ends.test.mjs` (greyed stub); native = WASM = Node module: the line `open end levels`
  of `tools/platform-parity.mjs`.

### Step 4 as built (#448, provisional)

- **Operation `expandScope`** (a session operation: `EngineSession::run*`, so also `shared_sessions` and the WASM session handles; the
  stateless `dispatch` answers `{ok: false, error: "session"}`; on a session that is not on a scope it is an error). Request:
  `{op: "expandScope", at?, hops?, moreHops?, direction?, edgeTypes?, blocks?, round?, maxDemand?, layout?, scene?, expectedRevision?,
  expectedLayoutVersion?, storeRevision?}`.
  - **What grows.** `at` names the nodes to expand from (members, stubs, or any id the store has; default: the frontier, the stubs that end a
    boundary edge) and `hops` how far (default 0: the nodes of `at` themselves join; `n`: their `n`-hop neighbourhood joins, through members
    too), with the request's own `direction` (default both) and `edgeTypes`. `moreHops: k` is `k` more hops from the declared anchors with
    the declared direction and edge kinds (`at` and `hops` are then not given). The new members are the union; **expanding the frontier of
    a neighbourhood scope of `h` hops by 0 hops is the neighbourhood of `h + 1` hops**, and `moreHops: k` the one of `h + k` (both tested).
    More than 16 hops, an unknown id (`unknownAnchor`) or a malformed request is refused (`scope`, `unknownAnchor`).
  - **Demand.** The session already holds the complete adjacency of every member (internal edges in the graph, every edge across the cut in
    `boundary`), so the demand names **only the nodes that are not members yet** (`{on: "adjacency", ids, direction: "both"}`, one round per
    depth) and the host repeats the request with all blocks and `round`, capped by the host as in step 1 (`demandTooLarge` over `maxDemand`).
    Blocks are certified as in step 1; in addition a block that states the adjacency of a member must equal the session's, a boundary edge
    whose far end joins must be carried in full and identically by that member's block, and an edge a block holds to a member that the session
    does not hold is refused (`blockMismatch`: the store changed under one revision).
  - **Mixed revisions.** The session reads one store revision. A block of another revision, blocks of two revisions in one request, or a
    request with `revision` or `storeRevision` other than the session's is refused as `stale` (the answer carries `storeRevision`); a newer
    store revision is never applied silently, the session stays as it was, and the host opens the scope again at the new revision. Every
    refusal and every demand leaves the session unchanged (tested against `export`).
  - **Merge.** The accepted expansion joins the new members through the **patch path** under the session's own revision and layout version
    (the request may state `expectedRevision` and `expectedLayoutVersion`): new nodes and edges, and `changeNodes` for members whose true
    parent was a stub and is a member now (their `reparented` entry goes). The drawing keeps its state (collapse, filter, options), the
    revision and layout version advance by one change, and the patch's own validity gates apply. With `layout: "fresh"` the sorted union
    is imported instead (the import of `openScope` of the larger scope). **What `layout: "fresh"` keeps and resets:** kept are the
    scope (the new one, with `expansions`) and the session's mode settings; the import moves the revision as any import does; reset are the view state and options other than the request's (`options`, `scene`, `nextMark`),
    the content and its loaded marks (tracking ends, as after any `import`), the kept snapshots (`keep`/`recall`) and the change log.
    The patch path resets none of these: the view state, kept snapshots and content stay, and the content marks follow the patch
    (the new members count as not loaded, as after an ordinary `patch`: `structure_changed`).
    **Change log.** The expansion is not a logged change group, but a replica that follows `changesSince` is told to resync: both
    paths clear the log (the sequence goes on by one, so a replica at the old head is behind the cleared point and gets
    `{resync: true}`, never "no changes"; with `layout: "fresh"` this is the import's own clear). The replica then takes `export`
    (or expands through its own backend). An expansion that reaches nothing new does not touch the log. A refused or demanding
    expansion changes nothing. The `overview`'s result cache is dropped as for any change of the graph (`moves_revision`).
  - **Recomputed.** `stubs`, `boundary` (an entry whose far end joined is an ordinary edge now: it is no longer a boundary entry and is in
    the graph), `boundaryCounts`, `reparented` and `completeness`; the answer carries them with `expanded`, `added: {nodes, edges}`, `scope`,
    `scopeKey`, `storeRevision`, `rounds`, and the patch's `revision`, `layoutVersion` and `scene`. The declared `scope` and `scopeKey` do
    **not** move (section 1); the session records `expansions: [{at, hops, direction?, edgeTypes?}]` in `partial` (and in the snapshot,
    omitted when empty). An expansion that reaches nothing new answers `expanded: false` and changes nothing, not even the revision.
  - **Completeness and open ends** follow: `completeness` of the reads is computed from the new stubs and boundary, and the scene's `openEnds`
    are drawn from the new boundary (the sum of their counts equals the boundary list).
  - **Snapshots.** `export` and `load` carry the expanded scope (`partial.expansions`); a restored replica equals the session and can expand
    again. A scope never expanded exports byte-identically to step 3. `PartialScope` has the new optional `expansions` (contracts regenerated).
- **What is guaranteed.** After an expansion the session answers as one opened directly on the larger scope: the same members and edges
  (the exported graph), `stubs`, `boundary`, `boundaryCounts`, `reparented`, `completeness`, and every read (`details`, `find`,
  `neighbourhood`, `trace`, `query`) equal. **Layout:** with `layout: "fresh"` the scene and the whole export graph equal the larger scope
  opened at once, byte for byte; through the patch path (the default) the scene has the same nodes and routes and passes the patch path's
  validity gates, but positions and route lengths are the patch path's, not those of a fresh layout (tests compare ids and conflicts there,
  not coordinates). Nothing stronger is claimed.
- **Writes stay refused** (`patch`, `change`, `diff`, `payload`, `queryWrite`, `batch`, `add`, `release` of `content`) on a scope session,
  also after an expansion. Reason: a write must reach the store, and its boundary (counts, far ends, store revision) can only be kept
  consistent by the store's own write path, which is the adapter of step 7. Allowing a local write now would make the session's cut
  disagree with the store at the next revision. The expansion's own merge is the only writer: it calls the patch path directly (not the refused operation), so no flag is needed.
- **Not in step 4:** other scope kinds (step 5), eviction (step 6), a store adapter and its transport (step 7), a typed npm method (reached
  through the generic request path), the playground UI, an expansion as a logged change group (it clears the log instead), an expansion that keeps the view options under
  `layout: "fresh"`, a cap on rounds in the core (the host's).
- **Tests.** `scope_expand::` in `crates/runtime/tests/scope_expand.rs`: expand = open at once (six scope pairs, patch and fresh layout,
  cycles, self-loops and parallel edges across the old cut, a container that was a stub, reads equal), the demand names only what is new,
  mixed revisions and torn blocks refused with the session unchanged, text path and value path give the same answers and export, interior
  edges, completeness, open ends and refused writes, export and load round trip, stateless and full-session refusals. Native = WASM: the
  line `scope expansion` of `tools/platform-parity.mjs` (built with `--features query`). Default fingerprints of
  `fingerprints-20261210-default-0.15.0.jsonl` identical on all 15 views (release `bench`, threads 1 and 4).
- **API status:** provisional.

### Step 5a as built (#448, provisional): the `subtree` scope

Step 5 is split. 5a is the containment scope `subtree`; `labels` and `query` through `loadScope` (the store evaluates) stay open, and so do the
SHA-256 digest of section 1 (the `scopeKey` is still the canonical text) and the diff-based refresh.

- **Scope.** `{kind: "subtree", root, depth?}`: the root, all its descendants, or down to `depth` levels below the root (`depth: 0` is the root
  alone; `null` is no depth). Canonical form: sorted keys, `depth` left out when absent, e.g. `{"depth":1,"kind":"subtree","root":"app"}`.
  `depth` is capped at `MAX_DEPTH` = 65,536 since step 6 (#573; a deep tree takes one round per level; the host caps rounds, as in step 1). An unknown root is `unknownAnchor`.
- **What the answer holds.** The same answer as for a neighbourhood scope: `graph` (members and the edges among them), `stubs`, `boundary`,
  `boundaryCounts`, `reparented`, `completeness`, `scope`, `scopeKey`, `rounds`. The members' adjacency is complete: an edge with one member end
  is a boundary entry and its far end a stub (`boundary`). The ancestor chain of the root (and of every stub) is stubs of reason `ancestor`; the
  root's true parent is in `reparented`. **New stub reason `child`:** when `depth` cuts the tree, the children of members that are not members
  are stubs of reason `child`, so the cut is never silent (`completeness.complete` is false) and an expansion has somewhere to start. The reasons of a
  stub are a set (`boundary`, `ancestor`, `child`).
- **Block contract (additive, optional).** The demand of a subtree names the ids of one level and carries `children: true`:
  `{on: "adjacency", ids, direction: "both", children: true}`. A block answers it with two new optional fields: `childCounts: {id: n}` (the
  host's count of the containment children of each existing id) and `children: {id: [child ids]}`, and carries the identity of every child in
  `nodes`. Children are certified like edges and a host cannot drop one silently: the engine refuses (`blockMismatch`, nothing applied) a count
  that differs from the list, duplicates, a child that is not a node of the block with that id as parent, a node of the block (or of any block of the
  request) whose parent has certified children without listing it, children listed without a count, a count for an id that is not an existing
  id of the block, and two blocks that disagree on the children of an id. **Limit, as for edges:** a host that drops a child *consistently* (list,
  count and the child's node, the child appearing in no other block) cannot be told from a store that has no such child; the guard is the
  cross-check and the single revision, not the host's honesty. Old blocks stay valid: a block without `childCounts` is read as before for
  neighbourhood scopes, and for a subtree it leaves the children uncertified, so the demand repeats with `children: true` (a host that ignores
  the flag is looped by the host's own round cap). `referenceBlocks` answers `children: true` demands with the new fields and the children in
  `nodes`; without the flag its blocks are byte-identical to step 1's.
- **Protocol.** One level of containment per round (`depth + 1` rounds, or height + 1 without a depth); the engine demands the blocks for the nodes
  of a level it has learned of, and the level below is the certified children. The core keeps nothing between rounds.
- **Expansion.** `expandScope` on a subtree session grows by containment: `at` (ids, members or not; default: the stubs of reason `child`) with `depth` levels
  below each (default 0: the nodes themselves), or `moreDepth: k` (k more levels below the declared root, `at: [root]`, a refusal when the scope has no
  depth). Expanding the child stubs by 0 levels is the subtree of `depth + 1`, and `moreDepth: k` that of `depth + k` (tested against opening at once, with
  `layout: "fresh"` scene byte for byte). `hops`, `moreHops`, `direction` and `edgeTypes` are refused on a subtree scope (`error: "scope"`), `depth` and
  `moreDepth` on a neighbourhood scope: nothing is guessed. `at` may name a far end or an ancestor stub: it joins with its children as `child` stubs
  (so the invariant holds that every member's children are members or `child` stubs, and the session knows them without asking again; the demand names only
  nodes that are not members yet, and carries `children: true`). The merge is the step-4 path (patch, or fresh union); the record in `partial.expansions` is
  `{at, depth}` for a subtree. Staleness, `blockMismatch` for a block that contradicts the session, unchanged sessions on refusal, the log clearing and the
  write refusal are as in step 4.
- **Everything else is as for a neighbourhood scope:** completeness on the reads, open ends, `export`/`load` (the scope kind is in the snapshot's
  `scope`; no new field of `PartialScope`, so the contracts are unchanged), staleness by `storeRevision`, write refusal.
- **Area / named part: not built.** A part named by a kind or label filter on containers does not map onto `subtree`: it is a selection of nodes by
  property, not a containment closure, and its members need not be connected by parentage. It belongs to the `labels` scope of step 5b, which the store
  evaluates; making it a filter of `subtree` would make the scope key depend on a predicate language the core does not have.
- **Tests.** `scope_subtree::` in `crates/runtime/tests/scope_subtree.rs`: members, internal edges, boundary and stubs equal an independent evaluator over the
  whole graph for ten (root, depth) pairs (cycles, a self-loop, parallel edges, an unresolved and a target-less edge across the border); the scene equals an
  ordinary import of the same members; depth cuts and the ancestor chain as stubs; the canonical key; the demand and old blocks; four ways a host can drop
  or invent a child and one on an expansion, each refused with the session unchanged; stale blocks; expanding equals opening at once (eight pairs, patch and
  fresh); expansion at an ancestor and at a far end; refused parameters; text path = value path; block order and padding; completeness, open ends, export and
  load, write refusal; a 30-level chain. Native = WASM = Node module: the line `scope subtree` of `tools/platform-parity.mjs`. Default fingerprints
  identical (see the run recorded in the PR).
- **API status:** provisional.

### Step 5b as built (#587, provisional): the `labels` scope

- **Scope.** `{kind: "labels", kinds: [..], anchors?: [..], hops?}`. Without anchors the members are every node whose kind is in `kinds`. With
  anchors they are the nodes of those kinds within `hops` edges (either direction, any edge type; `hops` defaults to 1, at most `MAX_HOPS`) of an
  anchor. `hops` without anchors, an empty `kinds` or `anchors`, and any other key (no direction or edge types) are refused (`error: "scope"`).
  Canonical form: sorted keys, sorted and deduplicated `kinds` and `anchors`, `hops` written whenever there are anchors, e.g.
  `{"anchors":["m1"],"hops":1,"kind":"labels","kinds":["module"]}`.
- **Decision: a path runs over nodes of the kinds only.** An intermediate node of another kind is not crossed: the scope is the subgraph of the
  kinds around the anchors, so a signal two hops from a module through a hardware node is not within two hops (the host asks for the other
  kind with `moreKinds` and gets the larger scope). An anchor is the start whatever its kind; it is a member only if it is of the kinds (an anchor
  of another kind has the members next to it as members and is a stub). Why: the engine then needs the adjacency of members only (plus the anchors),
  and the declared scope can be read again from the session's own members and boundary after a `load` (eviction pins it); crossing other kinds would
  make the declared members depend on nodes the session does not hold.
- **Members and the rest** are as for the other kinds: the members' adjacency is complete; an edge with one member end is a boundary entry and its
  far end a stub (`boundary`); the containment ancestors of members are stubs of reason `ancestor` (a member whose parent is no member is in
  `reparented`). There is no `child` stub: a labels scope cuts no containment. Zero members is a valid, complete, empty scope.
- **Block contract (additive, optional).** A new demand, `{on: "kind", kinds: [..], limit, after?: {kind: id}}`, and a new block, `{on: "kind", kinds,
  revision, complete: true, nodes, kindCounts: {kind: n}, byKind: {kind: [ids]}, more?: [kinds]}`. `kindCounts` is the host's count of all the
  nodes of a kind; `byKind` lists them ascending by id (after the cursor `after`, at most `limit` per kind); `nodes` carries the listed nodes and
  their ancestors. The order of a list and the cursor `after` are the **byte order** of the ids (UTF-8, as `str` compares in Rust; not a locale collation: a host that
  sorts or pages by a collation breaks the cursor). A list that is a page is named in `more` and must advance: it lists at least one id the blocks do not hold
  yet (a repeated page, or one that ignored `after`, is `blockMismatch` instead of being demanded for ever); the demand after it carries `after[kind]` = the last id
  collected and `limit` = `maxDemand`, so no demand names or loads more than `maxDemand` ids. Certified like edges and children, each case
  `blockMismatch` with nothing applied: a count that differs from the lists at the end of the kind (above or below), a node listed twice, listed
  under a kind it is not of or missing from the block, a node of a certified kind that any block of the request (or, on an expansion, the session:
  a member or a stub) holds and the list lacks, two blocks that disagree on a count, a kind block that carries edges, counts or children, a
  `kindCounts` or `byKind` for a kind the block does not answer, a page with more to come that lists nothing new. Limit, as for edges and children: a host
  that drops a node *consistently* (list, count, and the node appearing in no other block) cannot be told from a store without it. An anchored labels
  scope asks for the adjacency of the anchors, then of the members it reaches, and needs no list of a kind (a reached node carries its kind). The
  adjacency of the members of a labels scope is demanded `maxDemand` ids a round (never `demandTooLarge`: the volume of a kind is not known before it
  is listed), so a large kind takes several rounds and the host's round cap bounds them. Old blocks stay valid and `referenceBlocks` answers an adjacency
  demand with the same bytes as before; it answers the kind demand (`kinds`, `after`, `limit`).
- **Expansion.** `expandScope` on a labels scope grows by `at` with `hops` (and `direction`, `edgeTypes`) as for a neighbourhood (any kind joins; default
  `at`: the `boundary` stubs), by `moreKinds: [..]`, or both (the union). `moreKinds` without anchors adds every node of the new kinds (a kind the scope
  declares is left out; nothing new is `expanded: false`); with anchors it is the scope opened with the kinds added: the declared `kinds`, the kinds
  of the earlier expansions (`partial.expansions[*].moreKinds`) and this request's `moreKinds`, the same anchors and hops. So expanding by `A` and then by
  `B` equals opening `kinds + A + B` at once, also for a node reachable only through `A` nodes, and after an export and a load (the record carries
  `moreKinds`). This holds while nothing was evicted in between: an evicted `A` node is a stub, and the later traversal reads it from the blocks, but
  `A` is not re-added unless it is expanded again. Each round of an anchored `moreKinds` traverses the reached part again from the anchors (the session
  keeps nothing between rounds), so a large kind costs its adjacency demand once per hop level and per expansion; this is not measured. `hops`, `direction` and `edgeTypes` need `at` when `moreKinds` is given. `depth`, `moreDepth` and `moreHops` are refused on a labels
  scope, and `moreKinds` on a neighbourhood or subtree scope (`error: "scope"`). The scope key does not move; `partial.expansions` records `{at, hops?,
  moreKinds?}` (`at` is `[]` for kinds alone). Staleness, `blockMismatch`, the unchanged session on refusal, the patch and fresh merge, the cleared
  log and the write refusal are as in step 4.
- **Eviction (step 6) works on labels scopes.** Pinned is the declared scope: the members of the declared kinds (anchored: those within the hops, read
  again from the members, their edges and the boundary entries that name a non-member anchor), so `moreKinds` members and members from `at` are evictable.
  The distance for the order is measured from the declared members. `budget`, `evictScope` `keep` and `drop` and the refusals are unchanged; an evicted
  part expanded again gives the same state.
- **`partial` record.** No new field of `PartialScope`; the expansion records may carry `moreKinds`. `check_partial_shape` and `validate_partial` refuse a
  `moreKinds` that is not a non-empty array of strings, a `moreKinds` in the record of a scope that is not a labels scope, a `labels` scope that does not
  parse, and, for a labels scope without anchors, a stub of one of its kinds (all of them are members). `export` and `load` round-trip; a damaged
  record is refused on both paths.
- **Not built:** `moreHops` for a labels scope, crossing other kinds, a typed npm method, a playground control, `query` scopes.
- **Tests.** `scope_labels::` in `crates/runtime/tests/scope_labels.rs`: members, edges, boundary, stubs, `reparented` and completeness equal an independent
  evaluator for nineteen (kinds, anchors, hops) combinations (cycle, self-loops, parallel edges, an unresolved and a target-less edge across the border; the
  scene equals an ordinary import); the canonical key and refused scopes; the demand, the block and old blocks; paging within `maxDemand`; thirteen ways a host
  can tamper with the kind blocks and two on an expansion, each `blockMismatch` with the session unchanged; stale blocks; expanding by kinds equals opening
  the larger scope (patch and fresh, scene byte for byte with fresh), also in two to four steps and after an export and a load; a repeated page and an adjacency
  block without `ids` are refused; expanding at nodes equals the evaluator; refused parameters; eviction (evict then
  expand again, pinned declared members, a node budget making room, refusals); text path = value path, block order and padding; export, load and damaged records;
  completeness, open ends and refused writes. Native = WASM = Node module: the line `scope labels` of `tools/platform-parity.mjs`. Default fingerprints identical
  (no default path changed).
- **API status:** provisional.

### Step 6 as built (#448, provisional): a memory budget and eviction

- **The budget.** `openScope` with `open: true` takes `budget: {nodes?, bytes?}` (whole numbers of at least 1, at least one of the two, no other key;
  anything else is refused when read, and `load` refuses a damaged one). It is carried in `partial.budget` (omitted when absent, so a scope without one
  exports as before) and answered with `budget` and `scopeSize: {nodes, bytes}` on `openScope`, `expandScope` and `evictScope`. A scope whose own members
  are over the budget is refused at the opening (`error: "budget"`), because the declared scope is what a session never holds less than (section 6). The
  stateless `openScope` ignores `budget`, as it ignores `open`.
- **What `bytes` counts.** A portable model, not the heap: a fixed cost per node (112) and edge (96) plus the lengths of their strings, and the length of
  the JSON text of the stubs, the boundary and `reparented`. The heap estimate of `memory` depends on the build's pointer width (it is per target by
  design, ADR 0023), and which members an eviction takes must be the same on every platform (native = WASM), so the unit of the budget is the model. It is
  not a measurement and no claim is made about the heap. A host that budgets the process uses `memory` and `estimate` (ADR 0031) as before.
- **When an expansion would go over.** The accepted expansion (after the demand rounds, before anything is applied) is measured; when the result is over the
  budget the session evicts members back to stubs **in the same change** (one patch, one revision, one cleared log), or refuses.
  - **Pinned** (never evicted): the declared scope (computed from the members and the scope, so it is the same after a `load`: the neighbourhood's
    reach from the anchors, or the subtree down to its depth), the members the request names in `keep`, the members the expansion itself brings and its `at`
    (an expansion is never undone by the eviction that serves it), and the member ancestors of all of these (what is on screen keeps its containers, section
    6). Ids of `keep` that are not members after the expansion are ignored.
  - **Order.** The other members, farthest first: distance is the number of hops over the members' edges and containment links (both ways) from the
    anchors (or the subtree root), the `at` of the request and `keep`; a member no path reaches is the farthest; ties by id. The shortest prefix of that
    list that fits is evicted (bisection over the prefix, the whole list first). For a node budget that is exactly `members - budget`. Bytes are not
    monotone in the number evicted (an evicted member's edges become boundary entries, which cost more than the edge did), so the prefix found always fits
    and is the shortest when sizes do fall with it; either way it is a function of the state and the request. The ADR's least-recently-used order is not
    built: the engine does not know what a host read, and "far from the anchors and the points of the expansion" is deterministic and testable; the host
    pins what it uses with `keep`.
  - **Refusal.** When even the pinned part does not fit, the request is refused and nothing is applied: `{ok: false, error: "budget", message, budget,
    pinned: {members, nodes, bytes}, wanted: {nodes, bytes}}` (`pinned` is the size of the session with everything evictable gone, `wanted` the size of the
    expansion without eviction). A request that fits answers as before, plus `evicted` (the ids, sorted) when members went, and `scopeSize`; `added` counts
    what joined.
- **The state after an eviction is a function of the members that stay.** The edges among them stay in the graph; an edge to an evicted member is a
  boundary entry of the member that stays (the evicted node a stub with reason `boundary`); an edge between two evicted members is gone; boundary entries
  of evicted members are gone; a subtree scope's `child` stubs and the `ancestor` chain are recomputed; members whose parent left stay on top and are named
  in `reparented`. So a session that evicted a part and expanded it again holds exactly what one that never evicted it holds (members, edges, stubs,
  boundary, counts, `reparented`, completeness; the scene byte for byte with `layout: "fresh"`), and evicting what an expansion added gives the state of
  the smaller scope opened at once (tested against an independent evaluator over every subset of a chain and of a tree). An evicted node that is neither
  a far end of the boundary, a cut child, nor an ancestor is no stub: it is only known to the store, and the demand of an expansion names it like any
  other non-member.
- **The merge is the patch path in reverse.** `removeNodes` for the evicted (after `changeNodes` that put a member whose parent leaves on top), the
  expansion's additions in the same patch, under `expectedRevision` and `expectedLayoutVersion`; with `layout: "fresh"` the sorted union is imported. As
  for an expansion: `structure_changed` (content marks), the change log cleared (a replica's `changesSince` answers `resync`), `moves_revision` (the
  overview's cache), the batch refusal, and the writes stay refused. The edges that leave with a member are removed with it.
- **`partial.evictions`** records each eviction `{ids, reason}` (`reason`: `"budget"` or `"explicit"`), in order, beside `expansions` (omitted when
  empty); `check_partial_shape` and `validate_partial` refuse a damaged `budget` or `evictions` on both `load` paths. The records grow with the session (as
  `expansions` do); compaction is not built. `PartialScope` has the two new optional fields (contracts regenerated).
- **`evictScope`** (a session operation, so also in the three deployment modes through `dispatch`; the stateless operation answers `error: "session"`):
  `{keep: [ids]}` evicts every member that is not in the declared scope, in `keep` or the container of one of those; `{drop: [ids]}` evicts exactly
  those members, refusing (`pinned`, with the ids, nothing applied) a member of the declared scope; unlike `keep`, `drop` does not protect the containers of declared members: dropping one leaves its children on top, named in `reparented` (a valid state, the host asked for it). Exactly one of the two. Ids that are no members are left
  out and listed as `absent`. With `layout`, `scene`, `expectedRevision`, `expectedLayoutVersion` and `storeRevision` as `expandScope`. Nothing to evict
  answers `{changed: false, evicted: []}` and changes nothing; it does not check `expectedRevision` or `expectedLayoutVersion` (nothing is applied, so the
  answer confirms no revision). The answer carries the recomputed `stubs`, `boundary`, `boundaryCounts`, `reparented`,
  `completeness` and the patch's `revision`, `layoutVersion` and `scene`. `expandScope` takes `keep` too.
- **Cost.** An eviction builds the new state in one pass over the members, their edges and the scope's stubs and boundary (`O(members + edges + stubs +
  boundary)`); a bytes budget repeats it `O(log members)` times per over-budget expansion (a budget in nodes does not: step 6a). Measured in step 6a.
- **#573 follow-ups, in this step.** `depth` and `moreDepth` are read as `u64` and refused above `MAX_DEPTH` (65,536; `depth` left out is still no
  limit), so that native and wasm32 answer alike. The certification of children groups a block's nodes by parent once. **Block volume:** every round of
  a subtree resends and parses all blocks again, so the total cost over a tree of height h is O(h^2) in block volume (the host's round cap bounds it);
  a host that answers a demand with more than was asked (the whole subtree, which the protocol allows) flattens it. Tests added for blocks that disagree on
  a node's children, a child that is also `missing`, a child another block carries that its parent does not list, and a parent cycle inside a subtree.
- **Not in step 6:** least-recently-used eviction (the engine cannot know reads), a budget on the heap, a budget per process (ADR 0031), compaction of
  `evictions`, a typed npm method (`expandScope` has none either; the generic request path reaches both), a playground control.
- **Tests.** `scope_evict::` in `crates/runtime/tests/scope_evict.rs`: evict then expand again equals never evicted (five scope pairs, patch and fresh,
  reads and scene), `keep`, every subset of a chain and of a tree against the independent evaluator, a subtree session, the budget in nodes (farthest first,
  `keep`, ties by id), pinned members under any sequence, refusals with sizes and nothing applied, a bytes budget, determinism (twice, text path, shuffled
  and padded blocks), export and load with budget and evictions (and damaged ones refused on both paths), the request's errors, the change log,
  refused writes, open ends. `scope_subtree::` has the #573 tests. Native = WASM = Node module: the line `scope evict` of `tools/platform-parity.mjs`.
- **API status:** provisional.

### Step 6a as built (#599, provisional): eviction and budgeted expansion cost

No protocol change; answers are byte for byte those of step 6 (the `scope_evict` tests and the other `scope_` tests, and a digest check of the
stubs, boundary, `evictions`, `reparented` and sizes of ten evictions and budgeted expansions on a synthetic session of 9,500 members, against the code before). What changed is the work.

- **Profile.** With phase timings inside the operation (temporary `eprintln!`, not kept) and instructions retired
  (`benchmarks/results/scope-budget-speed-20261212.md`): the inference of #586 was right. An expansion that makes room spent about 70 % of its time
  in the bisection of the prefix to evict: `derive` (the whole session's state, with its stubs, boundary and `reparented`, rebuilt as JSON) was run
  once for the whole candidate list and about `log2(candidates)` times more, each time rebuilding the lookups by id and cloning the scope's lists. The
  rest was one more derivation, the patch path (layout of the changed session) and the demand rounds. `evictScope` of thousands of members was the
  same derivation once, with the scope record cloned about four times.
- **Budget in nodes.** The members that stay are the members less the prefix, so the shortest prefix that fits is `members - budget` and no
  derivation is needed to find it (the whole-list derivation is made only to word a refusal). This is the same prefix the bisection found.
  Consequence: a node-only budget no longer runs the full derivation before success, so a derive error that only that derivation would raise
  (an inconsistency in the session's lists) surfaces only on a refusal or when the result is merged, not before the success is decided.
- **Budget in bytes.** Still a bisection, because the bytes are not monotone in the prefix (step 6), but over one index of the session (the lookups
  by id, the true parents, the children of a subtree scope) built once and shared by all the prefixes.
- **One copy of the scope's lists.** The scope record is built once and moved into the session (it was cloned for the change, for the derivation, for
  the new state and for the session). The boundary entries of members that stay are cloned once, not twice; a record is cloned without its three
  lists where the new lists replace them; an eviction alone borrows the session's members and edges instead of copying them.
- **Not proportional to the change yet.** An expansion or an eviction still reads the whole session once (`O(members + edges + stubs +
  boundary)`): the answer carries the full `stubs` and `boundary`, so any version of this is at least that large, and the patch path lays out the
  changed session. A session kept to a budget is bounded by it; an `evictScope` of a very large session is dominated by the patch path (the removal
  and layout of the members that go), which this step does not touch. The per-member byte figures and the pinned set are not kept between requests:
  they would have to be maintained by every writer of the scope (`expandScope`, `evictScope`, `load`) and the profile does not show them as the cost.

### Step 6b as built (#584, provisional): paged expansion at hubs

A hub has few neighbours that matter to one screen and thousands that do not (measured: degrees up to 2,600; expanding the neighbours of one hub in
one step takes 1.6 s). `expandScope` takes three more fields, all optional; a request without them is read and answered exactly as before.

- **`limit: n`** (a whole number of at least 1) pages the first hop: the expansion brings at most `n` new members, the neighbours of `at` taken
  by **edge id** (the order of the ids as bytes). It needs `hops: 1` (a page of a deeper traversal has no meaning) and `at`; it does not apply to
  `moreHops`, to the `moreKinds` of a labels scope alone, or to a subtree scope (refused, `scope`).
- **`after: cursor`** continues a page: only edges whose id is greater than the cursor are taken. The cursor is the `page.next` of the page before
  (the id of the last edge it consumed); it needs `limit`. **The cursor is good for one store revision.** Edges inserted below the cursor between
  two pages would be skipped silently and removed ones go unnoticed, and `scopeKey` cannot guard (it changes with every page). So every page
  carries `page.storeRevision` (the store revision the session reads) and a request with `after` must send it back as `storeRevision` (or
  `revision`): another revision is refused as `stale` (with the session's `storeRevision`), a request with `after` and no revision is refused
  as `scope`; either way nothing changes (tested by changing the revision between pages). The host that sees the store move opens the scope
  again at the new revision and starts the pages over. `direction` and `edgeTypes` are the request's own, so each direction and each type has its
  own sequence of pages: a host that pages `out`/`calls` and then `in`/`owns` gets two sequences, each with its own cursor, and together the whole
  neighbourhood. A neighbour reached by several edges is brought by the first of them (by id); the edges after it find it a member.
- **`maxNew: n`** caps the step. When the first hop would bring more than `n` new members (after the page, when there is one) the request is refused
  and nothing is applied: `{ok: false, error: "expansionTooLarge", message, wanted, limit, boundaryCounts: [{node, direction, type, count}]}`
  (not `tooLarge`, which is the session byte cap of `crate::cap`: `{bytes, cap, held}`). `wanted` is the number of new members the step would
  bring, `limit` the request's `maxNew`; `maxNew` caps only the first hop (the message says so). `boundaryCounts` counts the **edges** of `at`
  that lead to a node that is no member, by node, direction (`out`, `in`) and edge type, sorted. The refusal is made as soon as the adjacency of
  `at` is known, which costs the one demand round for a hub that is still a stub and none for a member (a member's adjacency is held).
- **The page.** The answer carries `page: {limit, after?, next, remaining, unloaded}`: `next` is the cursor of the next page (`null` when there is
  none), `remaining` the number of new members beyond this page, and `unloaded` the edges of `at` that still lead to a node that is no member, by
  node, direction and type (the shape of the refusal's `boundaryCounts`). `unloaded` counts edges and `remaining` counts nodes on purpose: a
  neighbour reached by several edges is one node to bring but several edges that stay open ends until it is brought, and the host sizes its
  next page by nodes (`limit`) while it reads the boundary by edges. What is not loaded is not lost: the hub is a member and holds its whole
  adjacency, so the edges to the neighbours not yet brought are boundary entries (open ends, `boundaryCounts`, `completeness`, stubs) exactly as
  after any expansion; **completeness stays exact on every page**. A page that brings nothing answers `expanded: false` as any expansion does.
- **Pages join.** After the last page the session holds what `{at, hops: 1}` without a page holds: the same members and edges, the same stubs,
  boundary, counts and completeness (tested over 2,400 neighbours with parallel edges, a self-loop and an edge between two neighbours, with the hub
  a member and a stub, in pages of 500 and 700, with `direction: both`, and with unresolved and target-less edges at the hub, which are no
  neighbours). The order of the pages does not depend on the order of the blocks or of the lists in them
  (tested with every list reversed). A page is a function of the state and the request. `partial.expansions` records `limit` and `after` of a page
  (omitted otherwise, so an unpaged session exports as before).
- **Demand.** The demand after the first round names only the page's members, not the neighbourhood: the cost of a page follows its size.
- **Not in 6b:** a cap or a page for deeper hops, for subtree scopes (they page by depth already), a default cap per session, a page of the
  boundary entries in `openScope`, a typed npm method.
- **Tests.** `scope_page::` in `crates/runtime/tests/scope_page.rs`; the measurement is in `benchmarks/results/scope-budget-speed-20261212.md`.
- **API status:** provisional.

### Step 6c as built (#599, provisional): the patch path of an eviction

No protocol change and no change of any answer (the `scope_` tests; the default layout fingerprints are unchanged). After 6a, `evictScope` of 9,482
members still cost about 2,450 Minstr (`benchmarks/results/evict-patch-path-20261212.md`).

- **Profile.** The removal through the patch path is cheap (staging 2 %, the edge delta 1 %), and so are the answer's lists: the remaining state is
  small, so `stubs`, `boundary` and `reparented` are under 1 % of the time and the answer's shape needs no delta or count form. What was not
  proportional to the change was the layout of the few members that stay: `arqlet_layout::compute` with the previous drawing of 9,500 nodes took about
  half of the operation, and 0.5 ms without it. Two places read the whole previous drawing: `compute_counted_buses` copied the snapshot to expand
  bus lines (a no-op, and unused in one branch, for a drawing without a bus given as taps), and the layered construction (where the port spacing is above 0: `minPortSpacing` or, with `layeredConstruction`, at least `trackSpacing`, 6 by default) built the
  port demand of every node of the previous drawing, of which only the nodes of the new graph are read.
- **Change.** The previous snapshot is borrowed when no bus is given as taps (`bus_line::has_tap_buses`); the port demand is made for the nodes of
  the graph only (`port_demand_of`). Results are the same by construction.
- **Measured** (instructions retired, shared machine, release): `evictScope` of 9,482 members 2,445 and 2,333 to 1,206 and 1,189 Minstr (-50 %), of 2,991
  members 593 to 347 (-41 %); an expansion under a node budget is unchanged (a layout of 400 members). Wall time p50 228 to 129 ms and p95 417 to 195 ms
  at the quietest loads, not demonstrated on an idle machine.
- **Not done.** What remains (the profile: the derivation in `explicit` about a third, and the removal with the copy of the request and the drop of the
  replaced snapshot and scope record about a third, both proportional to the members that go; the small read of the previous drawing in the layout, about
  18 ms, is a residual listed separately).
  A deferred layout (`layoutMode`) would save only the layout of the members that stay (about 15 %) and was not built.

### Usability: npm methods and the playground (#448, provisional)

- **Typed session methods** (`@arqlet/engine-client`, `Session`, resident sessions only; hand-written `session.d.ts`): `openScope(scope, init)`
  (`open: true`; `init`: `blocks`, `round`, `revision` (the store revision the blocks are of), `maxDemand`, `options`, `layout`, `signal`),
  `expandScope(options, init)` (the request of step 4; the session adds `expectedRevision` and `expectedLayoutVersion`), and the two loops
  `openScopeWith(scope, loadBlocks, init)` and `expandScopeWith(options, loadBlocks, init)`. `loadBlocks(demand, {round, revision})` answers a
  list of blocks or the answer of `referenceBlocks`; the loop repeats the request with all blocks so far and the demand's `round`, at most
  `maxRounds` times (default 20; beyond it `{ok: false, error: 'demandRounds'}`), so the cap is the host's, as the core leaves it. A
  failing `loadBlocks` answer is returned as `{ok: false, error}`; the session stays unchanged on every demand and refusal. The result
  carries `snapshot` (the state) and `scope`, `scopeKey`, `storeRevision`, `completeness`, `stubs`, `boundary`, `boundaryCounts`,
  `reparented`, `rounds`, and for an expansion `expanded` and `added`. The reads' `completeness` is typed on `ReadAnswer`; `Scene.openEnds`
  was already typed by the contracts. A session with recovery refuses to recover a scope (it is opened again from the host's blocks).
  `@arqlet/node` needs no change: its native sessions and its WASM fallback run the same methods (`packages/node/scope.test.mjs`).
- **Playground** (the Selection panel: hops, "open ends", Open scope, Expand, Whole graph; a badge on the canvas): the page plays the host and
  answers the demands with `referenceBlocks` from the graph it holds. The scope lives in a session of its own (the page's WASM engine in
  split and browser-only mode, a backend session in backend-only mode); after each step its exported snapshot (with `partial`) is the page's
  view, so the drawing, the open ends and the badge ("partial: N open ends", from `partial.boundary`) come from the engine. A press on an
  open end (`onOpenEnd` of the SVG viewer) expands there: at its stubs, or one hop at its node. The WebGL scene view does not draw open ends
  (see step 3). Edits of the page's other controls on a scope view are not a supported flow (a write belongs to the store, step 7).


### refreshScope as built (acceptance) (#585, provisional)

Status: the criteria below are written **before** the code (acceptance first, PR #611) and are the contract of `refreshScope`. The tests
`crates/runtime/tests/scope_refresh.rs` and the line "scope refresh" of `tools/platform-parity.mjs` encode them. A section "As built"
follows once the operation exists.

**What a host asks.** A scope session pins one store revision. When the store moved, the host sends
`{op: "refreshScope", storeRevision: R2, blocks?, round?, maxDemand?, layout?: "patch" | "fresh", options?, scene?, expectedRevision?,
expectedLayoutVersion?}` through `dispatch` (a session operation, so in all three deployment modes; the stateless operation answers
`error: "session"`, a session that is not on a scope is an error). `storeRevision` is the revision the blocks were read at, and it is
required. The engine demands the blocks of the declared scope again at R2 (the demand and resume protocol of section 4, a repeat and not
a continuation) and, when they are all there, compares the scope they give with what it holds.

**The oracle (outside the implementation).** For every criterion the expected answer is a **fresh session**: the same declared scope
opened with `openScope` (`open: true`, the same `options`) on the store graph at R2, fed by `referenceBlocks`. A refreshed session must
equal it in: the members (nodes with kind, label, parent, shape) and the edges among them, `stubs`, `boundary`, `boundaryCounts`,
`reparented`, `completeness`, `storeRevision`, `scope` and `scopeKey`, every read of a member (`neighbourhood`, `details`, `find`,
`trace`, `query`, with their `completeness`), and the exported `snapshot.partial`. With `layout: "fresh"` the **scene** is byte for byte
the fresh session's. The layout rule for the default `layout: "patch"`: the diff goes through the patch path under the session's own
rules (the drawing keeps its state; geometry may differ from a fresh layout; the same nodes and routes, no conflicts). A refusal changes
**no state**: the export before and after is the same text, the session revision and layout version are the same.

**Criteria.** Graph G1 is the chain-with-border graph of `scope_expand.rs` (a container, a cycle, a self-loop, parallel edges across the
border, an edge to an id the store lacks, an edge without a target). Each criterion changes the store from revision 7 to 8 and
refreshes a session opened at 7.

| # | Store change from 7 to 8 | Request | Expected answer |
|---|---|---|---|
| A1 | A member's label and kind change; an edge among members changes its kind; an edge among members is removed; a member (not an anchor) is removed with its edges; a new edge makes a node join the scope | `refreshScope {storeRevision: 8, blocks}` (after the demand rounds) | `ok`, `refreshed: true`, `changed: true`, `previousStoreRevision: 7`, `storeRevision: 8`; equals the fresh session (all of the oracle's list). `diff` counts what changed (nodes and edges added, removed, changed). The session revision moved by exactly one |
| A2 | Boundary only: a member gets a new edge to an outside node (a new stub), another loses its cut edge (the stub disappears), an edge to an id the store lacks is added (`unresolved`), a target-less edge appears or gets a target | as A1 | equals the fresh session in `stubs`, `boundary` (each cut edge once, logical direction kept), `boundaryCounts` and `completeness` (`complete` and `reason` recomputed); the scene's `openEnds` equal the fresh scene's with `layout: "fresh"`. `changed: true` although no member or internal edge changed |
| A3 | A change entirely outside the scope and not touching its boundary | as A1 | `ok`, `refreshed: true`, `changed: false`, `storeRevision: 8`; the graph, the session revision, the layout version and the scene are as before; the session now reads at 8 (a read with `storeRevision: 8` is answered, one with 7 is `stale`) |
| A4 | A `labels` scope: a node changes to a kind of the scope (joins), another leaves it (becomes a stub or boundary), the count of a kind changes | as A1, with the `kind` demand | equals the fresh session; the demand names the kinds again (a certified list per kind) |
| A5 | A `subtree` scope: a child is added under the root, one is removed, one moves to another parent (leaves the subtree) | as A1, with the `children` demand | equals the fresh session; `reparented` and stubs of the containment closure recomputed |
| A6 | The anchor (root) of the declared scope no longer exists at 8 | as A1 | refused `unknownAnchor`, no state change |
| B1 | Request without `storeRevision`, or with the revision the session holds | `{op: "refreshScope"}`; `{op: "refreshScope", storeRevision: 7}` | the first is refused (`error: "storeRevision"`); the second answers `ok`, `refreshed: false`, `changed: false`, applies nothing and ignores blocks |
| B2 | Blocks of another revision than `storeRevision` (a block read at 7 in a request for 8; blocks of two revisions) | refresh with those blocks | refused `stale`, the answer carries the session's `storeRevision`, no state change |
| B3 | A torn block: not `complete`, counts that do not match the edges, an id neither in `nodes` nor in `missing` | refresh with it | refused `blockMismatch` (the block is named); the old state stays, the session revision does not move |
| B4 | A request for a store revision after a refresh to 8 that names 7 | `storeRevision: 7` after the refresh | the read-side rule holds: reads of the session with `storeRevision: 7` are `stale`; a refresh with `storeRevision: 7` and blocks read at 7 is not guessed older: revisions are opaque, only equality is judged, so it is a refresh to 7 |
| C1 | The scope at 8 does not fit the session's `budget` (`nodes` or `bytes`) | refresh of a session opened with `budget` | refused `budget` with the sizes of the new declared scope (as `openScope` refuses), no state change; the budget stays |
| C2 | The demand of a round is over `maxDemand` | `maxDemand: 1` | refused `demandTooLarge` with `demandSize`, loads nothing, no state change |
| C3 | Expected state: `expectedRevision` or `expectedLayoutVersion` that is not the session's | refresh with either | refused `Stale edit revision`, no state change |
| D1 | The session has a layout pending (opened or edited with `layout: "defer"`) | refresh on the patch path; refresh with `layout: "fresh"` | the patch path leaves the layout pending as the patch operation does (the members and every read equal the fresh session's, the drawing is laid out once at the next read that needs it); `layout: "fresh"` replaces it by a laid out import whose scene equals the fresh session's |
| D2 | A batch is open | refresh | refused as `expandScope` is (`A batch is open`), no state change |
| G1 | The declared scope at 8 has more members than the view limit (10,000) | refresh of a session opened at 7 on a small scope | refused `viewLimit {wanted, atLeast, limit}` (the answer of `openScope` and `expandScope`: the member count is checked as it becomes known, before the demand for the next level), no state change; the session still reads at 7 |
| G2 | The declared scope at 8 has more members than the `nodes` of the session's budget | refresh of a session opened with `budget {nodes}` | refused `budget` (the keys of `openScope`'s early refusal, `atLeast`), before the demand for the next level, no state change |
| H1 | `layout: "defer"` | `refreshScope {storeRevision: 8, layout: "defer", blocks}` | accepted as `expandScope` accepts it: the patch path with the layout left pending (`layoutPending: true`, no `scene` in the answer, `session.layout_pending`); the members and every read equal the fresh session's, the first read that needs the drawing lays it out; an invalid `layout` is still refused. A difference that cannot be said as a patch imports the new members with the layout deferred |
| H2 | A refresh on the patch path (default) | the answer's scene | the patch-path scene is valid on its own: every edge of the session has a route, the route's ends lie on the borders of its nodes, no route crosses a node it does not belong to, and logical direction is kept (not only the same nodes and edges as the fresh session) |
| H3 | A difference that cannot be said as a patch (`!diff.expressible()`) | refresh of such a store change | applied by the import of the new members; the answer equals the fresh session's (scene included), the log is cleared, `released` and `diff` are as for a patch |
| H4 | The import of a fresh refresh is refused midway (an option the import refuses) | `layout: "fresh"` with an invalid `options` | the request is refused and the session is as before: export before and after the same text, the scope record included |
| H5 | `released` | a refresh after which members are no longer members | `released` lists every id that was a member and is not (removed by the store or dropped from an expanded scope), whether or not the session was expanded or evicted; it is absent when none went |
| H6 | The scope record changes and nothing else (open ends only) | refresh; the session published to readers | readers see the new record: `publish_key` names `partial.store_revision`, so the change does not depend on the cleared log's sequence |
| H7 | `refreshScopeWith(storeRevision, options, loadBlocks, init)` with `init.revision` | the store revision is the first argument; `init.revision` never overrides it |
| E1 | Export a session opened at 7, **load** it into a new session, refresh the replica to 8 | `export`, `load`, `refreshScope` | the replica refreshes as the original does (same answer text without the scene); `export` after the refresh equals the fresh session's export in `partial`; that export loads again and refreshes again |
| E2 | A session that was **expanded** and had members **evicted** before the store moved | refresh | the session is the declared scope at 8: the expansions and evictions are forgotten (`partial.expansions` and `partial.evictions` are empty), the members beyond the declared scope go (`released` names those that were members), and the session equals a fresh session on the declared scope. The host expands again if it wants more |
| E3 | After a refresh that changed something: the change log | `changesSince` with the sequence from before | `resync: true` (the log is cleared), as after an expansion; after `changed: false` the log is left alone |
| F1 | A cycle, a self-loop on a member, and parallel edges are added or removed across the border and among members | as A1 | equals the fresh session; each cut edge once in `boundary`, the self-loop internal |
| F2 | An edge that was unresolved (names a missing id) now resolves because the id was created, and the reverse (a node is deleted, its edges become unresolved) | as A1 | the edge moves between `boundary` (`end: unresolved`), `boundary` (`end: stub`) and `graph.edges` exactly as the fresh session has it; an unresolved edge is never an edge of the session |
| F3 | A target-less edge at a member, and a member removed that had one | as A1 | `end: noTarget` entries as in the fresh session |

**Also required.** The answer of every case above is the same text natively, in the WASM engine and through the Node adapter (the line
"scope refresh" of `tools/platform-parity.mjs`). Default answers and snapshots without a scope are unchanged (the operation is new and a
request without a scope session is an error). `expandScope` after a refresh works on the new revision (a block read at 7 is `stale`).

#### refreshScope: as built

Built as the criteria say, with these decisions and corrections (the acceptance tests are `crates/runtime/tests/scope_refresh.rs`, the parity line
"scope refresh"; code: `crates/runtime/src/scope/refresh.rs` for the pure resolution, `EngineSession::refresh_scope`):

- **Resolution.** The declared scope (`partial.scope`, canonical) is resolved again by the same traversal and the same demand as `openScope`, from the
  blocks of the request read at `storeRevision`. The first round names the anchors (or the kinds, or the root), the next rounds the members the new
  revision reaches, so a node that joined is found and one that left is not demanded. The engine does not re-demand the old members as a list: the
  traversal is what finds the new member set, and it is the oracle's. A block of another revision than `storeRevision` is `stale` (the answer carries
  the revision the session still reads), torn blocks are `blockMismatch`, a removed anchor `unknownAnchor`, a demand over `maxDemand`
  `demandTooLarge`, a declared scope over the session's `budget` is `budget` with the sizes (as `openScope`); the session is not touched by any of them.
- **The difference** is `diff::compare` of the members the session holds against the new members (what the `diff` operation says): nodes and edges
  added, removed and changed (kind, label, parent, shape; kind, ends, weight), applied as one `patch` through the patch path. A difference that a
  patch cannot say, or `layout: "fresh"`, imports the new members (`options`, `scene` and `nextMark` as for `expandScope`). Cost: the resolution is
  proportional to the declared scope (it reads its blocks once, as opening does), the apply to the difference. The answer says `diff` counts.
- **Revisions.** The store revision becomes `storeRevision` and `previousStoreRevision` names the old one. The session revision moves by one when a node or
  an edge of the canonical graph changed (patch path). A change only in the open ends (stubs, boundary, `reparented`) leaves the graph's revision
  as it is (an empty patch does not make one): the answer says `changed: true`, carries the scene (unless `scene: false`) and the new records, and the
  log is cleared. When nothing changed at all (a change outside the scope) the session keeps its revision, layout version and scene, reads at the
  new store revision, and `changed` is `false`. The same `storeRevision` as the session's is nothing to do (`refreshed: false`, blocks ignored, log
  untouched). Revisions are opaque: only equality is judged, so a refresh to an "older" revision is a refresh to it (criterion B4 is read that way).
- **Layout rule.** `layout: "fresh"`: the scene equals a scope opened fresh with the same options, byte for byte (tested). The patch path keeps the
  drawing's own state: the same nodes, routes and open ends as a fresh session, geometry (bends, bounds) and the order of lists that the patch path
  appends to may differ; every other read is equal, and the scene is valid on its own (criterion H2, tested: the geometry validator finds nothing, no
  route through a box, each edge a route that starts on its source and ends on its target). `layout: "defer"` is accepted as `expandScope` accepts it:
  the patch path with the layout left pending (no scene in the answer, `layoutPending`); the session mode `onDemand` does the same. A layout that is
  already pending stays pending when the request names no layout (D1; an explicit `"patch"` lays it out, as a `patch` that arrives while a layout is
  pending does). A difference that cannot be said as a patch is applied by the import (tested with a replica that holds a port), also with the layout
  deferred; an import refused midway restores the scope record and leaves the session as it was.
- **The bounds of `openScope`** (G1, G2): the resolution runs under the same `Cap` as `openScope`: the view limit (10,000) and the `nodes` of the
  session's budget, checked as the members become known, so a scope over them is refused as `viewLimit {wanted, atLeast, limit}` or `budget`
  (`atLeast: true`) before the demand for the next level, with the session unchanged.
- **Expansions and evictions are forgotten** (E2): the refreshed session is the declared scope at the new revision, `partial.expansions` and
  `partial.evictions` are empty, and `released` lists the members that are no longer members, in every refresh where some went (nodes that the store
  removed and nodes that had joined by an expansion, which the answer cannot tell apart; absent when none went, H5). The budget stays. A host that wants the expansion again expands again; replaying them is open.
- **Readers.** `publish_key` names the store revision of the scope record (hashed), so a refresh that changes only the open ends is a new state of the
  session for readers without depending on the sequence that clearing the log bumps (H6). `refreshScopeWith`'s store revision is its argument: an
  `init.revision` reaches neither the loader nor the request (H7).
- **The change log is cleared** whenever the store revision moves, also when nothing else changed, because a replica holds the scope record of the
  old revision (criterion E3 said "left alone" for `changed: false`; corrected). A replica resyncs from `export`; an exported snapshot after a refresh equals
  a fresh session's in `partial`.
- **Corrections to the criteria above.** D2 (a batch is open) cannot happen: a scope session refuses `batch begin`, and a batch begun before
  `openScope` refuses it; the check is not built. A2's "revision moved by exactly one" holds when a member or an internal edge changed; see Revisions.
- **Deployment modes.** A session operation through `dispatch` like `expandScope`: the stateless operation answers `error: "session"`; native,
  WASM and the Node adapter answer the same bytes (`tools/platform-parity.mjs`). The playground backend lists it in `OPERATIONS`.
  `session.refreshScope(storeRevision, options?, init?)` and `refreshScopeWith(storeRevision, options, loadBlocks, init?)` of the engine client.
  Recovery does not replay it (a scope session is opened again from the host's blocks, as for `openScope`).
- **Not built:** replaying expansions, a refresh by `changesSince` of the store (the host sends blocks), a diff that skips the traversal when the
  host says nothing near the scope changed.

### Open without layout, and the early refusal (#598, provisional)

Measured in `benchmarks/results/scopes-lazy-open-20261212.md` (before and after, the #586 driver). Not a new operation and no new default.

- **Decision: the mechanism is the one that exists; the form is an option.** `openScope` with `open: true` takes `layout: "defer"` (and `scene: false`) as
  `import` does (#350), and the session mode `layoutMode: "onDemand"` does the same without it. `expandScope` takes `layout: "defer"` in addition to
  `"patch"` (default) and `"fresh"`: the patch path, with its layout left (the patch's own deferral, #294); `"fresh"` defers through the session mode only.
  `evictScope` takes the same value. With a deferred layout the answer has no scene and says `layoutPending: true`; the scope fields (`scope`, `completeness`,
  `stubs`, `boundary`, ...) are those of the default answer (a test compares them). The drawing is made by the first request that needs it (`scene`, `layout`,
  `columns`, `export`, a view operation) and equals that of a default open (the whole scene, a test). **What is the same scene and what is not:** a deferred open followed by the scene equals the default open; a default
  open followed by **one** deferred expansion equals that expansion made by default (whole scene, a test). Several deferred steps lay out once, on the union, from the state the
  first view finds: a deferred open plus deferred expansions has the members and the node geometry of the larger scope opened fresh, but not the bytes of a default open
  followed by default expansions (those lay out step by step), nor of the larger scope opened fresh (the patch appends the new nodes and edges after the old ones, so the
  arrays are in another order, and routes, `revision` and `layoutVersion` may differ); two deferred expansions after a default open end in the same members, not
  necessarily the same geometry as two default ones (tests). **Not a separate request and not a new default:** the
  default open and expansion are the same code and bytes as before; a host that reads the structure only (queries, `find`, `completeness`) asks for no layout, and a
  host that wants the view at once leaves the option out. Changing the default would change what every existing host receives; it is a decision for the day a
  measurement says most hosts do not draw at once.
- **What it buys, and what not.** The open of a 3,000-member subtree takes 1.0 s per round (0.2 s pre-sent) instead of 13 s (both figures from the one `open,limit` run after the change, at the same load: the 13 s is that run's default open, not a figure from before the change); the layout is the same work and
  runs at the first view (9.7 s). Nothing was made faster: the layout of a scope above about 500 members stays the limit for a first view. The hub's expansion
  (2,581 new members) takes 292 ms instead of 718 ms (target 300 ms) and its view 433 ms.
- **Decision: the member count is checked as it becomes known.** `openScope` with `open: true` and `expandScope` check the view limit (`MAX_VIEW_LIMIT`, 10,000) and the
  `nodes` of a budget after every level (a subtree: the children certified by `childCounts`; a neighbourhood: the far ends of the adjacency of the level; a labels scope
  without anchors: the certified lists), before the demand for the next level. The refusal is `{ok: false, error: "viewLimit", wanted, atLeast: true, limit}` or
  `{error: "budget", ...}` (with the existing `budget`, `pinned` and `wanted` fields, the sizes as lower bounds; the keys are those of the refusal of step 6, the `bytes` of
  `pinned` and `wanted` are `null` because a count does not give them), `wanted` being the count known at that level (a lower bound: `atLeast`), and the session is unchanged.
  **Vocabulary:** `viewLimit` is `{wanted, atLeast, limit}`; `expansionTooLarge` of the paged expansion (#604) is `{wanted, limit, boundaryCounts}`: `wanted` is the member count
  in both, `atLeast` says that it is a lower bound where the traversal stopped. When both could answer, `expansionTooLarge` comes first, then `viewLimit`. The stateless `openScope` has no bound and is unchanged. An `expandScope` on a session with a budget does not check early (an eviction
  may make room); it checks the count after the eviction (`atLeast: false`). **A change of answer for old requests (documented, not hidden):** before, `openScope` with `open: true` over 10,000 members failed after the import with the plain string
  `"View limit must be between 1 and 10000"`; it now answers the structured `viewLimit` (and earlier). And `expandScope` on a scope session was not bounded by the view limit on
  the patch path (a scope could grow past 10,000 members); it is now refused with `viewLimit` when the members after it (after the eviction, with a budget) would pass the
  limit: a view over the limit is not allowed (the import refuses it, `MAX_VIEW_LIMIT`), so the scope cannot be opened again from its export. **Not covered:** the byte cap of the session (#590) and a `bytes` budget are measured in
  bytes, which a count does not give; they refuse after resolution as before. A host that sends all blocks with the first request pays for them and the engine's reading of all of
  them before the traversal (4.2 s for 13,873 members); an earlier refusal there needs the count before the blocks (a protocol change, not made).
- **Not changed:** how layout or view state is held (#583), the layout, the scene, and the demand protocol. `@arqlet/engine-client`: `ExpandScopeRequest.layout` and `scene`, and the refusal's
  fields in `ScopeDemandAnswer` (hand-written `session.d.ts`); `@arqlet/node` and the WASM module pass the request through `dispatch`.
- **Tests.** `scope_lazy::` in `crates/runtime/tests/scope_lazy.rs`: a deferred open has no scene and lays out on the first view equal to the default open (whole scene; option and
  session mode), a deferred expansion likewise, one or two deferred expansions after a default open, a deferred open with deferred expansions against the larger scope opened fresh (members and node geometry), `evictScope` with `layout: "defer"`, an expansion on a budget that makes room by eviction, the count of an expansion that reaches members (no double count) at the limit, the refusal at the level that shows the excess (subtree and neighbourhood, one round, no state), the nodes budget refused as early, a
  refused open and expansion on a session with a scope change nothing (export equal), and a scope of exactly 10,000 members opens.
- **API status:** provisional.

### Step 6d (#584 follow-up, provisional): automatic first page at hubs, on by default

**Problem.** An unpaged `expandScope` of a hub with one hop took 741 to 917 ms (322 to 334 ms with `layout: "defer"`) in `benchmarks/results/serve-targets-20261212.md`; the target is 300 ms at p95. The before and after of this
addendum, measured in one run on one binary, are in `benchmarks/results/hub-auto-page-20261212.md`. A first page of 250 or 500 members takes 94 or 133 ms. A host that does not know about paging misses the
target at hubs.

**Decision: a session option, `autoPage`, on by default (decided by the owner, 2026-12-12).** `openScope` with `open: true` takes `autoPage: {above: N, page: M}`;
a session opened without the key has `{above: 500, page: 250}`; `true` is the same; a missing key of an object takes its default (a `page` left out is at most
`above`); `false` or `null` turns it off. The scope record stores `partial.autoPage` **only when it differs from the default**: absent means the default,
`false` is written explicitly (a session that opted out stays out after export and `load`), else the canonical `{above, page}`. The open's answer echoes the
stored value (so it carries `autoPage` for `false` or a custom value and not for the default). **Upgrade:** a snapshot of an earlier version has no key and now
has the default; a host that expanded a hub over 500 new members in one step now gets the first page and a continuation (`page.next`, send it back as
`after` with `limit: page.limit` and the `storeRevision`), and follows it or opens with `autoPage: false` for the old unpaged answers.

- **Rule.** An `expandScope` with `at` and `hops: 1` and **none** of `limit`, `after` and `maxNew` counts the new members the first hop would bring (the distinct
  far ends of all of `at` that are no member, after `direction` and `edgeTypes`: the total the page's `remaining` would count with no page taken, so the "degree" is of new
  neighbours, not of all edges; `above` compares that total, not `remaining`).
  Up to `above` it is expanded exactly as before (same code path, same bytes). Over `above`, the request is answered as if it had carried `limit: page`: the same
  members (by edge id, the order of explicit paging), the same `page` field (`{limit, next, storeRevision, remaining, unloaded}`), the same open ends, `completeness`
  (`complete: false`, reason `frontier`) and the same expansion record. The answer is **byte-identical to the explicit request** (a test); the marker is the `page`
  field, which an unpaged answer never has. The continuation is the explicit one: `limit` (the page size, `page.limit`), `after: page.next` and the `storeRevision`
  sent back. The decision needs the adjacency of `at`, which the first demand round brings anyway; it costs no further round.
- **Not applied** to `hops` other than 1, `moreHops`, a subtree scope, a `moreKinds`-only request, and `hops: 0`: paging has no meaning there (an explicit `limit` is
  refused for them too). A host that wants everything at a hub sends an explicit `limit` at least as large as the hub (an explicit page wins over the option, also
  when it is larger than `above`). `maxNew` set means the host chose a cap, not a page: the request is read as before and `autoPage` does not apply.
- **Interaction.** `budget`: the page is what is merged, so the budget sees `page` new members, not the hub's neighbourhood: a hub that would have been refused or
  would have evicted half the session now brings its first page, within the budget as before (a page that does not fit is evicted for or refused as any
  expansion). `layout: "defer"`: independent; the page is the expansion and the layout is deferred as before (both together are the fastest path). `viewLimit`:
  counted on the page's members, so a hub over the view limit gives a page instead of a refusal; the refusal stays for a page that itself passes the limit.
  `refreshScope` (#616) keeps the option, as it keeps the budget: the refreshed scope record carries the `partial.autoPage` of the session it replaces (the default, an opt-out or its own values; test `a_refresh_keeps_the_option_the_default_and_the_opt_out`). A session `load`ed from a snapshot
  keeps the option (it is in the scope record); the option is read through its parser, so a snapshot that carries `true` or `{above: 100}` has the option it says
  (a missing key takes its value), not an inert one, and a malformed one is refused by `load`. `page` over `above` is refused (a hub just over the threshold would
  get a page larger than itself); a `page` left out is at most `above`. Numbers over `u32::MAX` count as `u32::MAX`, as for `limit`. `evictScope` is unchanged.
- **Determinism.** The first page is chosen by edge id, as explicit paging (not by the order of the blocks); the count does not depend on `threads`. The same
  answer on native and WASM (`tools/platform-parity.mjs`).
- **Default.** **`above: 500`, `page: 250`**, accepted by the owner. Basis: the unpaged cost is about
  0.28 ms per new member at load 13 (741 ms for 2,600), so 500 new members cost about 140 ms unpaged and 1,000 about 280 ms, the edge of the target; a page of 250
  took 94 ms (437 ms at load 21) and a page of 500 133 ms (642 ms at load 21), so 250 keeps a margin under load. The figures before and after are in
  `benchmarks/results/hub-auto-page-20261212.md` (the first page of 250 of 2,581 members of the hub of degree 2,600). Being the default, it changes the answer of every old request at a hub over 500 new neighbours (it is paged and not
  complete): the tests that expanded such hubs unpaged opt out (`scope_page::`, `scope_lazy::` open with `autoPage: false`).
- **Tests.** `scope_autopage::` in `crates/runtime/tests/scope_autopage.rs`, over a hand-built hub.
- **API status:** provisional.

### Subtree blocks as built (#765, provisional): a whole subtree in one demand round

A `subtree` scope asked for one containment level per demand round, so a chain of depth `d` cost `d + 1` store queries and could use up `maxRounds`.

- **Announcement.** Sent on every request (the engine keeps nothing between them; `expandScope` without it demands level by level). The request (`openScope`, `expandScope`, `refreshScope`; `subtreeBlocks: true` in `ScopeInit`) says that the host answers blocks `on: "subtree"`. Without it nothing changes: the demand is the adjacency demand with `children: true`, level by level, and every answer is byte-identical to before. The answer's `rounds` is the one field that differs between the two protocols.
- **Demand.** `{on: "subtree", root, depth?}`, one block per root, `depth` the levels still wanted below it (absent: all). `openScope` asks for the root in the first round. `expandScope` asks for each frontier node that is not a member, with `hops - level` levels (so `moreDepth` and `at` with `depth` are one round). `maxDemand` bounds the number of roots, as it bounds the ids of an adjacency demand. The size of the subtree is the host's to bound (the view limit is checked after the block arrives).
- **Block.** An adjacency block with children for every id of the subtree (`ids`, `counts`, `missing`, `childCounts`, `children`, `nodes`, `edges`), plus `on: "subtree"`, `root` and `depth` (as demanded). Its ids are the root and its descendants down to `depth`, by the children it certifies; the children of the last level are certified too and carried as nodes (they become `child` stubs where the depth cuts). A root the store lacks is a block of that id alone, declared `missing` (`unknownAnchor` as before). The engine loads it as it loads the level blocks, so members, stubs, boundary and completeness are those of the level-by-level protocol (tests `scope_subtree_demand::`, the oracle being the same scope read level by level through `referenceBlocks`).
- **Refusals.** A block that is not marked complete, whose ids are not exactly that subtree (an extra id, a depth it lies about), that lacks a certified children list for an id, that names no root, has a child of another parent or a parent cycle is `blockMismatch`; one of another revision than the scope's is `stale`. Nothing is applied.
- **Each block answers a demand.** A block whose `(root, depth)` is not one the traversal demanded (another root, a shallower or a deeper block) is `blockMismatch`, whatever else it holds, so that a host cannot keep the engine asking until `maxRounds` with answers for something else. (The level-by-level protocol ignores an adjacency block for ids that were not demanded; that is not changed here.)
- **Size bound.** The demand carries `limit`, the most ids a block may have: the tighter of the session's view limit and its budget's nodes (for `expandScope`, the view limit less the members; absent when nothing bounds the scope). A host must not answer a block over it: the reference adapter and the SQLite adapter answer `{ok: false, error: "tooLarge", size, limit}` instead. A block over it that arrives anyway is refused by the engine with the cap's own refusal (`viewLimit`, `budget`) and nothing is applied.
- **Adapters.** `referenceBlocks` answers `{on: "subtree", root, depth?}` (the same function as the adjacency block). The SQLite adapter of `examples/e2e-store` answers it with one recursive query for the ids and one query for the children, counts and edges.
- **Not built:** several levels of a neighbourhood scope per round; a `limit` on the subtree's size in the demand.
- **API status:** provisional.
