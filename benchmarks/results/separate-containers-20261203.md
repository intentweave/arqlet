# `separateContainers` spike: every container laid out on its own (2026-12-03)

Measurement of the spike behind `LayoutOptions::separateContainers` ([ADR 0038](../../docs/adr/0038-separate-containers.md),
provisional, off). Rows: [`separate-containers-20261203.jsonl`](./separate-containers-20261203.jsonl) (one JSON line per
size, mode and run set; the elk-rs rows are at the end).

## Setup

- Machine: Apple M3 (4 performance + 4 efficiency cores, 8 logical CPUs), 16 GB, macOS (Darwin 25.0.0); Rust 1.99.0; Node 24.21.0.
- Revision: `22ad3a0` (origin/main) plus the commits of branch `separate-containers` (the driver, the option, the module
  `crates/layout/src/separate.rs`).
- Build: `cargo build -j 4 --release -p arqlet-runtime --features benchmark-timings --example separate_containers` (release,
  thin LTO, native; the feature only adds clock reads). Default `LayoutOptions` except the option under test (single pass).
- Load: **the machine was shared** (other agents building and testing). The 1-minute load average is in every row (`load1`):
  4.1 to 5.6 for the synthetic rows, 4.5 to 10 for the views. Every time is the **minimum over the runs** (3k: 5, 12k: 3, 24k: 2,
  views: 5). The `containerWorkMs` of the 8-thread rows (the sum of the containers' own times) is 1.6 to 1.9 times that of the
  1-thread rows (memory bandwidth, efficiency cores, other load), so the 8-thread wall times are pessimistic and noisy.
- Graph: the synthetic form of `border_contract` (package > dir(5) > file(5) > symbol(8), 231 nodes per package, 1.5 edges per
  leaf, 70 % inside a file, 15 % inside a package, 15 % across, seed 1): requested 3000, 12000, 24000 give 2772, 11781 and
  23793 nodes (whole packages). Laid out directly (the import's view limit is 10 000 nodes). The 15 views: the benchmark
  datasets at limit 100 through the import (`import_graph_counted`), as in `benchmarks/run.sh`.
- Commands (from the worktree):
  `target/release/examples/separate_containers synthetic N RUNS 8` and
  `target/release/examples/separate_containers file benchmarks/datasets/NAME.json 100 5 8`; elk-rs:
  `ELK_MODULES=<arqlet checkout>/benchmarks/eval/node_modules node elkref.mjs g<N>.json 2` (the pinned `@openedges/elk-layout`
  through `benchmarks/eval/elk-adapter.mjs`, a wrapper that sets `elk.hierarchyHandling`; graph written by
  `SEPARATE_DUMP=path` of the driver). Metrics: `arqlet_layout::published_metrics` (bends and crossings as the engine counts
  them: direction changes and proper crossing points between edges without a common node; area is width times height).
- Default path unchanged: the 15 default fingerprints (`fingerprints-20261202-default-0.13.0.jsonl`, release, `bench`,
  threads 1 and 4): `summary: identical 15` (`benchmarks/fingerprint_compare.py`).

## Synthetic form: default against separate containers

| nodes / edges | mode | layout ms (min) | crossings | bends | area (units^2) | line-node hits | container traversals |
|---|---|---:|---:|---:|---:|---:|---:|
| 2772 / 3300 | default | 830 | 29 831 | 11 078 | 2.56e10 | 0 | 0 |
| | separate, 1 thread | 1628 (1.96x) | 42 277 (+42 %) | 14 210 (+28 %) | 7.5e9 (0.29x) | 0 | 0 |
| | separate, 8 threads | 543 (0.65x) | same | same | same | 0 | 0 |
| | elk-rs, INCLUDE_CHILDREN | 414 | not counted | 11 124 | 5.6e9 (bounding box) | | |
| 11 781 / 13 957 | default | 6532 | 463 901 | 48 750 | 1.57e12 | 0 | 0 |
| | separate, 1 thread | 6796 (1.04x) | 485 532 (+4.7 %) | 61 858 (+27 %) | 1.58e11 (0.10x) | 0 | 0 |
| | separate, 8 threads | 2869 (0.44x) | same | same | same | 0 | 0 |
| | elk-rs, INCLUDE_CHILDREN | 3394 | not counted | 47 134 | 1.23e11 (bounding box) | | |
| 23 793 / 28 149 | default | 21 222 | 1 907 057 | 98 938 | 4.21e12 | 5 | 9 |
| | separate, 1 thread | 19 715 (0.93x) | 1 871 815 (-1.9 %) | 125 780 (+27 %) | 6.19e11 (0.15x) | 0 | 0 |
| | separate, 8 threads | 13 209 (0.62x) | same | same | same | 0 | 0 |
| | elk-rs, INCLUDE_CHILDREN | 11 615 | not counted | 95 406 | 4.04e11 (bounding box) | | |

Every separate row: 0 geometry issues, 0 sibling and cross-branch overlaps, every edge present and running from the box of its
source to the box of its target (cycles, parallel edges and self-loops are in the unit tests), and the 1-thread and 8-thread
drawings equal byte for byte (`identicalAcrossThreads`, the whole serialized snapshot, in every row). The default has 5 line-node
hits and 9 container traversals at 23 793 nodes; the separate layout has none there.
elk-rs `SEPARATE_CHILDREN` did not run: it refuses a graph with edges across the hierarchy (`UnsupportedGraphException: The
source of edge e1102 could not be found in the current layout scope`), which is the form of every graph here. The rows above are
`INCLUDE_CHILDREN` (the adapter's default for a uniform direction).

### Where the time goes (separate, ms, the minimum run; `phases.levelsMs` of the rows)

| nodes | threads | files | dirs | packages | root | prepare + plan + assemble | sum of the containers' own times |
|---|---|---:|---:|---:|---:|---:|---:|
| 2772 | 1 | 732 | 368 | 386 | 84 | 57 | 1565 |
| 2772 | 8 | 190 | 87 | 126 | 86 (16 % of the wall) | 54 | 2932 |
| 11 781 | 1 | 2418 | 1344 | 1312 | 1283 | 435 | 6341 |
| 11 781 | 8 | 563 | 292 | 287 | 1292 (45 % of the wall) | 431 | 10 178 |
| 23 793 | 1 | 4872 | 2695 | 2723 | 7910 (40 % of the wall) | 1507 | 18 166 |
| 23 793 | 8 | 1008 | 538 | 522 | 9371 (71 % of the wall) | 1759 | 25 673 |

The root level is the serial part: 51 package blocks with about 4 000 edges between them at 24k (15 % of 28 149), and its cost grows faster than
the rest (84, 1283, 7910 ms). The inner levels shrink with the thread count (3.7x to 5.0x at 8 threads, with the work inflated
by 1.6 to 1.9x by contention); the root and the assembly do not. On one thread the separate layout takes 1.96x (3k), 1.04x (12k)
and 0.93x (24k) of the default's time: an edge across several containers is laid out once in every level it crosses, and every
container pays the fixed cost of a layout (the 300 files of the 3k graph take 1.8 ms each). The gain on one thread comes from
the exponent, as the ADR 0036 analysis said, and appears from about 12k nodes.

## The 15 benchmark views (limit 100, import, ms, minimum of 5)

| view | nodes | outcome | default ms | separate ms (1 / 8 threads) | crossings (default / separate) | bends | area |
|---|---:|---|---:|---|---|---|---|
| cloud-architecture, activity-order, deployment-cluster, state-order, workflow-dag, arqlet-pipeline, org-chart, uml-class, bpmn-pools, network-vlan | 11 to 104 | fallback: mixed axes (container directions differ) | | = default | = | = | = |
| er-diagram | 44 | fallback: a free direction | 1.6 | 1.1 / 1.1 | = | = | = |
| state-tcp | 11 | separate (flat, no container) | 0.9 | 0.9 / 0.9 | 0 / 0 | 26 / 26 | = |
| petri-net | 24 | separate | 3.3 | 3.7 / 3.6 | 32 / 17 | 84 / 82 | 1.39e6 / 1.73e6 |
| layerweave-code (124 view nodes of 2263) | 124 | separate (all containers `lr`) | 44.2 | 131 / 76 | 20 / 22 | 744 / 908 (+22 %) | 2.91e7 / 3.48e7 (+20 %) |
| synthetic-2k | 2286 | not measured: the default import did not finish within 120 s in this driver | | | | | |

Ten of the fifteen views declare container directions that differ from the root's, one a free direction: they fall back with the
diagnostic line `separateContainers: off (mixed axes); laid out as a whole` (the output is the default's, byte for byte as the
option is not part of the algorithm there). The small views that run are 3 to 40 ms by default and are not a use for the option:
the separate layout is slower there (fixed cost per container).

## Reading

- Correct: valid geometry, all edges in logical direction, 0 line-node hits, identical for 1 and 8 threads, defaults unchanged.
- Time: 8 threads give 1.5x (3k), 2.3x (12k) and 1.6x (24k) over the default on this loaded machine; one thread gives 0.5x,
  0.96x and 1.08x. Not the 4x to 8x of ADR 0036 (estimate): the serial root grows to 70 % of the wall at 24k, and the inner
  work is as large as the default's because edges are laid out once per level they cross.
- Quality: bends +27 % (the extra bends are at the ports: every port is a place where the inner and the outer route meet, which
  the planned port sweep would straighten); crossings +42 % at 3k, +4.7 % at 12k, -1.9 % at 24k (the order of the ports comes
  from the cheap plan); area 3x to 10x smaller than the default's (the separate layout packs every container to its content;
  this is a property of the separate layout, not of the ports) and comparable to elk-rs's bounding box (+28 % at 12k, +53 % at 24k).
  By the project's order (bends before length) the layout does not pass the quality gate (bends +27 %).

# Round 2 (2026-12-04): root breakdown, global order, no pipeline, hybrid

Same machine and driver; revision `b0d78bf` (merge of origin/main) plus the round 2 commit. Load 1.5 to 3 during these runs
(lower than round 1); minimum of 2 runs (3k: 2, 12k: 2, 24k: 2), the views 5. Rows: [`separate-containers-20261204.jsonl`](./separate-containers-20261204.jsonl).
Default fingerprints (15 views, release, threads 1 and 4) identical after the changes. Versions of the layout of a container
(`separate::Variant`): **pipeline** = the layout pipeline per container as in round 1, but with the order and the cycle break
of the global order (step 2); **simple** = no pipeline, ports on the blocks, channel routing (step 3); **hybrid (m, k)** =
a container with fewer than m children, or more than k edges across its border per child, is laid out in its parent's layout
(step 4); the default of the option is **pipeline**.

## 1. The root level at 24k (round 1 version, 8 threads, 7.8 s of 12.3 s)

| part of the root's own layout | ms | share of the root |
|---|---:|---:|
| placement (layering, ordering, placement, dummies of the long edges) | 2701 | 35 % |
| routing, of which: abstract plan 1409, growth 941, construction 2589, port resolution 32, finalization 37 | 5007 | 64 % |
| building the graph of the level, cutting the routes | 8 | 0.1 % |

The 51 package blocks have about 4 000 edges between them, nearly all spanning several columns; the root is the cost of
placing and routing those long edges (each is a chain of dummies through every rank it crosses), not of the stub nodes (the far
ends are 2 x 2 nodes, one per edge, which is the same count of dummies). The assembly of the whole drawing (`placed_snapshot`,
`finish_routes`: boundary crossings and resolved ports for all edges) is a further 1.4 to 1.7 s outside the containers, serial;
prepare and the proxy plan 0.1 s. The counters do not split the ordering from the placement.

## 2. Global order instead of the plan per level

`hierarchy_order::hierarchical_sweep` runs inside the layout after an order-only placement; `ordered_plans` stops there (no
placement with coordinates, growth, routing). Its plans give per container the ranks, the border nodes and their order (the
order of the ports), and the links the cycle break reversed (the edges that run against the flow).

| nodes | the pass alone (ms) | default layout (ms) | share |
|---|---:|---:|---:|
| 2772 | 173 | 858 | 20 % |
| 11 781 | 972 | 6120 | 16 % |
| 23 793 | 3110 | 20 497 | 15 % |

(Round 1's placement was 37 % of the default; the pass is the order-only placement plus the sweep, 5 runs, so not "5 %" as
the abstract plan alone, but less than half of the placement.) Crossings of the pipeline version against round 1:
3k 41 191 against 42 277 (-2.6 %), 12k 491 452 against 485 532 (+1.2 %), 24k 1 950 220 against 1 871 815 (+4.2 %). The global order does not improve the
result where it matters (large views): the order inside a container is laid out again by the pipeline of the container.
Crossings against the default: +38 % (3k), +5.9 % (12k), +2.3 % (24k).

## 3. No pipeline: ports on the blocks, channel routing (`simple`)

The ranks and order are those of the global order, the columns are stacked and centred, the ports are slots on the children,
the routing is by channels with constrained left-edge colouring (a stub inside another segment's interval is not crossed where
the constraints allow) and corridors above and below for every edge that does not go to the next column: at most 2 bends for
an edge between neighbouring columns, 4 otherwise. Valid in every row: 0 line-node hits, 0 container traversals, 0 geometry issues,
identical for 1 and 8 threads, every edge from its source to its target.

## 4. Hybrid

Thresholds measured at 2772 nodes (a file has 8 children and about 0.9 edges across its border per child, a directory 5 children
and about 2.8, a package 5 and about 10): (9, inf) absorbs all but the root and reproduces the default drawing exactly
(29 831 / 11 078 / area equal), which checks the machinery; (0, 2) and (6, 3) are the same (files separate, directories and
packages absorbed); (0, 1) as well absorbs some files.

## 5. Summary (ms = minimum wall time; quality against the default of the same run set)

| nodes | version | 1 thread | 8 threads | crossings | bends | area | hits / traversals |
|---|---|---:|---:|---|---|---|---|
| 2772 | default | 858 | | 29 831 | 11 078 | 2.56e10 | 0 / 0 |
| | round 1 (proxy plan, pipeline) | 1628 | 543 | +42 % | +28 % | 0.29x | 0 / 0 |
| | pipeline, global order | 1397 | 516 | +38 % | +29 % | 0.23x | 0 / 0 |
| | simple | 231 | 223 | 4.2x | 2.2x | 0.04x | 0 / 0 |
| | hybrid (0, 2) | 1034 | 620 | +4.1 % | +20 % | 0.90x | 0 / 1 |
| | hybrid (0, 1) | 1050 | 781 | +2.7 % | +14 % | 0.82x | 0 / 0 |
| 11 781 | default | 6120 | | 463 901 | 48 750 | 1.57e12 | 0 / 0 |
| | round 1 | 6796 | 2869 | +4.7 % | +27 % | 0.10x | 0 / 0 |
| | pipeline, global order | 7482 | 3605 | +5.9 % | +28 % | 0.08x | 0 / 0 |
| | simple | 1481 | 1470 | 2.6x | 2.2x | 0.004x | 0 / 0 |
| | hybrid (0, 2) | 6520 | 4665 | +3.3 % | +20 % | 0.92x | 0 / 0 |
| | hybrid (0, 1) | 6461 | 5312 | +4.1 % | +13 % | 0.90x | 0 / 0 |
| 23 793 | default | 20 497 | | 1 907 057 | 98 938 | 4.21e12 | 5 / 9 |
| | round 1 | 19 715 | 13 209 | -1.9 % | +27 % | 0.15x | 0 / 0 |
| | pipeline, global order | 20 086 | 12 257 | +2.3 % | +28 % | 0.11x | 0 / 0 |
| | simple | 4764 | 4714 | 2.4x | 2.2x | 0.003x | 0 / 0 |
| | hybrid (0, 2) | 18 032 | 29 489 (see below) | +0.8 % | +20 % | 0.97x | 1 / 3 |

- **simple** is 4.3x faster than the default at 24k and 4.1x at 12k, and the time is almost all the global order (3.0 of 4.7 s at 24k) and the
  assembly (1.5 s); the containers themselves take 0.13 s in total. It is also the version with the worst drawing: 2.4x to 4.2x the crossings,
  2.2x the bends. Its area is tiny because nothing is grown for channels of long edges, and it is not comparable in the way the
  default's is (its blocks are packed without space between the nodes beyond 24 units).
- **hybrid** keeps crossings within 4 % and bends 13 % to 20 % above the default, with an area near the default's, and is 1.0x to 1.2x
  of the default's time on one thread and 0.7x to 0.9x on 8 threads at 3k and 12k. The 8-thread time at 24k (29.5 s, root 19.7 s
  against 8.9 s on one thread) is an outlier I cannot explain (the root is one serial job; memory pressure or the machine; not repeated);
  the 1-thread minimum is the figure to read.
- **None passes the quality gate against the default** (bends before crossings: +13 % at best); the closest, hybrid (0, 1), costs its time advantage.

## 15 views (limit 100, import, default variant: pipeline, global order)

3 run (state-tcp, petri-net, layerweave-code) and 11 fall back (10 mixed axes, 1 free direction); synthetic-2k is not measured (the
default import does not finish in 120 s in this driver). Unchanged by round 2: mixed axes are the case none of the versions handles.
petri-net equals the default drawing (32 crossings, 84 bends, same area), layerweave-code (124 view nodes) has bends 1002 against 744 (+35 %),
crossings 22 against 20, and takes 3x the time (246 against 82 ms under load 3).

Note on the rows: the 3k rows of the jsonl were stored in a second run under load 13.8 (default 775 ms, pipeline 2501 / 1046 ms); their quality values are identical to the table, their times are not (the table has the first runs at load 2.4 to 3.2, printed by the driver and not stored). The 12k, 24k and view rows are the stored runs of the table.

# Round 3 (2026-12-04): crossing edges bundled, `auto`, local toggle

## Quality gate for bundled edges (defined before the measurements of this round)

The drawing of `bundled` and `auto` is judged on the **composed individual edges**: each logical edge is its inner piece, the
trunk and the inner piece (joined at the shared ports), as the snapshot's `routes` hold them; a trunk counts once for every edge
that runs on it. Measured with `arqlet_layout::published_metrics` on that snapshot, against the whole-layout default of the same graph
and against the round 2 pipeline (`individual`):

1. valid geometry: 0 geometry issues, 0 sibling and cross-branch overlaps;
2. every edge complete and in logical direction: a route for every edge, its first point on the box of its source and its last on
   the box of its target (1 unit of slack), orthogonal segments only;
3. 0 line-node hits and 0 container traversals;
4. no unintended sharing: `shared_line_pairs` is 0 for `individual` and at most the number of pairs of edges that belong to
   one bundle for `bundled` (the intended sharing of a trunk; a pair outside a bundle that shares a segment is a violation);
5. bends (counted first, by `DEFAULT_OBJECTIVES`) and crossings of the composed edges: **strict** pass is not above the default's,
   **tolerant** pass is at most 10 % above it for both. Area and time are reported, not gated (the area is 0.1x to 0.3x of the default's
   in this layout, see round 1).

Where one criterion fails the mode does not pass the gate; the numbers are reported either way.
