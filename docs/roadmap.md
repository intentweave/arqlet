# Roadmap

## 1. Contracts and handoff

Define stable IDs, edits, measurements, snapshot and patch schemas. Create a small
nested fixture with ports, a cycle, a self-loop and parallel edges. Demonstrate
backend snapshot -> browser edit -> local repair -> backend refinement. Make a
second edit while refinement is pending; stale results must not overwrite it.

## 2. Layout quality

Evaluate reusable hierarchical phases; implement container boundary coordination,
ports and orthogonal routing. Add constraint diagnostics and stable placement.

- Proposed (ADR 0020, amendment of 2026-11-23, #156): routes planned inside organic regions. Arrangement by stress, a
  corridor plan over neighbouring boxes, separation by the demand of each corridor, routes drawn in their corridors,
  without repair. Steps C1 (plan as a measurement) to C4 (containers, default decision), behind `organicCorridors`.

- Proposed (ADR 0055, section 9, 2026-12-23): organic and pack as one strategy family (grouping, placement per level, form); measurement
  first (#1178), then an option, then the default by quality gates; galaxy and orbit as renderer styles for any scene with groups (#1177).

- Proposed (ADR 0016, amendment of 2026-11-24): pins in single pass. A pinned node in a layered area holds its rank, its
  order and its coordinate across the flow (fixed in the placement); along the flow it stands in its rank's band. Steps P1
  (leaf pins, behind `pinsInSinglePass`) to P3 (exact along the flow, only if needed).

## 3. Scale and exploration

Compact long-edge representation, aggregation, drill-down, cut-out, cache
invalidation and adaptive region expansion. Benchmark real graphs through 100K+.

The engine interface for this scale (typed protocol, sessions in Rust and
JavaScript with state kept in the engine, a columnar data path with optional
shared memory) is proposed in [ADR 0019](adr/0019-engine-interface.md), step by
step and measured first.

How backend and browser share a large graph is proposed in
[ADR 0023](adr/0023-primary-store-replicas-and-change-stream.md): one primary
store, replicas that hold a subset (structure, and content per property key),
a change stream with revisions instead of requested views, and queries placed
where the data is (steps R1 to R6).

## 4. Additional geometry

Grid placement, rounded routes, explicit bundling, straight routes and free curves.

## 5. Score-driven recursive optimization (proposed)

Specified in [recursive-optimization.md](recursive-optimization.md) §13, with the decision framing in [ADR 0002](adr/0002-quality-model.md). Status as of `main` after PR #40:

- Done: M0 shadow evaluator (tiers, `layout::improves` as the single acceptance rule, candidate log, calibration split); M1 slice (capability declarations, bounded archive, budget ordering, legacy work counters, publication v2 with `score`); a required clearance (`requiredClearance`, hard, with placement and routing support, unmet reported in `routingIssues`); the default objective order (crossings before near-node pairs, ADR 0002).
- Open: M0 closure (ADR 0002 acceptance, one evaluator, calibration on the fixed split); M1 score-driven selection (needs an ADR, changes published output); M2 to M6 not started, with the first M2 slice (structure analysis and component packing) planned in `docs/recursive-optimization.md` §12–13.
- The lexicographic key remains the selection rule until a documented decision changes it.

- M0 Evaluation contract: shadow scoring, one evaluator, fixed quantisation.
- M1 Portfolio coordinator: capability declarations, bounded archive, deterministic batch-boundary allocation. First slice done with the current selection: declarations drive the round jobs, and the archive is built and tested. The first-stage allocation is one deterministic function (first pass: planned order under the job budget). A cost- or progress-aware policy waits for measured job costs. The archive is tested under a mid-run stop. Publication fields are still open.
- M2 Independent regions with fixed boundaries and bounded parallel jobs.
- M3 Negotiated interfaces, space requests and transactional local repair.
- M4 Tree/radial-tree and organic strategies, gated by fixtures and measurements.
- M5 Port assignment, integrated labels, curved paths and explicit buses, delivered separately.
- M6 Scale and resume: sparse/local search, multilevel regions, reusable analysis.

Performance work and algorithm replacements per layout family are planned step by step in
[layout-improvement-plan.md](layout-improvement-plan.md).

## 6. Memberships across the hierarchy (proposed)

Today a node belongs to one container (`parentId`); `groups` and communities nest inside that one hierarchy. A node
that belongs to a zone, a team and a security domain at once cannot be shown. Decided as a proposal in
[ADR 0022](adr/0022-memberships-across-the-hierarchy.md), with test data in `examples/fixtures/memberships/`:

- Model: memberships separate from `parentId`, as groups with a dimension (`zone`, `team`, `layer`, …); the canonical
  graph keeps its hierarchy.
- View (revised 2026-11-22): a ranked `groupingPriority` the user sets — the parent hierarchy is one criterion among the
  dimensions, the default first one. The first criterion that assigns a node owns it (containers or lanes); every later
  one is a containment that may be broken: held, else split into hulls, else marked. An organisation chart can thus be
  read by project and a process by responsibility lanes. Multi-valued dimensions order their values (a person on two
  projects).
- Done: the model and its refusals, a hull per group drawn without moving anything, as a rectangle or a polygon (M0,
  M2), changes through `patch`, and `groupingPriority` as a projection with `details` per criterion and *Structure
  first* in the playground (M1), and the display stages: whole, else in pieces, else marked (M2b); a criterion can consider only some of its groups (`consider`). Next, with layout risk
  and the quality gate: holding inside an owner (M3b) and lanes (M4) are built as options, the measured switches (M3d) and
  the later display options (M5) are open; the exporter emits memberships (`--memberships`).
- Hard parts: contiguity is not always possible in one order (Euler diagrams); hulls cross container borders and must
  not obstruct the routing; where holding is switched off (its cost in crossings and bends, a budget per rank, a marking
  threshold) is measured in M3, not chosen.
- Still open: the concrete dimensions of the exports (`tools/intentweave-export` emits none yet) and how many criteria a
  view can carry.

## 7. Scaling from 20K to 1M nodes (planned)

The box pipeline (placement, routing, repair, scene) will not lay out a million nodes at once, and it need not: the whole
graph is shown by the cluster overview, and structured views lay out the opened part with a few thousand visible nodes.
State on 2026-11-15: the overview takes 100K nodes in 2.5 s natively (4 threads) and 7.5 s in WASM with its own WebGL
renderer; the structured view is bounded to 10K visible nodes, took 21 s for 3142 visible nodes of synthetic-20k, and did
not finish in 15 minutes at other limits (a quadratic lookup in the edge styles, fixed; the earlier routing path's
engine choice rerouting everything with the channel router, open). The SVG viewer draws everything.

1. Remove the pathological paths of the structured view and make it measurable up to 10K visible nodes (time budgets
   or no whole reroute at that size, no quadratic helpers).
2. A measurement plan for 20K, 50K, 100K, 300K and 1M: overview, first structured view within a budget, opening a
   container, memory, transfer size, frame time in the browser; hardware, build and seed recorded. Done natively
   (2026-11-18, `benchmarks/scaling/series.py`, [results](../benchmarks/results/scaling-series-20261118.md)): with
   `levelOfDetail: {nodes, edges}` and `liftEdges` every size works up to 1M; time and memory grow with the source graph
   (first view 23 s and 3.3 GiB at 1M on a loaded machine), opening a container resends the whole snapshot (208 MB at
   1M). Frame time in the browser is not measured yet.
3. Rendering: viewport culling (draw what lies in the visible window and a margin, from a spatial index of the scene),
   detail by zoom (labels, ports and arrows left out below a scale, containers as filled areas), then WebGL for the
   structured scene as for the overview.
4. Levels of detail in the structured view: `levelOfDetail` and communities keep it within a budget; opening a container
   lays out that container only and keeps the rest; aggregated edges with weights between closed groups.
5. Engine: independent containers in parallel (`parallel_map`, the result identical for any thread count), time budgets
   with the last complete result, responses with what moved only (`positionsOnly`, sessions), the columnar data path of
   ADR 0019 for large answers.
6. The overview toward 1M: levels computed when opened, independent clusters in parallel.

### 0.14 candidate: shared source, many views

[ADR 0033](adr/0033-shared-source-many-views.md) (proposed): one immutable, shared source per data set and revision with
parallel reads (#353), many light views over it (#366), a canonical view descriptor with a content address `viewKey`
(#367), and server-side views as a cache with leases and catch-up on a new revision (#368, first slice built: store level, WASM exports, example host). Routing is the operator's
choice; answers depend only on the source revision and the descriptor.

### 0.14+ candidate: partial-graph sessions

[ADR 0032](adr/0032-partial-graph-sessions.md) (proposed, #326): a session that holds a declared part of a source (scope),
marks the frontier as stubs with boundary counts, loads structural blocks through the demand protocol and states in every
answer whether it depends on an incomplete part. Gated by a measurement first: how far one full session reaches at 1M, 5M and
10M nodes with #262, #304 and #314. Not built; non-goal: distributed queries across sessions or pods.

### 0.18 status (2026-12-16)

0.18 is released as prepared: the foundations first. Built: snapshot work for serving processes (cheap ping #824, expand and collapse
all #825, a digest independent of the view limit #826, export with the layout pending and the binary file as a warm-start record
#827), session memory (compact graph form and its query index and reads #605, #583, memory breakdown #766, import peak #839),
structural sharing and chunked writes (#521, #580, #778), the build buffer, row diff and paged export (#588, #592), lens display (carry
#749, #750, details in the box #725, labels #714, overview text rows and label geometry #712, #830, bus lines from a relation and
buses as the overview's top level #829, renderings #803), a toggle that makes room (#828), metro components on shelves (#717), the
tree-path speedup (#529, #806), `trace` over a set (#844) and the provisional focus set (#843). Next is 0.19 (entry below).

### 0.17 status (2026-12-14)

0.17 is released as prepared: lens latency over whole-graph layout. Built: the progressive lens and the smaller default budget for
large scopes (ADR 0051, #692, #693), open ends and loading a reachable context (#447, #448), prebuilt traversal structures (#314),
query continuation in the store (#651), the subgraph lens key (#740), lenses rendered layered, with lanes, grouping by a relation,
multiple membership and a switch that carries places (#641, #711, #464, #726 steps 1 and 2), `toggle` that keeps places and collapses
a set in one request (#727), `dropOrphans` (#709), binary snapshot and graph (#600 stages 1 and 2), and the explorer bugs (#716,
#710, #731, #730, #713, #720, #721). Next is 0.18 (entry below). The 0.17 milestone is triaged: what it left (collapsible lanes, the
rest of #726, #708, #750, #753, the lens expression #657 beyond step 1, overlays #650, the payload cache #647, interning #605, the
end-to-end example #607) is in 0.18, 0.19 or the backlog.

### 0.16 status (2026-12-12)

0.16 is prepared: partial-graph scope sessions as built (open without layout, budgets and eviction, hub paging with `autoPage` on by
default, `refreshScope`, queries that demand their frontier; ADR 0043, 0044), the memory levers (#583, #614, #615, #590), lenses
(#530, #532, #296) and the query follow-ups (#518, #539, #546). Open for 0.17 and later: what the 0.17 entry below lists, and the parts
of 0.16 that the entry below names and that are not built.

### 0.15 status and what follows (2026-12-10)

0.15 (milestone "Revisions and write path, slow paths", 20 issues closed) is prepared: revisions as versions with shared marks
(#508, ADR 0041), in-place writes for bounded views (#487, #477), the batch writer MVP (#493, #497), three rounds of layout
speedups (#461, #315, #310), the overview hierarchy index and result cache (#513, #489), the lighter controller resync (#403), the
query findings (#411, #424) and the detail-tier second gate (#481). ADR 0042 (storage adapter) and ADR 0043 (partial-graph
sessions) are Proposed and open for feedback. Milestones are on GitHub (`gh api repos/intentweave/arqlet/milestones`).

- **0.16:** revisions with structural sharing (#521), the tabular write path (`patch`, `change`, the storage adapter's commit protocol; #528), the storage adapter
  ADR early for customer feedback (#446, #326), lenses (#530, #531, #532, #464), and the follow-ups of the query layer (#518).
  The session as the build buffer of a single ingest writer (#588, ADR 0045, proposed): byte cap and `tooLarge` (#590), bulk build and seal, the row diff (#592), the binary snapshot only after the #591 measurement.
  A binary graph and snapshot format, read and written without JSON, mmap only in hosts (#600, ADR 0046, proposed): stage 0 is the #591 baseline, stage 1 snapshot `export` and `load`, stage 2 graph import, stage 3 the paged and delta frame of the ingest path.
- **Parked (2026-12-11, milestone "Cypher writes (parked)"):** further Cypher write steps (#288, #357): `RETURN` or `WITH` after writes, the general `ChangedStore`, more `MERGE` shapes, the open Neo4j departures. `queryWrite` stays as built, a convenience layer over the tabular change; until a concrete user need arises nothing is planned for it (ADR 0039).
- **0.17:** lens latency leads (time to first lens, to switch a lens, to expand), over whole-graph layout: on the compact graph (id interning #605, memory #583), with the payload as a cache (#647), continuation of queries in the store (#651), overlays without the whole model (#650) and the lens expression (ADR 0050, #657) ([ADR 0049](adr/0049-lenses-over-partial-graphs.md), accepted 2026-12-12, refined 2026-12-13; it also gives the order of the open issues). The baseline is #646 (`benchmarks/results/lens-latency-20261213.md`); the reference store is the SQLite adapter of #607.
  Built so far: the progressive lens (ADR 0051, #692) with the default budget for large scopes (#693; first scene at 3,000 members 6,885 to 127 ms), open ends (#447), loading and expanding a reachable context (#448),
  prebuilt traversal structures (#314), the store side of query continuation (#651; the engine side follows), the first step of overlays without the whole model (#650), stage 1 of the binary format (#600).
  Left, decided 2026-12-13 (lens focus plus the gaps the demo explorer found, #706): the lens expression step 1 (#657); lenses for every layout, rendered layered and with other strategies, with grouping by a relation (#726, #711, ADR amendment);
  keeping places on `toggle` and collapsing in one request (#727); adding or hiding an aspect without moving the rest (#708, #709); multiple membership as a design addendum (#464); edge labels in lens views (#714);
  the bugs the explorer found (#716, #710, #731, #730, #713); the rest of overlays (#650), stage 2 of the binary format (#600), memory and interning (#605, #583) and the payload cache (#647) as far as their rest is small, and the end-to-end measurements (#607).
  Whole-graph layout work (#249, #635) and the organic, metro and bundling gaps (#717, #718, #722, #723, #724, #698) sit in the Layout backlog; the graphology adapter (#286) is planned when capacity allows. Incremental clustering after a patch (#531 part 2) is #690 in the Layout backlog.
- **0.18 (decided 2026-12-14): the foundations first.** Lens features built now would be built again on the new base, so 0.18
  finishes what they stand on; feedback on 0.17 and lens bugs (#750) go first at any time, and the weighting is reviewed after the
  first feedback.
  - Write path on the unbounded path: structural sharing of revisions (#521) with the cost of full passes over a chunked graph
    (#550), copy-on-write writes (#580) and the in-place patch (#528).
  - Ingest and storage: the session as an ingest build buffer (#588, ADR 0045), the row diff with content hashes and the paged
    export (#592), stage 3 of the binary format (#600, ADR 0046).
  - The compact model and memory: id interning (#605, ADR 0048), the memory of a structure-only session (#583), the payload cache
    (#647), the session as a source plus one view (#401).
  - Overlays without the whole model, the rest (#650), which keeping places on a switch (#749) and adding an aspect (#708) need.
  - The yardstick: the end-to-end example with the SQLite reference adapter (#607), against which the foundations are measured.
- **0.19 (planned after 0.18.0):** focus on the write path with an ADR first (#859); single-pass layout for what still falls back
  (#398, #855, #220); lenses (#657, #726, #749); and the feedback of hosts on 0.18.
  Plan for #398's organic path (ADR 0062 section 7, provisional): a progressive picture (constructive first, the stress path as a later request, replaced only if better) instead of a rule that guesses the path.
- **Later, from the 0.19 plan of 2026-12-14:** lens features and display gaps on that base (built since: the query as
  a group, #753, and keeping places on a lens switch, #749): collapsible lanes (#727), adding an aspect without moving the rest (#708), the remaining steps of lenses for every layout (#726),
  edge labels beyond the overview (#714), details inside a box (#725), label geometry (#712), time on edges (#715), overlapping
  groups (#733); the lens expression and search (#657, #658, #659, #577, the semantic-search ADR #455, drafted as [ADR 0063](adr/0063-semantic-search.md), proposed), demand queries 8b to 8f
  (#691); the relational store example (#282) and the comparison oracle (#452).
- **Layout backlog (no date):** the topics paused after 0.15, planned back in by feedback (#529, #523, #480, #461, #398, #315,
  #310 and the bus topics).

## Open decisions (not blocking the scaffold)

- Final project name and package availability.
- Decided: license MIT OR Apache-2.0, copyright Benjamin Becker, contributions under the DCO (CONTRIBUTING.md).
- Real sample graphs: edge density, nesting depth and cross-container traffic.
- Desired local-response budget and acceptable movement; measure before promises.
- Browser support, worker packaging, renderer and snapshot encoding.
- Backend execution environment and transport.
- Upstream algorithm selection after source audit and benchmarks.

## Implemented prototype (2026-10-20)

Read-only exporter; graph validation; omission of unresolved edges; bounded
connected-view selection with ancestors; deterministic nested layered placement;
simple orthogonal routes; native snapshot CLI; browser worker WASM continuation;
revision-checked add-node operation; native/WASM parity smoke test.

First real view: 47 nodes, 63 resolved edges. This does not establish full-graph
performance. Automated browser visual verification was blocked by unavailable
browser security-policy verification; native/WASM execution was tested.

Next: explicit ports and boundary routes, incremental routing, constraint-aware
placement, backend refinement protocol, claim overlay importer.

## Background refinement implemented

Loopback HTTP service invokes native Rust for a bounded full-view ordering pass.
Graph revision and layout version are distinct. Automatic debounced refinement
after local edits can be disabled or requested manually. Pending edits, reset
epochs, revisions and layout versions guard result adoption. Native jobs are
time/size/concurrency bounded; HTTP abort does not yet interrupt native jobs.

Acceptance currently minimizes total route length only. Explicit ports, obstacle
avoidance, movement-aware quality, true patch transport and claim overlays remain
next work. Five Rust tests, five result-adoption tests, three HTTP integration
tests and native/WASM parity passed locally. Visual automation remains blocked
by browser policy verification.

## Ordering and placement candidate search

The optimizer now compares the current view with four deterministic full-view
variants: barycenter or median ordering, forward or alternating sweeps, and
optional centered columns. A lexicographic quality policy prioritizes sibling
overlap and straight-projection crossings, then weights route length, movement
and area. Rank reassignment and actual routed crossing/obstacle detection remain
future work. Pairwise quality evaluation is limited to 1000 nodes/2000 edges.

On the initial Intentweave view, projected crossings changed from 136 to 91,
route length from 53552 to 51248, with zero sibling overlaps. These are prototype
quality measurements, not a full-graph performance claim.

## Routed quality and detours

Added strict interior perpendicular crossing-pair counts, shared-segment pair
counts, and foreign-node penetrations. Endpoint ancestors are excluded from
obstacle checks. Backend candidates use bounded horizontal detours and include
a routing-only alternative. No controlled bundling or collision-free guarantee.

Initial view measurement: foreign-node penetrations 195 -> 11; crossing pairs
138 -> 23; shared-segment pairs 841 -> 891; route length 53552 -> 43070. The
increase in shared segments is an explicit remaining tradeoff. Ten Rust tests,
five result-adoption tests, three HTTP tests and native/WASM parity passed.

## Node geometry validator implemented

The scene module now validates unrelated rectangles across containment branches,
minimum gap, container padding/header, finite positive dimensions and coordinate
overflow. Diagnostics identify affected nodes. Backend candidate selection treats
these constraints as mandatory and repairs geometrically invalid input when a
valid candidate is available. Test coverage includes cross-branch overlaps,
intentional ancestor containment, exact clearance, invalid dimensions, header
intrusion and stale/empty input diagnostics.

Next: explicit port model and container-boundary routing, then a more complete
corridor search. Existing bounded detours do not guarantee obstacle-free edges.

## Endpoint ports implemented

Added optional graph ports with side and relative offset, edge-to-port bindings,
validation and deterministic automatic endpoints. The router uses these endpoints
and preserves their departure/arrival directions through detours. Scene output
includes resolved ports and derived per-container crossings. The demo displays
both. Tests verify explicit endpoint geometry, invalid references and a route
leaving one container and entering another.

Fixed boundary portals are not implemented yet: existing crossing markers are
derived, not constraints. Next: mandatory boundary waypoints and segment-wise
routing, then a corridor search with explicit failure diagnostics.

## Aggregation and drill-down foundation

Implemented canonical/view separation with collapse-state projection, visible
external endpoints and lossless reopening. Browser controls operate through WASM;
backend refinement retains view state. Tests cover close/refine/reopen, external
edge identity, edits while closed and native/WASM view parity. Current expansion
recomputes the selected view; coordinate caching and fixed boundary portals remain
next work. The retained source graph is the selected excerpt, not the full index.

## Direction policies and UI regressions

Added default and inherited per-container LR/TB/hybrid policies, removable manual
overrides, and matching automatic ports. Hybrid selects locally by compactness;
global direction optimization remains future work. Added initial automatic
refinement scheduling, explicit container selection, fitting after view changes,
and uncached demo assets. Actual WASM runs in a simulated DOM regression covering
initial refinement, collapse/reopen and direction changes.

## Geometry-aware automatic ports

Automatic endpoints now face their neighbor using absolute node bounds, with
layout direction as a tie-breaker. Reverse vertical edges arrive at bottom ports;
reverse horizontal edges arrive at right ports. Incoming and outgoing endpoints
share per-side spacing. Initial routing supports both forward and reverse
doglegs. Regression tests cover all four directions under LR/TB/hybrid, endpoint
rectangle avoidance and approach direction before/after refinement. Explicit
ports remain authoritative; this is not a global joint port/routing search.

Competitive analysis (issue #450, desk research, not measured; oracle design and preliminary build, buy or adapt per area): [competitive-analysis.md](competitive-analysis.md).
