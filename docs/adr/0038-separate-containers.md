# ADR 0038: Separate containers (compositional layout per container)

Date: 2026-12-03.
Status: proposed, built behind options (rounds 1 to 5 of a spike). The options are provisional and off, omitted from the serialized
options at their defaults: `separateContainers`, `crossingEdges`, `bundleFrom`, `carryToggle`. No default changes (the 15 default
fingerprints are identical, release, threads 1 and 4). The quality gate is not passed for every mode: `individual` passes it except
for shared lines (round 5), `bundled` and `auto` fail on bends, and the factor ten is not reached.

Related: [ADR 0036](https://github.com/intentweave/arqlet/blob/factor10-spike/docs/adr/0036-layout-factor-ten.md) (approach 3,
compositional; on branch `factor10-spike`), [ADR 0035](0035-border-contracts-incremental-layout.md) (border contracts, fixed blocks),
[ADR 0017](0017-area-border-legs.md) (sides and legs), [ADR 0016](0016-single-pass-default-gate.md) (gates), #272. Measurements:
[separate-containers-20261203.md](../../benchmarks/results/separate-containers-20261203.md) (rows in the jsonl beside it).

## Approach

1. Every edge that crosses a container border is split at the border: each crossing edge has its own port on the border of every
   container it crosses (one piece of the route per container level).
2. Side and order of the ports. The side follows the flow (an entering edge at the in side, a leaving one at the out side; an edge
   that runs against the flow in the level where its ends part is laid out reversed, so the other way round). The order comes from
   a plan: `separate::plan`, for every level a longest-path layering (cycle break by depth-first walk), four barycenter sweeps of
   the lifted edges, and a port is ordered by the place across the flow of the child that holds the far end where the ends part.
   **This is not the abstract plan of `abstract_routing`** (see "Differences from the brief").
3. One container is laid out on its own (`separate::layout_container`, pure, in `crates/layout`): its children (a child container
   as a leaf of the size and with the explicit ports of its own result), and every edge across its border to a two-unit node
   outside it that stands for the far end, in the order of the plan (`orderHints`: first, and each after its predecessor). The
   ordinary layout of that graph (the container, its children, the far ends) places the border ports itself (border nodes in the
   extra ranks of the sides, as it does for a container in a whole layout); the routes are cut at the container's border, and the
   container's box, its children's boxes, the pieces of the routes and the ports (side, place along it) are the result.
   Containers are laid out bottom-up by height. The containers of one level are independent jobs: `compute_with` takes the function
   that runs a level, the runtime gives `parallel_map` (native scoped threads, serial on `wasm32`), `compute_serial` runs them in
   order. Acceptance is in the order of the level, so the answer does not depend on the thread count.
4. The level above places the children as blocks (fixed size, explicit ports at the places the results give) and routes port to
   port; the root is laid out like any container, with no border. The route of an edge is the concatenation of its pieces from the
   source's innermost container to the target's, in logical direction (a reversed piece is turned round); the junctions are the
   ports, equal to the last digit. The assembly writes a snapshot (`placed_snapshot`, `finish_routes`: resolved ports and boundary
   crossings are derived from the routes) with the diagnostic `separateContainers: every container laid out on its own`.
5. Port sweep (shift the ports within the free room of the border so that the inner and outer segments line up, without a new
   layout): **not built**.

## What was found on the way

- First version: the far ends as ordinary boundary nodes inside the container's layout, with the routes extended straight to the
  container's border. The sink of a leaving edge stands in the rank after its neighbour, not in the last rank, and the extension
  crossed the container (134 line-node hits and 194 container traversals at 462 nodes). The border ports have to come from the
  layout's own border nodes (the version built). 
- Cycles across containers: with the engine's own cycle break in the level above and the port sides chosen below, a backward edge
  was routed from the wrong side and through blocks ("passes through node", 781 times at 5775 nodes). The plan's cycle break fixes
  it: the level above gets every edge with the direction the plan chose, and the container below puts the port at the matching
  side (0 hits afterwards).
- The order hints on the far ends help: at 462 nodes 3050 against 3577 crossings (a single run each, 1 thread).

## Measurement (summary; the numbers and the setup are in the results file)

Synthetic package > dir > file > symbol, release, minimum of runs, Apple M3 under load 4 to 6:

