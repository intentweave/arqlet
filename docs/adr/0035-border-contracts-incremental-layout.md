# ADR 0035: Border contracts for an incremental layered patch

Date: 2026-12-03.
Status: proposed (draft after a measurement spike). Built behind `stableOrder` (2026-12-03, provisional, off): fix 2 of the cascade, see
[Fix 2 built: `stableOrder`](#fix-2-built-stableorder). Step 3 is built in part (placement only) behind `fixedBlocks`, see [Step 3 built (placement)](#step-3-built-placement-fixedblocks); routing reuse, step 5 and rule 4 are not built; no default changes.

Related: [ADR 0029](0029-patch-into-bus-views.md) (patch; option B and its rule 4), [ADR 0017](0017-area-border-legs.md)
(sides, legs), [ADR 0016](0016-single-pass-default-gate.md) (gates), [ADR 0019](0019-engine-interface.md) (sessions), #257
(incremental patch), #272 (parallel containers), drill-down (abstraction layers, roadmap). Measurements:
[patch-layered-baseline-20261203.md](../../benchmarks/results/patch-layered-baseline-20261203.md),
[border-contract-stability-20261203.md](../../benchmarks/results/border-contract-stability-20261203.md).

## Context

`incrementalPatch` (ADR 0029 B) falls back to the full layout for every layered surface (rule 4, `incremental_patch` in
`crates/runtime/src/patch.rs`). A patch of one node costs an import: 13.3 s at N = 12 000 (routing 41 %, placement 3.7 s,
construction 2.8 s, plan 0.6 s). Removing rule 4 makes routing explode (155 s at N = 3000), because continuing a layered
area needs routes that fit the layered placement.

The default single pass plans abstractly first (`abstract_routing`): per edge the sections (area, channel, rank), ordinal
port lanes at container borders, and the channel order. Placement and routing then realize that plan physically.

## The idea

Keep the abstract plan global and recompute it on every patch, so the quality of the plan (crossings, bends, order) stays what
a full layout gives. Make the border of a container a contract: its ports, ranks and order at the border (the border and side
nodes of its `AreaPlan`, with the lane of each edge that crosses it). If a container keeps its content (children, ranks,
chains, order) and its border contract, and so does everything below it, its inside stays physically fixed as a block: its
boxes, its inner routes. Only the changed containers, their ancestors up to the root, and the channels between them are
placed and routed again. A fixed block is a rigid box with ports at known places; the ancestors treat it like a leaf with
fixed ports.

## The measurement

(Spike, `crates/runtime/examples/border_contract.rs`; the results file has machine, profile, load and the driver command.
Means over 3 to 5 patch positions, plan compared before and after, whole graph, the root left out.)

- Rank membership is stable, order is not. Synthetic nested graphs (2772 and 11 781 nodes): 97 to 100 % of the containers keep
  their ranks as sets, 99.4 to 100 % of the edges keep their section sequence. The order inside the ranks is the weak point.
- One node and one edge in a container: at 11 781 nodes 99.9 % of the containers keep content and contract, and 99.9 % of the
  edges keep path and lane. At 2772 nodes 0.0 %: the order of nearly every container moves although the membership does not
  (a cascade; cause found, see the next section).
- Patches with edges across containers change the contract on the path between the ends: 37 to 69 % stable containers at 11 781
  nodes (RemoveAcross 37 %, OneAcross 50 %, TenSpread 69 %), 0 to 9 % at 2772.
- Over the 8 measured graphs (6 small benchmark inputs and the 2 synthetic ones), containers keeping content and contract: 70 %
  (one node in a container), 37 % (one node, edge elsewhere), 46 % (ten nodes in one container), 28 % (ten nodes in ten
  containers).
- Estimate of the share of work in unchanged blocks (units, not time), synthetic 11 781, one node in a container: placement 81 %,
  routing 66 %; the rest is the root and the chain above the change. Applied to the baseline's phases this would be about 3 to 5
  s instead of 13 s. It is an estimate only; nothing was built or timed.

### Cause of the cascade (found)

The default orders all areas together in `hierarchy_order::hierarchical_sweep` (`crates/layout/src/hierarchy_order.rs`, 5 runs in
single pass). Run 0 starts from the given per-area order, run 1 sweeps the other way, run 2 from the top ranks reversed,
runs 3 and 4 from every rank of every area shuffled with one xorshift stream (`hierarchy_order.rs:1007` to `1024`). The fewest
crossings win (`:1044`). At 2772 nodes run 4 (shuffled) wins over run 0 by 76 crossings (0.24 %); at 11 781 nodes run 0 wins by
1519 (0.33 %). A shuffled winner is a function of the whole random stream, which one added node shifts for every later area: the
membership stays (99.7 %) and the order of nearly every container changes. So the plan's order is unstable exactly when a
shuffled restart wins, a coin flip between near-equal crossings, and the 11 781-node case is stable only because run 0 won
there (cross-container patches leave 37 to 50 % even there). Details and the trace: the results file, section "Cause of the
order cascade". Fixes, none built, each changes the default output and needs an option and a gate: (1) seed the shuffle per
area and rank so it is local to an area (cheap, but not byte-identical); (2) let run 0 win unless a shuffle wins by a margin, or
start the runs from the previous plan on a patch (may cost a little crossings, 0.24 % measured here). They are step 4 below.

So the idea works where the plan's order is stable under the patch, and only there. Whether it is in a given view is not
a property of the approach but of the ordering, and the spike shows both regimes.

## Alternative: reuse routes inside the global layout

Keep the full layout pipeline (placement of the whole view) but reuse the routes of edges whose plan (path and lane) is
unchanged. The measurement above gives the pool: 99.4 to 100 % of the edges keep their path on the synthetic graphs, but only
6 to 100 % also keep lane (it follows the order). The baseline's experiment (rule 4 removed: 155 s of routing) shows that a
route reused against a moved placement is the expensive case: the routes no longer fit the boxes. Placement of the whole view
costs 3.7 s at 12 000 and moves boxes everywhere. This alternative saves routing only (41 %), keeps the global placement, and
needs a validity check per reused route. The border contract saves both and has a cleaner invariant (a block is fixed or
recomputed). It needs a rigid-block placement that does not exist yet.

## If the plan is unstable: the plan keeps contracts

The order cascade (2772 nodes: 0 % stable) means the global plan, recomputed from scratch, would invalidate every block even
for a one-node patch. Then the plan must keep the border contracts of untouched containers where it can: the hierarchical order
runs with the previous order as a constraint (a warm start; untouched containers keep the order of their border ranks and the
order inside), and only the containers a patch touches (and the ones on the paths of new or removed edges) may reorder their
borders. This changes the plan's output, so it is an algorithm change: behind an option (below) and accepted by quality gates,
not by fingerprints. The cost is a possible quality loss against a full recompute (ordering that cannot revisit a bad
earlier decision). The memory "optimization over stability" applies in one direction: no displacement gate for its own sake,
but stability that makes a block reusable is a deliberate move that pays only if measured crossings and bends hold.

## Fix 2 built: `stableOrder`

Approved 2026-12-03 and built behind its own option, `LayoutOptions::stableOrder` (default off, omitted when off; provisional).
Why its own option and not `incrementalPatch`: the code that matters is the full layout from the earlier drawing, which
`incrementalPatch` falls back to for every layered area (rule 4) and which a patch takes without it; the order fix helps both
and does not depend on the local path, so it must not change what `incrementalPatch` means.

What it does (`crates/layout/src/lib.rs`, `warm_order`; `hierarchy_order::hierarchical_sweep_margin`): when a layout continues an
earlier drawing with every node placed again (the `patch` operation's fallback, `compute(patched, Some(earlier), all)`) and all
layered areas of that drawing flow along one axis, (1) every area starts from the earlier plan's order as it is (plans marked
`fixed`; new elements go after their predecessors; no per-area improvement first), (2) the hierarchical order of all areas runs
from that order (today's patch does not run it at all; it is an import step), and (3) a run takes over only when it draws 2 %
fewer crossings than the best so far (`STABLE_MARGIN_PERCENT`, integer arithmetic in `u64`): the shuffled restarts, and also a
sweep from the given order that gains a crossing or two, do not move areas for a near tie. The import uses margin 0, which is the
old rule bit for bit: the 15 default fingerprints (`fingerprints-20261202-default-0.13.0.jsonl`, release, threads 1 and 4) are
identical. A first version without the margin on the first run kept only 47 % of the containers at 11 781 nodes (a sweep that
gains a few crossings moves half the areas); one without the one-axis guard destroyed the order on mixed-axes views.

Measured ([stable-order-20261203.md](../../benchmarks/results/stable-order-20261203.md), single runs, loaded machine):

| view, patch kinds | containers stable: import / today's patch / `stableOrder` | crossings vs an import | line-node hits |
|---|---|---|---|
| synthetic 2772 nodes | 0 to 8 % (65 % for an edge removed in a container) / 58 to 60 % / 93 to 99.5 % | 0.4 % fewer to 0.26 % more | 0 everywhere |
| synthetic 11 781 nodes | 29 to 99.8 % / 61 % / 98.2 to 99.8 % | at most 0.02 % more | 0 (the import has 0.5 on one row) |
| workflow-dag | 42 % / 39 % / 77 % | 1.02 | 0 |
| layerweave-code | 34 % / 63 % / 47 % | 0.94 | 0 |
| bpmn-pools, network-vlan | 47, 25 % / 53, 52 % / 53, 52 % | 1.74, 1.53 | 0 |
| uml-class, org-chart | 51, 80 % / 80, 84 % / 80, 84 % | 1.21, 1.14 | 0 |

So the cascade is fixed where the view is large and flows along one axis, which is the case that matters here: after a patch
98 to 99.8 % of the containers keep content and border contract, with an import's crossings and bends within 0.5 %. It does not
help the small benchmark inputs in general (more crossings than an import on bpmn-pools and network-vlan; a patch of 10 nodes is
a quarter of a 37 node view), and it is no speed gain: the layout still places and routes the whole view, so the time is that
of an import or more (1.2 times in the mean over the synthetic rows; not measured on an idle machine). It makes the plan stable,
which is the precondition of step 3; step 3 (fixed blocks in placement and routing) is where the time would come from.

Tests: `crates/runtime/tests/stable_order.rs` (off by default and off written out is off omitted, an import is not affected,
identical answers for `threads` 1 and 4 and for repeated runs, every edge keeps its source and target, revision and
layout-version rules and stale refusal, the order of untouched files stays), `border_contract::tests` in the layout crate; all
pass in the debug profile.

## Step 3 built (placement): `fixedBlocks`

Built 2026-12-03 as a provisional option, `LayoutOptions::fixedBlocks` (default off, omitted when off; it does nothing without
`stableOrder`). Why its own option: it changes what a snapshot carries (below) and what a patch lays out, and `stableOrder`
alone must keep meaning "the order only". Measurements: [fixed-blocks-20261203.md](../../benchmarks/results/fixed-blocks-20261203.md).

What it does (`compute_once` in `crates/layout/src/lib.rs`, `fixed_block_dirty`): when a layout continues an earlier drawing with
`stableOrder` (a patch) and the earlier drawing came from a layout with `fixedBlocks`, the untouched containers are blocks.

- *Touched* = a new, changed or removed node (its former parent too), an end of a new, changed or removed edge, and every
  container above them. A container not touched has the same content and the same edges at its border; its subtree is a block.
  The decision is made on the graph difference, before any plan exists, and a container that held a layered area without a
  matching stored plan is touched. The patch falls back to the whole placement when options, pins, buses or anything beside
  nodes and edges differ, when the earlier drawing has no placement state, or when more than half the containers are touched.
- The placement runs for the touched containers and the root only (`place` with the touched set as its dirty set, which already
  returned the size of a container it was not asked to lay out again). The blocks keep their boxes and their plans.
- The hierarchical order runs over all plans as with `stableOrder` (it is global and the border contracts agree through it).
  A block whose order it changes is no block: it and its ancestors are placed again (`Fixed blocks: ... blocks moved by the
  order` in the diagnostics). The backward-edge rebuild places only the touched containers again.
- Not everything a block needs is kept in the earlier snapshot. `boxes` and `layeredPlans` hold the geometry after the growth
  of the channels for the routes; used as the start of a placement, the growth would be applied twice (the first experiment drew
  18 % more bends). With the option the snapshot therefore also carries `placementBoxes` (the boxes before the growth) and
  `placementPlans` (the plans before the growth, with the places the placement computed: port offsets, lane offsets, lanes),
  written only with `stableOrder` and `fixedBlocks`, omitted otherwise. The first version without the port and lane offsets drew
  18 % more bends, with them it draws fewer than an import. The payload of a snapshot grows by about the size of `boxes` plus
  the plans.
- The placement state is written only by a layout that placed every node or kept blocks (never by a partial layout such as the
  local `incrementalPatch` path, whose boxes would be grown ones); a whole-layout fallback, also the runtime's quality gate,
  still writes it. A patch with the option on that cannot keep blocks says why in `layoutDiagnostics` (`Fixed blocks: off (...)`).
- An edge that the cycle break newly reverses or no longer reverses between two containers changes the side of their border
  nodes whatever the patch touched: after the first placement pass the reversal of every edge is compared with that of the
  earlier plans, and the containers above both ends are placed again.
- The completion (plan, growth, construction, finalization) is unchanged: it still routes the whole view. Routing reuse of the
  blocks (step 3's second half) is not built; routing is now the largest part of a patch.
- Quality gate in the runtime (`fixed_blocks_acceptable`, `patch.rs`): the result is taken only if it has no more geometry issues
  or line-node hits than the drawing before and not more than 2 % (plus 10 and 6 per edge added or removed) above its crossings
  and bends; otherwise the patch is laid out again without the option and says so. This is a heuristic against the earlier
  drawing: an import of the patched view is not computed in the engine. Against an import the measured patches differ by
  at most 0.7 % in crossings (see the results file).
- Side effect, default path: the hierarchical sweep no longer clones all plans (it copies the ranks and puts them back when
  the sweep gains nothing). The output is identical (15 default fingerprints, release, threads 1 and 4).

Open: routing reuse (the construction, growth and finalization of untouched blocks), a local hierarchical sweep (it still
visits all areas; about 30 ms at 2772 nodes), a mixed-axes view (the option follows `stableOrder`'s uniform-axis guard), and an
import with the option whose `placementBoxes` double the payload for views that are never patched.

## Build steps, each behind an option, off by default

Option name provisional: `LayoutOptions::borderContracts` (omitted when false, so default outputs stay byte-identical).

1. Contract extraction (pure, no change of output): `crates/layout/src/border_contract.rs` (built as a diagnostic, tests only
   so far): an `AreaContract` per container from the `AreaPlan` (border and side nodes by rank and order, content key). Still
   open: the session keeping them with the snapshot (a hash per container, not the plans), and the lane per crossing edge.
2. Plan comparison on a patch: `border_contract::compare` gives the set of stable blocks (subtree rule above); unit tests for
   the same graph, a patch inside a container, and concurrent runs. Still open: the output in the layout diagnostics.
3. Block reuse in placement and routing (placement built as `fixedBlocks`, routing open): stable blocks are rigid boxes with fixed ports; placement and routing run for the rest. The
   result must equal the full layout of the same plan up to translation of blocks (property test on small graphs). Physical
   size of a changed descendant makes its ancestors changed, as in the spike.
4. Plan with kept contracts (the warm start above): built as `stableOrder` (see above) for uniform-axis views; open for mixed axes,
   where the earlier orders did not carry over, and for small views where it draws more crossings.
5. Remove rule 4 for layered surfaces when the options are on and the blocks are stable; otherwise fall back to the full layout as
   today (never a silent partial result).

## Quality gates (CLAUDE.md)

Valid geometry, complete edges in logical direction, 0 line-node hits; crossings and bends measured against the default full
layout and elk-rs on the same views (order of `DEFAULT_OBJECTIVES`: bends before length, never traded for area); timing recorded
with machine, build, seed and options. Steps 1 and 2 must leave the default fingerprints
(`fingerprints-20261202-default-0.13.0.jsonl`) identical. Steps 3 to 5 change output only behind the option; the claim "faster" needs a
before and after on the same machine from `benchmarks/scaling` (patch of one node at N = 3000 and 12 000), not the unit shares above.

## Determinism

Core crates stay synchronous and pure. The contract comparison is on ids and ordinals (no floats), the warm-start order uses
the same tie-breaking as today, and no step depends on scheduling: output is identical for any `threads` value (the
`refinement_is_identical_for_any_thread_count` test extended to a patch with the option on). Native and WASM give identical
responses (`tools/platform-parity.mjs`): no new `sin`/`cos`, hashes of contracts in `u64`, never `usize` arithmetic
that overflows on 32-bit. Fixed blocks are translated by exact differences of the same `f64` values, not recomputed.

## Note: the second routing of a patch (#257, option b)

The evidence file (`fixed-routes-evidence-20261203.md`) found 24 to 27 % of a 12 000-node patch in `reroute` and the labels with two
conflicting routes. The cause was not the obstacles of the routes moved but all-pairs work and repeated work around them (a test of
every pair of routes, two decorations that repeat the one before). Removing those leaves the output byte-identical
(`benchmarks/results/reroute-local-257-20261203.md`) and takes about 0.9 s of 9.9 s at 12 000 nodes. What remains of the second
routing is the whole-graph port resolution and the legacy improvement, whose rails are global; making them local needs a proof
that the result stays identical (or an option), and is not done.

## Link to #272 and drill-down

- #272 (independent containers laid out in parallel): a stable block and an independent container are the same unit of work
  once the border is a contract. The same interface (fixed ports and ranks in, a box with ports out) serves both, so the
  scheduler of `parallel_map` can place the changed blocks of a patch concurrently, and `refinement` can treat containers as jobs.
  Selection and acceptance stay sequential in fixed order.
- Drill-down (abstraction layers): opening a container is a patch whose changed block is that container; its border
  is the contract the closed container already exposes (ports and ranks hidden first, per the vision). A border contract
  that is explicit makes drill-down an instance of this ADR: the plan outside stays, the inside is laid out against the contract.

## Open questions

- How many views have a shuffled restart as the winner, and how much quality (crossings, bends) fixes 1 and 2 cost on the
  benchmark views; the cascade is understood, its price is not measured.
- How much the root and its ancestors cost physically (the estimate leaves 19 to 34 % of the work there); whether the
  channels at the root need their own incremental repair.
- Real views are bounded (`limit`): the spike laid out whole graphs.
- Sample size: 3 to 5 patch positions, one synthetic shape. A larger sweep is needed before a decision.

## Addendum: `localToggle` (2026-12-03)

A toggle in a view that lifts its edges (`levelOfDetail`, `communities`) lays the whole view out again today (438 ms at 11 781
nodes for opening one package, 8 ms at 2 772;
[toggle-local-20261203.md](../../benchmarks/results/toggle-local-20261203.md)). In such a view every edge joins two siblings, so
an area is self-contained and the inside of an opened container needs no border ports: outer edges end at its frame.
`LayoutOptions::localToggle` (provisional, off, omitted when off; the runtime sets the internal `continue_toggle` for the one
layout of a toggle) uses that:

- Placement: the existing continued placement. The opened container is a new area, laid out on its own; the areas above it keep
  their boxes and `push_grown` moves what lies right of and below a grown child. A closed container lets the others close up
  (the inverse push, only when that overlaps no box of the area, else it leaves its room; a child that grew in one direction
  and shrank in the other pushes by its growth only), so ten expand/collapse cycles return to the same boxes and area
  ([results](../../benchmarks/results/toggle-local-20261203.md), "Closing up on collapse"). Routes with a bend where the map
  folds (a box closed up) are built again.
- Routes (`crates/layout/src/local_toggle.rs`): the push is read as a map of the plane (each coordinate moves by the shift of the
  last box edge of the area at or before it). Routes of unchanged edges are mapped; their ends are re-attached to the ports with
  one jog; a route is kept if it stays orthogonal and clear of the boxes of its area. Ports of boxes that kept their size and
  edges are the earlier ports moved with the box; only the changed nodes (the container, its children) are resolved, from the
  plan's lanes and order. Edges without an earlier route (the inside of the container) are built from the plan's sections; edges
  whose carried route failed are built the same way when there are at most 24, else repaired.
- Gate and fallback: `Local toggle declined: ...` (the layout returns it, `compute_mode_plain` passes it on instead of leaving
  single pass, the runtime lays the view out as before) for fixedBlocks, pins, bundles, buses, hubs, straight edges, explicit
  ports, an edge between containers, an area without a plan, or more than a quarter of the routes repaired. Not gated:
  crossings and bends against a full layout (counting them over all routes costs more than the toggle).
- Not built: re-expanding with the inner drawing of the earlier revision (the inside is laid out again, 9 to 10 routes at 11 781
  nodes), the post-pass that straightens lines through a border, ports without a resolution step. Checked: all 15 default
  fingerprints identical, native against WASM for a toggle chain (`tools/platform-parity.mjs`).

### Review fixes (PR 421)

- Ports of containers take no lane from the plan during a toggle: the lane of a border node is plan geometry that a push moves
  with the boxes but not with the container's size, and it could put a port far outside its box. The order stays the plan's, the
  ports are spread along the side.
- `complete` checks every route end: on the border of its box, on the side of its port, the route going outwards or along the
  border, never into the box (a segment of length 0 is skipped). A route that fails is drawn again by the repair; the toggle is
  declined (full layout) only if a port itself is off its border or the repair does not help. The decline text names the side, the
  port, the first route points and the box.
- The 11 declines of the end check in 3 090 fuzz toggles (0.36 %) were routes built from the plan's sections whose channel lay
  inside a box that had just grown (first segment from a Right port running left into the box; for example seed 499, step 8: the
  channel x of the earlier drawing). The port side was right, the resolver is not at fault: such a route was repaired later in the
  pipeline when not declined. With the repair of failing routes in `complete`, the fuzz has 3 089 of 3 090 local (the last
  declined because 3 of 5 routes of a small view had to be repaired) and 3 570 of 3 570, 0 findings. Not understood to the end:
  why the construction takes the earlier channel for an edge at a container that grew (the plan's dummies are pushed with the
  boxes of the area; the construction may read the channels from the boxes it was given).

### Gate for new routes, and the toggles without a diagnostic

- Decline statistics ([toggle-declines-20261203.md](../../benchmarks/results/toggle-declines-20261203.md), branch `toggle-declines`)
  found 10 local toggles with more line-node hits than the full toggle and 3 with a geometry issue. `complete` now checks every
  new or changed route (built, repaired, or drawn again after the end check) against the boxes of its area (siblings, containers
  with everything in them, and its own ends, which it may only leave along the border), and declines when the drawing has more
  geometry issues than the one before. Only those routes are tested, against the boxes of their area. Repeating the sweep:
  0 of 1 092 local toggles in lifted views have more hits or issues (10 before), 1 092 of 1 138 are local (96.0 %; 97.0 % before,
  the difference is the gate declining toggles that were wrong), fuzz unchanged (3 089 of 3 090 and 3 570 of 3 570, 0 findings),
  12 000 nodes 15 to 29 ms.
- The 4 toggles without any local diagnostic were not declined early. The generic edit check in `compute_counted` ran after the local
  layout: when a local result has more routes through nodes than the drawing before, it lays the whole view out again and takes
  that if it has fewer, silently. A toggle now says so (`Local toggle declined: the local result ran N routes through nodes ...`).
  That check only runs when the repair was used, so it did not cover the cases above; the gate does.
