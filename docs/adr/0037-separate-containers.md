# ADR 0037: Separate containers (compositional layout per container)

Date: 2026-12-03.
Status: proposed (draft after a spike). Built as a spike behind `LayoutOptions::separateContainers` (provisional, off; omitted
when off). No default changes.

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