| nodes | default ms | separate 1 thread | separate 8 threads | crossings | bends | area |
|---|---:|---:|---:|---|---|---|
| 2772 | 830 | 1628 | 543 | +42 % | +28 % | 0.29x |
| 11 781 | 6532 | 6796 | 2869 | +4.7 % | +27 % | 0.10x |
| 23 793 | 21 222 | 19 715 | 13 209 | -1.9 % | +27 % | 0.15x |

0 line-node hits, 0 geometry issues, every edge from its source to its target, identical drawings for 1 and 8 threads (also in
debug, `crates/runtime/tests/separate_containers.rs`), default fingerprints identical (15 views, release, threads 1 and 4). elk-rs
(`INCLUDE_CHILDREN`): 414, 3394 and 11 615 ms, bends 11 124, 47 134 and 95 406; `SEPARATE_CHILDREN` refuses the graph (edges across
the hierarchy). Of the 15 benchmark views 10 fall back (mixed axes), 1 falls back (free direction), 3 run (state-tcp, petri-net,
layerweave-code: bends +22 % on the last), 1 not measured.

Reading: the compositional layout is correct and parallel, and the inner levels scale with the threads (3.7x to 5.0x at 8), but
it is **not a factor ten** and it does **not pass the quality gate** (bends +27 % against the default, by `DEFAULT_OBJECTIVES`
bends come before length and area). The wall time at 8 threads is 1.5x to 2.3x better than the default; the root level (the
global part: about 4 000 edges between 51 package blocks at 24k) is 71 % of the wall at 24k and grows faster than the inner work
(84, 1283, 7910 ms), which is the Amdahl limit ADR 0036 named. On one thread the layout is 2x worse at 3k and equal from about 12k.

## Effects

- Toggle and patch: a patch is laid out as a whole today (the option does nothing for a layout that continues an earlier drawing;
  a diagnostic says so). The unit of work is the container with its border contract, as in ADR 0035: a toggle or patch that stays
  inside a container changes that container and every ancestor up to the root (their blocks' sizes change), and the root level
  is again the serial part. With the pieces cached by container content and contract, an untouched container is not laid out
  again; this is not built and not measured. The explicit ports make a container's result independent of the level above, which
  is what the cache needs; a change of a container's size moves its siblings (the level above is laid out again).
- Parallelism: only `parallel_map` in `crates/runtime`; the core function lays out one container. Identical output for any
  thread count (test, 1 against 8, debug and fast profile; the process-wide `set_import_threads` is a spike device, the import
  request has no thread count yet). Serial on WASM: the 1-thread column is what WASM gets (0.5x at 3k, 1.0x at 12k, 1.1x at 24k).
- Caching: not built. A container's result depends on its children, its edges (also those leaving it, as ports) and the sizes of
  its child blocks; a content hash of those is the key.
- Memory: the results of all containers are kept until the assembly (boxes and pieces of routes for every edge once per level it
  crosses); not measured.

## Differences from the brief

- The plan is not `abstract_routing`'s. `abstract_routing::build` needs the plans of all areas (ranks and order, `layered_plans`),
  and those come out of the whole placement (37 % of the time); only the plan itself is the cheap 5 %. A plan before placement
  needs its own layering and ordering, which is `separate::plan`. A global abstract plan with the quality of the default's is
  the main open point (crossings +42 % at 3k).
- The border ports of a container come from the layout of the container with the far ends outside it, not from fixed boundary
  nodes inside; the order of the far ends is imposed by `orderHints`, which the ordering takes where the far ends stand in one
  rank (not enforced otherwise).

## Fallbacks (diagnostic `separateContainers: off (reason); laid out as a whole`)

Mixed axes (container directions that differ from the root's) and free or allowed directions, strategies other than layered,
container routing, buses, pins, order hints, explicit ports, rows, edge and port labels, container sizing and collapsed sizes,
bundling, holding memberships, hub references, lifted edges (`liftEdges`, `levelOfDetail`, `communities`), memberships, an
unresolved edge, an edge at a container, and a layout that continues an earlier drawing.

## Open points

- Port sweep (step 5): the bends are +27 % because inner and outer segment meet at the port at different places; shifting the
  ports within the free room of the border, with no new layout, is the planned remedy. Not measured whether it closes the gap.
- A global plan of the quality of the default's (for the order of the ports and the side of the backward edges), to bring
  crossings to the default's at 3k and below.
- The root level: its cost is 9.4 s of 13.2 s at 24k with about 4 000 edges; the explicit ports are the case the routing pays for. Splitting
  the root by its connected components or routing it with the aggregate edges of the overview lens are candidates.
- Fixed cost per container (1.8 ms for a file of 8 nodes): small containers could be merged into their parent's layout (a size
  threshold), which would also remove one level of pieces for most edges.
- Quality gates: bends and crossings against the default and elk-rs on the same views, 0 hits; here bends fail (+27 %).
  The gate for an area that is 3x to 10x smaller than the default's is not defined (ADR 0016 names bends and crossings first).
- Patch, toggle and caching on the container results; the thread count in the import request; WASM measurement (serial).
- Measured on one synthetic form and three small real views, on a loaded machine; an idle machine and a real export (kept
  outside the repository) are needed before any claim.

## Round 2 (2026-12-04)

Details and numbers: the section "Round 2" of the [results file](../../benchmarks/results/separate-containers-20261203.md).

1. **Root level at 24k:** 7.8 s of the 12.3 s are the root's own layout, 35 % placement (with the dummies of the long edges) and 64 % routing
   (construction 2.6 s, abstract plan 1.4 s, growth 0.9 s); the stub nodes are not a separate cost. The assembly adds 1.4 to 1.7 s, serial.
2. **Global order:** `layout::ordered_plans` (the order-only placement and `hierarchical_sweep`, stopped before the placement with
   coordinates) gives ranks, the order of the border nodes (the order of the ports) and the edges the cycle break reverses. It costs 15 % to 20 % of the
   default's time (173 ms at 3k, 972 ms at 12k, 3.1 s at 24k), less than half of the placement's 37 %, and replaces the proxy plan. Crossings against round 1: -2.6 %
   (3k), +1.2 % (12k), +4.2 % (24k): no gain where it matters.
3. **No pipeline (`Variant::simple`):** ports on the child blocks (leaves get slots, blocks their own ports), columns from the ranks, channels with constrained
   left-edge colouring and two corridors, at most 2 bends (neighbouring columns) or 4. Valid (0 hits) and 4x to 4.3x faster than the default at 12k and 24k,
   but 2.4x to 4.2x the crossings and 2.2x the bends.
4. **Hybrid (`Variant::hybrid = (m, k)`):** a container with fewer than m children or more than k crossing edges per child is laid out in its parent's layout. The
   extreme (9, inf) reproduces the default drawing exactly. With the files separate and everything above absorbed, (0, 2): crossings +0.8 % to +4 %, bends +20 %,
   area 0.9x, time 1.0x to 1.2x (1 thread) and 0.7x to 0.9x (8 threads) of the default at 3k and 12k. The thresholds are chosen from the synthetic form
   (a file: 8 children, 0.9 crossing edges per child; a directory 2.8; a package 10); that is a property of this one form.
5. **Verdict:** none of the versions passes the quality gate against the default (bends +13 % at best), and none gives the factor ten; the compositional layout
   as built gives a factor of 1.5 to 2.3 on 8 threads (pipeline), 4 (simple, poor drawing) or about 1 (hybrid). The serial parts (global order 15 %,
   assembly 7 %, root layout) bound it. Open: the port sweep (not built), a root layout that does not route 4 000 long edges through the pipeline (the corridor router of
   `simple` at the root only, with the pipeline below), the assembly (`finish_routes` for all edges at once), a better track order for `simple` (its crossings), and an
   idle machine.

## Round 3 (2026-12-04): crossing edges bundled

Decision of the user: an edge-detail setting `crossingEdges` (provisional, `LayoutOptions`, omitted when unset): `lifted` (today's
`liftEdges`), `individual` (every edge on its own at every level, rounds 1 and 2), `bundled` (new) and `auto`. The layout does not depend on
the zoom or the viewport, only on the graph and the view state. Numbers: the section "Round 3" of the
[results file](../../benchmarks/results/separate-containers-20261203.md).

1. **Bundles.** An edge that crosses a container border belongs to the pair of children of the container where its ends part, in the
   direction of the layout (an edge the plan reverses joins the pair the other way round, so A to B and B to A share one bundle).
   `bundled`: every such pair is a bundle (edges between siblings are not); `auto`: a pair with at least `bundleFrom` edges (4 unless
   set). The bundle has one **trunk** at the level above (one edge between the two blocks, at the shared border ports) and in every
   container it crosses **one border port**; inside, each edge is routed from that port to its own node, through a junction node
   where the edges of the bundle end at different children (the junction is a small node inside the container; the stem joins the
   border port to it, the inner pieces leave it; the end of an inner piece is carried to the height of the stem's end when the route
   has a bend to take the jog, as in `localToggle`, else the jog is drawn). The whole edge is inner piece, trunk, inner piece in
   logical direction; every edge is complete and has its own route (edges of a bundle share the segments of the trunk).
2. **Plan.** `bundled` and `auto` (and `individual` with `localToggle`) use the proxy plan per level, with the pairs of children
   counted once (an opened container turns one edge into many and must not change the plan of the level above); the global order
   of round 2 (`ordered_plans`) is not used there (it depends on the whole view). Names break every tie.
3. **Local toggle.** The layout of a container is a pure function of its sub-graph (children, their results, its units of edges at
   the border, named by edge or by bundle). Its signature is a hash of that; a layout with `localToggle` leaves
   `Snapshot::separate_cache` (never serialized) with the named result of every container, and a `toggle` takes a container whose
   signature is unchanged from it and lays out the others. With a bundle's name stable across the toggle, the containers on the far
   side of a bundle are untouched when a container opens; with `individual` the edge ids change and they are laid out again. The
   drawing equals that of a layout of the new view without the cache (test). What stays: the containers above the toggled one, up
   to the root, are laid out again (their blocks change size), and the assembly of the whole snapshot is serial and O(edges); the
   push of `localToggle` (carry the routes of the level above through a shift map) is not built for this path.

Result of round 3 (numbers and setup in the results file; a loaded machine, minimum of 2 runs): with dependencies between packages `bundled` is 4.0x
(24k) and 3.9x (12k) faster than the whole layout on 8 threads (1.47x on one), with random cross edges 2.45x and 2.9x; round 2's pipeline was 1.7x to 1.85x. The
root of the random form has 1.24 edges per pair, so bundling saves little there; with dependencies 11. Valid geometry, 0 hits, complete edges, identical
for any thread count, but **the quality gate fails on bends** (+39 % to +64 % against the default, +23 % to +25 % against `individual`; crossings -8 % to +47 %).
`auto` default threshold `bundleFrom` 4 (measured at 2, 4, 8; a value of this graph form). Toggle: 744 of 744 toggles local in the three modes (0 % with edges across
containers today), 3x to 7x faster than the full separate layout where many containers are open, slower than the lifted push where few are. Open: bends at
junctions and ports, push of the ancestors and incremental assembly for the toggle, the global order with bundles, an idle machine.

## Round 4 (2026-12-04): bends at ports, carry for the toggle

Numbers and setup: the section "Round 4" of the [results file](../../benchmarks/results/separate-containers-20261203.md).

1. **Bends.** Where they are: in the pieces inside the containers (the trunk at the root is the same in `individual` and `bundled`); the bundled excess is about one bend per piece per
   level, and a piece with a junction costs what one without does plus a jog for every branch that does not run straight on from the stem. Built: `insideBorders` (internal option: in the layout of a container the far ends are
   stand-ins, so a border node follows only its inside neighbour; -1 % bends) and `absorb_border_jog` (a unit that ends at one child takes its port along the border onto the line of its first leg when the step and its two bends
   go and the new stretch is free; frame-local, cached with the container). `individual`: bends +31 % to +10.4 % against the default at 3k, 12k and 24k, `bundled` +61 %/+64 % to +53 %/+57 %, `auto` +50 % to +52 %; layerweave-code
   `bundled` +80 % to +30 %. Tried and left out: the order of the ports blended with the inside children's places (0.5 % at most), the stem of a junction moved onto the lane of the branch with most edges (no gain, line-node hits with large
   jogs), the stem's weight (the layering ignores weights). **The gate is not passed**: `individual` misses the tolerance by 0.4 points in bends and has +4 % to +28 % crossings; `bundled` has +50 % to +57 % bends. A single port per unit forces a jog (two bends) per member of every
   branch that does not run straight on, at every level at which the bundle fans out; the jog could coincide with the one at the child's port only with a tap per child along the stem (the children's ranks are not known before the layout) or members
   that share the stem's lane. The lane change at every border (the whole layout aligns it from the outside in, `border_alignment`) would need a top-down pass over the finished containers.
2. **Carry (`carryToggle`, provisional option, off).** With `separateContainers`, `localToggle` and `bundled`/`auto`, a container whose edges and ports are those of the earlier layout (`CachedContainer::structure`: the sub-graph without
   the children's sizes, the places of their ports, and the weights and kinds of the edges) and in which only one child changed its size is pushed instead of laid out: the boxes right of and below the child move on by its growth (a smaller child closes
   them up when nothing overlaps and no route folds), the routes follow by the same separable monotone map as the lifted view's push, the ends at the child are attached to its new ports. It declines to a layout of the container when a route would
   run through a box, an end misses its port, boxes would overlap or two children changed. The drawing is not the one a layout of the new view draws, so the guarantee of round 3 holds only without the option; the carried drawing is gated by the
   criteria 1 to 3 and by bends and crossings against the full layout of the same view: bends equal, crossings 1.000 to 1.056, 0 hits and 0 geometry issues in 864 toggles. Toggle at 12k with dependencies, collapsed and open1: 29 ms against 93 ms without the carry and
   441 ms for the full separate layout (the lifted push: 3.6 and 12 ms, on a view that draws aggregated edges); everything open: 337 against 408 and 4147 ms. A toggle of a top-level package lays the root out (its own edges change).
3. **Geometry check per container.** The check of a layout is the union of the checks of every container with its children (nested by construction), cached with the container: 260 of the 390 ms of the assembly at 12k with everything open.
4. **Not built:** incremental assembly (the push changes the absolute coordinates of every edge that passes a moved container, `finish_routes` is O(E)), a carry for `individual` (its edge ids change with the view), a root that survives the toggle of a top-level package,
   taps or a bus for the junctions, a top-down lane pass, a measurement on an idle machine.


## Round 5 (2026-12-05): `individual` in the order of the global plan

Numbers and setup: the section "Round 5" of the [results file](../../benchmarks/results/separate-containers-20261203.md).

1. **Cause of the crossings.** The excess crossings of `individual` were at the root: a container's layout decided the order of its border nodes (and so of its ports) by the inside, because its far ends are stand-ins connected only to it, so the order of the ports did not follow the
   global plan, which the level above had assumed (37 % of the pairs of ports inverted).
2. **Built.** `plan_global` keeps the ranks of every area; `LayoutOptions::given_order` (internal, not serialized) gives them to the container's layout, which, after the ordering and after the hierarchical sweep, puts the nodes of each group in the plan's order in the places they hold
   (`placement_order::follow_group`; dummies and border nodes have the same names in both layouts), and the stand-ins of the far ends too. Besides, `follow_hints` applies a chain of order hints in chain order (it applied them in the order of the ids). Cached with the container.
3. **Result.** `individual` against the default at 3k/12k/24k with dependencies: bends +3.0 %/+3.3 %/+2.8 % (round 4: +10.4 %), crossings +6.7 %/+4.9 %/+2.4 % (+28 %/+16 %/+3.7 %), no hits, identical for any thread count; the random form +1.1 %/+0.5 % bends at 12k/24k, crossings -0.6 %/-0.9 %, but +11.3 %
   crossings at 3k. The gate is passed except for criterion 4 (shared lines: 0 at 3k with dependencies, 1 to 26 elsewhere; most at the root, from the router's track assignment). layerweave-code: bends -9.7 %, crossings equal.
4. **Carry for `individual`:** not possible (the edges of all ancestors change with the aggregation). **Incremental assembly:** not built; the measured split is in the results file (`finish_routes` 100 ms, `prepare` 54 ms, signature hashing at 12k with everything open); the copy of the routes is gone.
5. **Environment:** the core crates read no environment variable any more (`SEPARATE_STRUCT_DEBUG`, `SEPARATE_SIGDEBUG`, `SEPARATE_ASM`, `SEPARATE_CARRY_DEBUG` removed); the example drivers keep theirs.
