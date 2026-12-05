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

## Setup of round 3

- Machine: Apple M3 (8 logical CPUs), macOS (Darwin 25.0.0); Rust 1.99.0; Node 24.21.0. Revision: `848e0ad` (branch `separate-containers`, merged with
  `origin/main` at `cc152e6`) plus the driver change that adds `sharedLinePairs` and `bundlePairs` to the rows. Build: release, thin LTO, native,
  `--features benchmark-timings` (the driver), `cargo build -j 4 --release -p arqlet-runtime --example separate_containers --example toggle_declines`.
- Load: **the machine was shared and heavily loaded** (1-minute load 14 to 34 during the sweep of the table, 17 to 90 during builds; `load1` is in
  every row). All times are the minimum of 2 runs (views 2, toggles one measurement each, medians over the toggles). Times are pessimistic and
  noisy; the ratios inside one run set are the figures to read. Not an idle-machine result.
- Graphs (seed 1): the synthetic form of rounds 1 and 2 (`synthetic`: package > dir(5) > file(5) > symbol(8), 1.5 edges per leaf, 70 % inside a
  file, 15 % in a package, 15 % to a random leaf anywhere) at 2772, 11 781 and 23 793 nodes, and a second form of this round (`synthetic-dep`): the
  same, but the 15 % across go to one of 4 fixed other packages of the source's package (a package depends on a few others, with many edges along each
  dependency, as in a code base). The 15 benchmark views at limit 100 (`import_graph_counted`).
- Options: defaults except `separateContainers` and the row's `crossingEdges`/`bundleFrom`; `round2-individual` = `separateContainers` alone (global
  order, every edge on its own), `hybrid-0-2` = round 2 hybrid, `bundled`, `auto-K` = `crossingEdges: auto, bundleFrom: K`. `bundled` and `auto` use the proxy plan
  per level (the global order depends on the whole view). Threads 1 and 8; the drawing is identical for 1 and 8 threads in every row (`identicalAcrossThreads`).
- Rows: `separate-containers-20261204-round3.jsonl` (time and quality), `-round3-views.jsonl`, `-round3-gate.jsonl` (shared pairs), `-round3-toggles.jsonl`
  (one line per toggle), `separate-containers-pairs-20261204.jsonl` (container pairs). Default fingerprints: 15 views, release, threads 1 and 4, `identical 15`.

## Step 2: container pairs against crossing edges

Directed pairs of children of the level where the ends part (`SEPARATE_PAIRS=1`, rows in `separate-containers-pairs-20261204.jsonl`):

| graph | edges | crossing edges | pairs (directed) | root level: edges / pairs | pairs with at least 2 / 4 / 8 edges |
|---|---:|---:|---:|---|---|
| synthetic 2772 | 3300 | 1044 | 422 | 514 / 127 | 247 / 99 / 3 |
| synthetic 11 781 | 13 957 | 4505 | 2722 | 2239 / 1483 | 1134 / 144 / 3 |
| synthetic 23 793 | 28 149 | 9110 | 6144 | 4634 / 3742 | 1914 / 253 / 0 |
| synthetic-dep 2772 | 3294 | 1065 | 333 | 551 / 48 | 179 / 78 / 44 |
| synthetic-dep 11 781 | 14 006 | 4541 | 1391 | 2361 / 204 | 760 / 313 / 181 |
| synthetic-dep 23 793 | 28 149 | 9112 | 2809 | 4710 / 412 | 1541 / 632 / 373 |

Finding: in the random form (rounds 1 and 2) the root has 1.24 edges per pair (4634 edges, 3742 pairs at 23 793 nodes: 103 packages, not 51), so bundling
saves little there; with dependencies the root has 11 edges per pair (4710 edges, 412 pairs). Of the 15 views, 8 have crossing edges at all
(workflow-dag 125 edges in 15 pairs, layerweave-code 114 in 13, org-chart 82 in 43, deployment-cluster 49 in 13, ...) and 7 have none; most of them fall back
(mixed axes) anyway.

## Step 6: time and quality (minimum of 2 runs; quality against the whole-layout default of the same run)

### synthetic-3000 nodes 2772
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | bundles/edges |
|---|---:|---:|---:|---|---|---|---|---|
| default | 1028.9 | | | 29831 | 11078 | 2.56e+10 | 0/0 | |
| round2-individual | 1721.0 | 686.8 | 1.50x | 41191 (+38.1%) | 14304 (+29.1%) | 0.23x | 0/0 | 0/0 |
| hybrid-0-2 | 1237.2 | 706.1 | 1.46x | 31061 (+4.1%) | 13268 (+19.8%) | 0.9x | 0/1 | 0/0 |
| bundled | 1057.5 | 315.9 | 3.26x | 43834 (+46.9%) | 17232 (+55.6%) | 0.29x | 0/0 | 270/1044 |
| auto-2 | 1066.1 | 309.3 | 3.33x | 43166 (+44.7%) | 17210 (+55.4%) | 0.278x | 0/0 | 181/955 |
| auto-4 | 1093.6 | 324.7 | 3.17x | 42743 (+43.3%) | 16956 (+53.1%) | 0.29x | 0/0 | 124/813 |
| auto-8 | 1249.6 | 368.9 | 2.79x | 46283 (+55.2%) | 15756 (+42.2%) | 0.24x | 0/0 | 37/366 |
### synthetic-dep-3000 nodes 2772
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | bundles/edges |
|---|---:|---:|---:|---|---|---|---|---|
| default | 808.3 | | | 38514 | 11096 | 1.98e+10 | 0/0 | |
| round2-individual | 1551.4 | 619.6 | 1.30x | 49024 (+27.3%) | 14564 (+31.3%) | 0.24x | 0/0 | 0/0 |
| hybrid-0-2 | 1153.2 | 713.1 | 1.13x | 41064 (+6.6%) | 13428 (+21.0%) | 0.886x | 0/0 | 0/0 |
| bundled | 967.2 | 300.7 | 2.69x | 41530 (+7.8%) | 18198 (+64.0%) | 0.216x | 0/0 | 236/1065 |
| auto-2 | 983.3 | 344.8 | 2.34x | 41944 (+8.9%) | 18212 (+64.1%) | 0.216x | 0/0 | 150/979 |
| auto-4 | 1026.4 | 412.4 | 1.96x | 43612 (+13.2%) | 17926 (+61.6%) | 0.24x | 0/0 | 88/820 |
| auto-8 | 1174.1 | 351.1 | 2.30x | 40127 (+4.2%) | 17024 (+53.4%) | 0.246x | 0/0 | 37/557 |
### synthetic-12000 nodes 11781
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | bundles/edges |
|---|---:|---:|---:|---|---|---|---|---|
| default | 7345.7 | | | 463901 | 48750 | 1.57e+12 | 0/0 | |
| round2-individual | 8702.2 | 4418.0 | 1.66x | 491452 (+5.9%) | 62260 (+27.7%) | 0.0822x | 0/0 | 0/0 |
| hybrid-0-2 | 7223.1 | 5462.9 | 1.34x | 479040 (+3.3%) | 58318 (+19.6%) | 0.924x | 0/0 | 0/0 |
| bundled | 6466.5 | 2497.6 | 2.94x | 504033 (+8.7%) | 69284 (+42.1%) | 0.133x | 0/0 | 1899/4505 |
| auto-2 | 6410.0 | 2110.1 | 3.48x | 497674 (+7.3%) | 69248 (+42.0%) | 0.131x | 0/0 | 1153/3759 |
| auto-4 | 6355.6 | 2498.2 | 2.94x | 498331 (+7.4%) | 66808 (+37.0%) | 0.118x | 0/0 | 387/1931 |
| auto-8 | 6756.0 | 2881.2 | 2.55x | 485350 (+4.6%) | 62524 (+28.3%) | 0.0929x | 0/0 | 22/189 |
### synthetic-dep-12000 nodes 11781
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | bundles/edges |
|---|---:|---:|---:|---|---|---|---|---|
| default | 5285.1 | | | 382313 | 47750 | 2.29e+11 | 1/0 | |
| round2-individual | 7057.1 | 3067.0 | 1.72x | 433631 (+13.4%) | 62444 (+30.8%) | 0.194x | 0/0 | 0/0 |
| hybrid-0-2 | 5718.2 | 3874.0 | 1.36x | 396960 (+3.8%) | 57658 (+20.7%) | 0.982x | 1/5 | 0/0 |
| bundled | 4401.6 | 1366.2 | 3.87x | 352726 (-7.7%) | 76952 (+61.2%) | 0.327x | 0/0 | 1000/4541 |
| auto-2 | 4411.3 | 1367.3 | 3.87x | 353540 (-7.5%) | 76960 (+61.2%) | 0.326x | 0/0 | 654/4195 |
| auto-4 | 4499.3 | 1380.4 | 3.83x | 352415 (-7.8%) | 76302 (+59.8%) | 0.336x | 0/0 | 452/3692 |
| auto-8 | 4901.2 | 1471.9 | 3.59x | 387749 (+1.4%) | 72756 (+52.4%) | 0.373x | 0/0 | 188/2320 |
### synthetic-dep-24000 nodes 23793
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | bundles/edges |
|---|---:|---:|---:|---|---|---|---|---|
| default | 14241.7 | | | 1385501 | 95478 | 6.17e+11 | 9/11 | |
| round2-individual | 15705.0 | 7714.0 | 1.85x | 1430971 (+3.3%) | 124768 (+30.7%) | 0.176x | 0/0 | 0/0 |
| hybrid-0-2 | 12956.6 | 9318.7 | 1.53x | 1421015 (+2.6%) | 115414 (+20.9%) | 0.941x | 13/38 | 0/0 |
| bundled | 9712.7 | 3573.5 | 3.99x | 1352440 (-2.4%) | 153258 (+60.5%) | 0.553x | 0/0 | 2056/9112 |
| auto-2 | 9707.0 | 3524.3 | 4.04x | 1351315 (-2.5%) | 153308 (+60.6%) | 0.553x | 0/0 | 1345/8401 |
| auto-4 | 9944.4 | 3593.4 | 3.96x | 1349194 (-2.6%) | 151654 (+58.8%) | 0.529x | 0/0 | 895/7273 |
| auto-8 | 10623.1 | 3767.0 | 3.78x | 1476696 (+6.6%) | 144746 (+51.6%) | 0.568x | 0/0 | 394/4739 |
### synthetic-24000 nodes 23793
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | bundles/edges |
|---|---:|---:|---:|---|---|---|---|---|
| default | 21161.5 | | | 1907057 | 98938 | 4.21e+12 | 5/9 | |
| round2-individual | 20621.7 | 12703.1 | 1.67x | 1950220 (+2.3%) | 126292 (+27.6%) | 0.109x | 0/0 | 0/0 |
| hybrid-0-2 | 19111.5 | 15202.8 | 1.39x | 1922869 (+0.8%) | 118604 (+19.9%) | 0.974x | 1/3 | 0/0 |
| bundled | 16587.3 | 8620.7 | 2.45x | 1901478 (-0.3%) | 137722 (+39.2%) | 0.192x | 0/0 | 4743/9110 |
| auto-2 | 16320.7 | 8342.2 | 2.54x | 1900908 (-0.3%) | 137844 (+39.3%) | 0.192x | 0/0 | 2102/6469 |
| auto-4 | 19096.7 | 11069.2 | 1.91x | 1879055 (-1.5%) | 133340 (+34.8%) | 0.16x | 0/0 | 579/2948 |
| auto-8 | 18416.8 | 10446.4 | 2.03x | 1877133 (-1.6%) | 126840 (+28.2%) | 0.15x | 0/0 | 36/301 |

(`area` is the bounding box against the default's; `hits/trav` are line-node hits and container traversals; `bundles/edges` are the bundles and the edges in them,
singletons included for `bundled`; the default's own hits at 24k are the 5 to 9 of round 1.)

Where the time goes at 24k, 8 threads (ms): `synthetic-dep`, round 2 individual: plan 1566, root 2424, inner levels 2134, assembly 1463, total 7714; `bundled`: plan 32 (the proxy
plan instead of the global order), root 266, inner 1661, assembly 1489, total 3574. `synthetic` (random): individual: plan 3199, root 5747, inner 2182, assembly 1446, total 12 703;
`bundled`: plan 34, root 4926, inner 2074, assembly 1461, total 8621. The serial assembly (1.4 to 1.5 s) and the inner levels are what remains with dependencies; the root only drops with
fewer pairs.

### The 15 views (limit 100)

3 views run with the option (petri-net, state-tcp, layerweave-code) and 12 fall back as in round 2 (11 mixed axes or a free direction, synthetic-2k not measured): the
results of `individual`, `bundled` and `auto` there are the default's, whole. petri-net and state-tcp have no edges across containers: `bundled` there only changes the plan
(petri-net 17 crossings and 82 bends against 32 and 84 of the default, 3.2 ms against 3.0; state-tcp equal). layerweave-code (124 view nodes, 173 edges, 114 across):
default 20 crossings, 744 bends, 35 ms; `individual` 22 / 1002 (+35 % bends), 66 ms at 8 threads; `bundled` 64 / 1340 (+80 % bends), 22 ms; `auto` (4) 19 / 1340, 21 ms. Rows: `-round3-views.jsonl`.

### Quality gate (defined above)

| criterion | result |
|---|---|
| 1 valid geometry | passes in every row (0 geometry issues, 0 sibling and cross-branch overlaps) |
| 2 complete, logical direction | passes (`endpointErrors` 0, `missingRoutes` 0, orthogonal; tests with cycles, self-loops, parallel edges, edges between a top-level leaf and a container) |
| 3 0 hits, 0 traversals | passes in every separate row (the default has 1 to 9 hits and 3 to 11 traversals at 12k and 24k) |
| 4 no unintended sharing | `shared_line_pairs` 2789 / 5594 / 17 954 against 2780 / 5592 / 17 940 pairs inside bundles (synthetic 3k, dep 3k, dep 12k): an excess of 9, 2 and 14, which is what `individual` has by itself (3, 2, 17); not checked pair by pair |
| 5 bends and crossings of the composed edges | **fails**: bends +39 % to +64 % against the default (individual: +28 % to +31 %), crossings between -8 % and +47 % (below). Not strict, not tolerant |

Crossings of `bundled` against the default: +47 % (synthetic 3k), +8.7 % (12k), -0.3 % (24k); with dependencies +7.8 %, -7.7 % and -2.4 %. Against `individual` the bundled drawing has
fewer crossings with dependencies (-15 %, -19 %, -5.5 %) and more bends (+25 %, +23 %, +23 %). Bends are the loss: every junction and every pair of ports that do not meet
adds a jog (synthetic-dep 3k: `bundled` has 3 634 bends more than `individual` for 1 065 edges in 236 bundles, 3.4 per edge). The mode does not pass the gate; by `DEFAULT_OBJECTIVES` (bends before length and area) it is worse than
`individual` on bends and better on time and, with dependencies, on crossings.

### Threshold of `auto`

`bundleFrom` 2, 4, 8 (`auto-K`), 8 threads, against `bundled`: with dependencies at 12k 1367 / 1380 / 1472 ms against 1366 (bundled), crossings -7.5 % / -7.8 % / +1.4 %, bends +61 % / +60 % / +52 %
(default = 100 %); at 24k 3524 / 3593 / 3767 against 3574, bends +60.6 % / +58.8 % / +51.6 %. Random form at 12k: 2110 / 2498 / 2881 against 2498, bends +42 % / +37 % / +28 %; at 24k 8342 / 11 069 / 10 446
against 8621, bends +39 % / +35 % / +28 %. A higher threshold buys bends (the unbundled pairs keep their own routes) and costs time; with dependencies (pairs of 5 to 11 edges) 4 keeps 99 % of the time gain of
`bundled` and recovers 2 points of bends, 8 recovers 9 points and gives back 8 % of the time at 24k and crossings at 12k and 24k (+9 points). **`bundleFrom` default: 4** (`DEFAULT_BUNDLE_FROM`), a
value of this form of graph, chosen from three measured values, not a general one.

### Summary against the default (8 threads; ratio = default time / time)

| graph | version | time ratio 8 threads | 1 thread | crossings | bends |
|---|---|---:|---:|---|---|
| synthetic-dep 24k | round 2 individual | 1.85x | 0.91x | +3.3 % | +30.7 % |
| | hybrid (0, 2) | 1.53x | 1.10x | +2.6 % | +20.9 % |
| | bundled | 3.99x | 1.47x | -2.4 % | +60.5 % |
| | auto-4 | 3.96x | 1.43x | -2.6 % | +58.8 % |
| synthetic 24k | round 2 individual | 1.67x | 1.03x | +2.3 % | +27.6 % |
| | hybrid (0, 2) | 1.39x | 1.11x | +0.8 % | +19.9 % |
| | bundled | 2.45x | 1.28x | -0.3 % | +39.2 % |
| | auto-4 | 1.91x | 1.11x | -1.5 % | +34.8 % |

## Step 5: `localToggle` with `individual` and `bundled`

`separateContainers` with `localToggle` keeps the named result of every container (`Snapshot::separate_cache`, not serialized); a `toggle` lays out again only containers whose signature changed.
The drawing equals the layout of the new view without the cache (test `a_local_toggle_draws_what_a_whole_layout_of_the_view_draws`, equal boxes and routes, the three modes). Harness:
`crates/runtime/examples/toggle_declines.rs` (from branch `toggle-declines`, with the variants `-individual`, `-bundled`, `-auto` and `synthetic-dep:N`): for sampled containers, open the closed ancestors, toggle,
toggle back, with `localToggle` and with the full layout of the same view; a toggle is local when the diagnostic `Local toggle:` is there. Samples: 8 to 16 containers (4 at 12k open-all, 12 on layerweave-code),
2 toggles each; one measurement each, medians; load 14 to 90.

**Local rate:** `-cross` (edges not lifted, whole layout, today's `localToggle`) 0 of 248 toggles (all declined: an edge between containers); lifted views 244 of 248 (98 %); `-individual`, `-bundled`, `-auto`:
**744 of 744 toggles (100 %)**, none declined, none with more line-node hits or geometry issues than the full layout (0 of the 1 240 toggles of all variants).

**Toggle time.** The lifted views (`collapsed`, `open1`, `open-all`) are the fastest by far when nothing is open (1 to 21 ms at 12k): the push of `localToggle` carries the routes of the level above, and
the separate path does not (it lays the containers above the toggled one out again, up to the root, and assembles the whole snapshot: O(edges)). The separate path pays where many containers are
open and untouched: `open-all`, 12k, with dependencies: `bundled` 621 ms against 4390 ms for the full separate layout (7.1x), `individual` 1559 against 7016 (4.5x); layerweave-code open-all: 440 against 1402 (3.2x) and 4972 against 9506;
synthetic 3k open-all: 95 against 983. With one level open (`collapsed`, `open1`) the cache has little to take over (4.4 laid out, 49 taken over at 12k): `bundled` 102 against 519 ms with dependencies, 721 against 1845 ms random
(the random form has no gain at the root); `individual` 1295 against 2808. The cost left: the root (and every container above the toggled one) is laid out again, and the assembly.

| view | variant | toggles | local | declined/other | median ms (continued) | median ms (full layout of the same view) | containers laid out / taken over (mean) |
|---|---|---:|---:|---:|---:|---:|---|
| synthetic:3000 | collapsed | 16 | 16 (100%) | 0 | 1.2 | 7.5 |  |
| synthetic:3000 | collapsed-cross | 16 | 0 (0%) | 16 | 142.8 | 138.3 |  |
| synthetic:3000 | collapsed-individual | 16 | 16 (100%) | 0 | 95.2 | 300.7 | 4.6 / 9.4 |
| synthetic:3000 | collapsed-bundled | 16 | 16 (100%) | 0 | 29.2 | 122.6 | 4.6 / 9.4 |
| synthetic:3000 | collapsed-auto | 16 | 16 (100%) | 0 | 28.8 | 127.2 | 4.6 / 9.4 |
| synthetic:3000 | open1 | 16 | 16 (100%) | 0 | 3.4 | 16.2 |  |
| synthetic:3000 | open1-cross | 16 | 0 (0%) | 16 | 143.3 | 138.2 |  |
| synthetic:3000 | open1-individual | 16 | 16 (100%) | 0 | 94.3 | 302.2 | 4.6 / 9.4 |
| synthetic:3000 | open1-bundled | 16 | 16 (100%) | 0 | 28.1 | 122.7 | 4.6 / 9.4 |
| synthetic:3000 | open1-auto | 16 | 16 (100%) | 0 | 29.1 | 127.3 | 4.6 / 9.4 |
| synthetic:3000 | open-all | 16 | 15 (94%) | 1 | 105.1 | 302.3 |  |
| synthetic:3000 | open-all-cross | 16 | 0 (0%) | 16 | 877.3 | 827.9 |  |
| synthetic:3000 | open-all-individual | 16 | 16 (100%) | 0 | 172.2 | 1414.0 | 6.6 / 363.4 |
| synthetic:3000 | open-all-bundled | 16 | 16 (100%) | 0 | 95.4 | 982.7 | 6.6 / 363.4 |
| synthetic:3000 | open-all-auto | 16 | 16 (100%) | 0 | 95.9 | 1010.5 | 6.8 / 363.2 |
| synthetic-dep:3000 | collapsed | 16 | 16 (100%) | 0 | 1.0 | 4.2 |  |
| synthetic-dep:3000 | collapsed-cross | 16 | 0 (0%) | 16 | 127.5 | 122.3 |  |
| synthetic-dep:3000 | collapsed-individual | 16 | 16 (100%) | 0 | 98.9 | 285.3 | 4.0 / 10.0 |
| synthetic-dep:3000 | collapsed-bundled | 16 | 16 (100%) | 0 | 20.7 | 81.7 | 4.0 / 10.0 |
| synthetic-dep:3000 | collapsed-auto | 16 | 16 (100%) | 0 | 20.9 | 82.2 | 4.0 / 10.0 |
| synthetic-dep:3000 | open1 | 16 | 16 (100%) | 0 | 2.8 | 11.6 |  |
| synthetic-dep:3000 | open1-cross | 16 | 0 (0%) | 16 | 127.2 | 122.6 |  |
| synthetic-dep:3000 | open1-individual | 16 | 16 (100%) | 0 | 97.6 | 285.0 | 4.0 / 10.0 |
| synthetic-dep:3000 | open1-bundled | 16 | 16 (100%) | 0 | 20.6 | 81.7 | 4.0 / 10.0 |
| synthetic-dep:3000 | open1-auto | 16 | 16 (100%) | 0 | 21.2 | 81.5 | 4.0 / 10.0 |
| synthetic-dep:3000 | open-all | 16 | 15 (94%) | 1 | 78.2 | 239.2 |  |
| synthetic-dep:3000 | open-all-cross | 16 | 0 (0%) | 16 | 799.3 | 750.4 |  |
| synthetic-dep:3000 | open-all-individual | 16 | 16 (100%) | 0 | 202.0 | 1468.8 | 7.6 / 362.4 |
| synthetic-dep:3000 | open-all-bundled | 16 | 16 (100%) | 0 | 90.3 | 907.2 | 7.6 / 362.4 |
| synthetic-dep:3000 | open-all-auto | 16 | 16 (100%) | 0 | 89.8 | 943.0 | 7.6 / 362.4 |
| synthetic:12000 | collapsed | 16 | 16 (100%) | 0 | 21.2 | 438.5 |  |
| synthetic:12000 | collapsed-cross | 16 | 0 (0%) | 16 | 1376.7 | 1346.1 |  |
| synthetic:12000 | collapsed-individual | 16 | 16 (100%) | 0 | 1990.4 | 4373.2 | 4.4 / 48.9 |
| synthetic:12000 | collapsed-bundled | 16 | 16 (100%) | 0 | 720.9 | 1844.5 | 4.4 / 48.9 |
| synthetic:12000 | collapsed-auto | 16 | 16 (100%) | 0 | 1132.2 | 2216.3 | 4.4 / 48.9 |
| synthetic:12000 | open1 | 16 | 16 (100%) | 0 | 35.2 | 541.7 |  |
| synthetic:12000 | open1-cross | 16 | 0 (0%) | 16 | 1368.3 | 1337.5 |  |
| synthetic:12000 | open1-individual | 16 | 16 (100%) | 0 | 1361.9 | 2564.7 | 4.4 / 48.9 |
| synthetic:12000 | open1-bundled | 16 | 16 (100%) | 0 | 637.6 | 1597.5 | 4.4 / 48.9 |
| synthetic:12000 | open1-auto | 16 | 16 (100%) | 0 | 1141.1 | 2132.7 | 4.4 / 48.9 |
| synthetic:12000 | open-all | 8 | 7 (88%) | 1 | 829.5 | 3310.9 |  |
| synthetic:12000 | open-all-cross | 8 | 0 (0%) | 8 | 8910.4 | 7912.6 |  |
| synthetic:12000 | open-all-individual | 8 | 8 (100%) | 0 | 1917.8 | 7826.5 | 7.5 / 1570.2 |
| synthetic:12000 | open-all-bundled | 8 | 8 (100%) | 0 | 1170.7 | 5801.4 | 7.5 / 1570.2 |
| synthetic:12000 | open-all-auto | 8 | 8 (100%) | 0 | 3145.6 | 13499.9 | 7.5 / 1570.2 |
| synthetic-dep:12000 | collapsed | 16 | 16 (100%) | 0 | 9.1 | 54.9 |  |
| synthetic-dep:12000 | collapsed-cross | 16 | 0 (0%) | 16 | 662.9 | 646.3 |  |
| synthetic-dep:12000 | collapsed-individual | 16 | 16 (100%) | 0 | 1295.2 | 2808.0 | 4.5 / 48.8 |
| synthetic-dep:12000 | collapsed-bundled | 16 | 16 (100%) | 0 | 102.1 | 519.3 | 4.5 / 48.8 |
| synthetic-dep:12000 | collapsed-auto | 16 | 16 (100%) | 0 | 92.9 | 469.4 | 4.5 / 48.8 |
| synthetic-dep:12000 | open1 | 16 | 16 (100%) | 0 | 12.9 | 72.9 |  |
| synthetic-dep:12000 | open1-cross | 16 | 0 (0%) | 16 | 690.2 | 669.9 |  |
| synthetic-dep:12000 | open1-individual | 16 | 16 (100%) | 0 | 758.1 | 1701.5 | 4.5 / 48.8 |
| synthetic-dep:12000 | open1-bundled | 16 | 16 (100%) | 0 | 96.7 | 482.5 | 4.5 / 48.8 |
| synthetic-dep:12000 | open1-auto | 16 | 16 (100%) | 0 | 96.2 | 482.4 | 4.5 / 48.8 |
| synthetic-dep:12000 | open-all | 8 | 8 (100%) | 0 | 664.7 | 1754.3 |  |
| synthetic-dep:12000 | open-all-cross | 8 | 0 (0%) | 8 | 6011.8 | 6289.0 |  |
| synthetic-dep:12000 | open-all-individual | 8 | 8 (100%) | 0 | 1559.0 | 7016.4 | 6.8 / 1571.0 |
| synthetic-dep:12000 | open-all-bundled | 8 | 8 (100%) | 0 | 621.1 | 4389.7 | 6.8 / 1571.0 |
| synthetic-dep:12000 | open-all-auto | 8 | 8 (100%) | 0 | 617.1 | 4488.8 | 6.5 / 1571.2 |
| layerweave-code | collapsed | 24 | 24 (100%) | 0 | 3.0 | 13.9 |  |
| layerweave-code | collapsed-cross | 24 | 0 (0%) | 24 | 256.1 | 246.7 |  |
| layerweave-code | collapsed-individual | 24 | 24 (100%) | 0 | 793.6 | 1028.9 | 4.8 / 15.6 |
| layerweave-code | collapsed-bundled | 24 | 24 (100%) | 0 | 238.7 | 298.4 | 4.8 / 15.6 |
| layerweave-code | collapsed-auto | 24 | 24 (100%) | 0 | 238.4 | 303.4 | 4.8 / 15.6 |
| layerweave-code | open1 | 24 | 24 (100%) | 0 | 9.2 | 57.1 |  |
| layerweave-code | open1-cross | 24 | 0 (0%) | 24 | 256.8 | 247.1 |  |
| layerweave-code | open1-individual | 24 | 24 (100%) | 0 | 802.6 | 1037.8 | 4.8 / 15.6 |
| layerweave-code | open1-bundled | 24 | 24 (100%) | 0 | 238.6 | 298.5 | 4.8 / 15.6 |
| layerweave-code | open1-auto | 24 | 24 (100%) | 0 | 237.3 | 301.0 | 4.8 / 15.6 |
| layerweave-code | open-all | 24 | 23 (96%) | 1 | 220.0 | 439.4 |  |
| layerweave-code | open-all-cross | 24 | 0 (0%) | 24 | 2641.0 | 2567.6 |  |
| layerweave-code | open-all-individual | 24 | 24 (100%) | 0 | 4971.6 | 9505.6 | 10.2 / 146.1 |
| layerweave-code | open-all-bundled | 24 | 24 (100%) | 0 | 440.1 | 1402.1 | 10.2 / 146.1 |
| layerweave-code | open-all-auto | 24 | 24 (100%) | 0 | 482.1 | 1481.5 | 10.3 / 146.0 |

(In the `-individual` rows the full layout uses the global order, the continued one the proxy plan: they draw differently; `-bundled` and `-auto` are equal drawings. Lifted rows
(no suffix): continued = the old push of `localToggle`, full = whole layout. petri-net and state-tcp have no containers.)

## Verdict of round 3

- Built and tested: `crossingEdges` (`lifted`, `individual`, `bundled`, `auto`, `bundleFrom`), bundles with trunk, shared border ports and junctions, the cache and the selective toggle. Default output unchanged (15 fingerprints identical).
- Time: with dependencies `bundled` is 4.0x faster than the whole layout at 24k (8 threads; 1.47x on one thread, which is what WASM gets) and 3.9x at 12k; with random cross edges 2.45x and 2.9x. Round 2's best (individual pipeline) was 1.7x to 1.85x.
- Quality: **the gate fails on bends** (+39 % to +64 % against the default, +23 % to +25 % against `individual`); crossings are at or below the default's from 12k. 0 hits, valid geometry, complete edges.
- Toggle: 100 % local in `individual`, `bundled` and `auto` (0 % today with edges across containers), 3x to 7x faster than the full separate layout where many containers are open, but slower than the lifted view's push when
  few are; the push of `localToggle` for the ancestors is the open point.
- Open: bends at junctions and ports (a port sweep, an orthogonal junction that takes the jog into the trunk); push-carry of the level above for the toggle path and an incremental assembly; the plan for `bundled` is the proxy
  plan, the global order with bundles was not measured; idle machine; a real export.

# Round 4 (2026-12-04): bends at ports and junctions, carry for the toggle

## Setup of round 4

- Machine: Apple M3 (8 logical CPUs), macOS (Darwin 25.0.0); Rust 1.99.0; Node 24.21.0. Revision: `3219931` (branch `separate-containers`; commits `efcdb38`
  ports, `ffea8bb` carry, `3219931` geometry check per container) on top of `02e7be8` (round 3). Build: release, thin LTO, native,
  `cargo build -j 4 --release -p arqlet-runtime --features benchmark-timings --example separate_containers --example toggle_declines`.
- Load: **the machine was shared** (1-minute load 12.8 (13:40) at the start of the sweeps, 1.2 (14:12) at the end; `load1` is in every row of the quality sweep, 3 to 15). Times are the
  minimum of 4 runs (3k), 2 (12k, 24k), 5 (views); toggles are single measurements, medians over the toggles. The `default` row of each size is measured once per size at the
  load printed in its row (24k: 14.7), the separate rows later at a lower load, so **the ratios against the default are optimistic where the default's load was higher**; the
  `r3` against `r4` rows of one mode (same code path with the round 4 steps switched off, measured one after the other) are the figures to read for time, and they
  are equal within the noise. The 8-thread times of 3k and 12k move by a factor of 1.5 to 2 between runs at these loads (r4-bundled 12k: 1950 ms here against 1225 ms for r3-bundled, the same
  work). Not an idle-machine result.
- Graphs and options as in round 3 (seed 1; `synthetic-dep`: packages depend on 4 others; `synthetic`: random cross edges; 15 views at limit 100 through the import);
  `r3-MODE` = round 3's behaviour (`SEPARATE_PLAIN_BORDERS`, `SEPARATE_KEEP_JOGS`: both round 4 steps off), `r4-MODE` = round 4; `auto` with `bundleFrom` 4.
- Diagnostics (environment variables of the spike, off by default): `SEPARATE_ASM=1` prints the split of the assembly (composition, geometry, `placed_snapshot`, `finish_routes`), `SEPARATE_CARRY_DEBUG=1` why a carry declined, `SEPARATE_ROUTES=path` (driver) dumps the routes,
  `SEPARATE_BENDS=1` (driver) the bends of the crossing edges and the short jogs; the round 4 steps are switched off for a measurement with `SEPARATE_PLAIN_BORDERS` and `SEPARATE_KEEP_JOGS` (driver).
- Rows: `separate-containers-20261204-round4.jsonl` (time and quality), `-round4-views.jsonl`, `-round4-toggles.jsonl` (one line per toggle; the blocks of a view and scenario are, in order:
  the lifted view, `bundled` without `carryToggle`, `bundled` with it, `auto` with it). Default fingerprints: 15 views, release, threads 1 and 4, `benchmarks/fingerprint_compare.py`:
  `summary: identical 15`.

## Step 1: bends at ports and junctions

Where the bends are (`synthetic-dep` 3k, pieces of the composed edges per container level, bends per piece of an edge that crosses the container; round 3 code with `insideBorders`, before `absorb_border_jog`):

| level | `individual` | `bundled` | of which bundled pieces with a junction (share, bends each) |
|---|---:|---:|---|
| file (4260 pieces) | 0.73 | 1.42 | 1764 (41 %), 2.28 |
| directory (4084) | 1.97 | 2.51 | 2544 (62 %), 2.57 |
| package (3056) | 2.32 | 3.24 | 672 (22 %), 3.27 |
| root (1102 trunks) | 3.43 | 3.28 | |

The bundled excess over `individual` is in the pieces inside containers (the trunk at the root is the same), about 1 bend per piece per level, and with a junction at the file level
+1.95. A junction piece costs what a non-junction one does plus the jog at the junction for every branch that does not run straight on from the stem; the junction itself (stem to junction joined to the
inner piece) adds only 0.12 bends per piece (2.56 against 2.44 of the inner piece alone).

What was built, each measured on its own (`synthetic-dep`, bends of the composed edges; crossings in the tables below):

| step | 3k individual | 3k bundled | 12k individual | 12k bundled |
|---|---:|---:|---:|---:|
| round 3 (default: 11 096 / 47 750 bends) | 14 564 (+31 %) | 18 198 (+64 %) | 62 444 (+31 %) | 76 952 (+61 %) |
| + `insideBorders`: a border node follows only its inside neighbour (the outside is a stand-in) | 14 380 | 18 154 | 61 836 | 76 720 |
| + `absorb_border_jog`: a unit that ends at one child takes its port onto the line of its first leg | 12 252 (+10.4 %) | 17 436 (+57 %) | 52 712 (+10.4 %) | 73 482 (+54 %) |

- **`insideBorders`** (internal option, set for the layout of a container): in a container's own layout the far ends are stand-in nodes outside it, so the border alignment of the
  whole layout (`border_alignment`), which moves a border node onto the lane of its outside or inside neighbour, followed a meaningless lane. Now it follows the inside one. Bends -1 %.
- **`absorb_border_jog`** (frame-local, deterministic, so cached with the container): a route that ends at the border of its container with a leg along the flow, a short step and a last leg to the
  border takes its port along the border onto the line of the first leg: the step and its two bends go. Only when the new stretch is free of the container's boxes (3 units of clearance) and of every
  other route, and no other port of that side lies between the old and the new place or within 6 units of the new one; the container's port (`ports`) follows, the level above sees it. `individual`: -15 %
  bends (14 380 to 12 252 at 3k, 61 836 to 52 712 at 12k, 124 768 to 105 452 at 24k: +10.4 % against the default at every size), `bundled`: -4 %, because most of its pieces end at a junction.
  Unit tests: `separate::tests`, `border_alignment::tests`.
- **Port order by the inside** (blend of the far end's key and the inside child's key in `ordered_ports`, weights 0.3, 0.6, 1): bends -0.5 % at most (18 154 to 18 066), crossings +2 % to +3 %, left out.
  The order of the ports is not where the bends are.
- **Stem of a junction on the lane of its largest branch** (the stem moved along the border onto the first leg's lane of the branch with most edges, the others joined with the jog at the junction's column): the
  large jogs at the junction's column ran through boxes in the same rank (13 line-node hits at 3k) and shared lines between units; limited to a jog of 18 units it was clean (0 hits) and gave 17 500 to 17 770 bends
  against 17 432 without it: no gain. Left out. The weight of the stem edge changes nothing (the layering ignores weights).
- **Why `bundled` stays far above the gate.** A unit has one port, so the edges that leave it for different children need a jog each except the one that runs straight on (two bends per member of every
  other branch, at every level at which the bundle fans out); `individual` gives every edge its own port that follows its own target. The jog can only coincide with the jog at the child's port if the junction
  stands next to the child (a tap per child, ordered by the children's ranks in the container, not known before the layout) or if the members share the stem's lane up to the child (a bus; the layout routes every
  edge on its own lane). Neither is built. A second source, for both modes, is the lane change at every border (two bends per container crossed, where the whole layout changes the lane once per area and aligns the
  rest from the outside in, `border_alignment`): a top-down pass over the finished containers would need the container's routes again, which costs the time the separate layout saves.

## Step 1: time and quality against the default, round 3 and round 4

#### synthetic-dep-3000 nodes 2772 edges 3294
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | shared pairs | load |
|---|---:|---:|---:|---|---|---|---|---|---:|
| default | 864.8 | | | 38514 | 11096 | 1.98e+10 | 0/0 | 0 | 12.45 |
| r3-individual | 1632.5 | 602.1 | 1.44x | 49024 (+27.3 %) | 14564 (+31.3 %) | 4.75e+09 | 0/0 | 2 | 12.45 |
| r4-individual | 1725.9 | 699.8 | 1.24x | 49426 (+28.3 %) | 12252 (+10.4 %) | 3.98e+09 | 0/0 | 28 | 10.93 |
| r3-bundled | 1009.3 | 275.3 | 3.14x | 41530 (+7.8 %) | 18198 (+64.0 %) | 4.28e+09 | 0/0 | 5594 | 11.29 |
| r4-bundled | 989.7 | 260.8 | 3.32x | 40772 (+5.9 %) | 17436 (+57.1 %) | 4.52e+09 | 0/0 | 5592 | 10.79 |
| r3-auto | 1037.6 | 270.0 | 3.20x | 43612 (+13.2 %) | 17926 (+61.6 %) | 4.76e+09 | 0/0 | 5461 | 10.41 |
| r4-auto | 1032.2 | 276.4 | 3.13x | 41103 (+6.7 %) | 16878 (+52.1 %) | 4.35e+09 | 0/0 | 5461 | 10.21 |
#### synthetic-dep-12000 nodes 11781 edges 14006
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | shared pairs | load |
|---|---:|---:|---:|---|---|---|---|---|---:|
| default | 5851.3 | | | 382313 | 47750 | 2.29e+11 | 1/0 | 1 | 9.88 |
| r3-individual | 6795.4 | 2848.2 | 2.05x | 433631 (+13.4 %) | 62444 (+30.8 %) | 4.45e+10 | 0/0 | 17 | 9.88 |
| r4-individual | 6938.8 | 4771.6 | 1.23x | 444223 (+16.2 %) | 52712 (+10.4 %) | 4.35e+10 | 0/0 | 15 | 7.95 |
| r3-bundled | 7003.9 | 1225.3 | 4.78x | 352726 (-7.7 %) | 76952 (+61.2 %) | 7.5e+10 | 0/0 | 17954 | 10.8 |
| r4-bundled | 4437.6 | 1950.3 | 3.00x | 350482 (-8.3 %) | 73482 (+53.9 %) | 7.52e+10 | 0/0 | 17951 | 11.87 |
| r3-auto | 6515.4 | 1983.2 | 2.95x | 352415 (-7.8 %) | 76302 (+59.8 %) | 7.71e+10 | 0/0 | 17554 | 11.26 |
| r4-auto | 7074.5 | 2049.2 | 2.86x | 355967 (-6.9 %) | 72022 (+50.8 %) | 8.51e+10 | 0/0 | 17551 | 13.84 |
#### synthetic-dep-24000 nodes 23793 edges 28149
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | shared pairs | load |
|---|---:|---:|---:|---|---|---|---|---|---:|
| default | 14459.3 | | | 1385501 | 95478 | 6.17e+11 | 9/11 | 5 | 14.67 |
| r3-individual | 25508.1 | 6846.7 | 2.11x | 1430971 (+3.3 %) | 124768 (+30.7 %) | 1.09e+11 | 0/0 | 23 | 14.67 |
| r4-individual | 14447.0 | 6521.2 | 2.22x | 1436094 (+3.7 %) | 105452 (+10.4 %) | 1.07e+11 | 0/0 | 18 | 13.27 |
| r3-bundled | 8550.0 | 2474.8 | 5.84x | 1352440 (-2.4 %) | 153258 (+60.5 %) | 3.41e+11 | 0/0 | 34717 | 8.08 |
| r4-bundled | 8555.2 | 2438.7 | 5.93x | 1351258 (-2.5 %) | 146236 (+53.2 %) | 3.42e+11 | 0/0 | 34710 | 5.47 |
| r3-auto | 8791.9 | 2486.6 | 5.81x | 1349194 (-2.6 %) | 151654 (+58.8 %) | 3.26e+11 | 0/0 | 33824 | 4.19 |
| r4-auto | 8787.2 | 2481.5 | 5.83x | 1349353 (-2.6 %) | 142830 (+49.6 %) | 3.24e+11 | 0/0 | 33810 | 3.18 |
#### synthetic-12000 nodes 11781 edges 13957
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | shared pairs | load |
|---|---:|---:|---:|---|---|---|---|---|---:|
| r3-bundled | 5459.4 | 1752.8 |  | 504033 | 69284 | 2.08e+11 | 0/0 | 5553 | 3.82 |
| r4-bundled | 5488.3 | 1763.2 |  | 505161 | 63148 | 2.04e+11 | 0/0 | 5550 | 3.65 |


(`area` is the bounding box; `shared pairs`: pairs of edges that share a segment; for the bundled modes these are nearly the pairs inside the bundles (17 951 and 34 710 at 12k and 24k; round 3 measured an excess of 2 to 17 over them). `individual` has 2 to 28 pairs
in every row of round 3 and 4 (3k: 2 and 28, 12k: 17 and 15, 24k: 23 and 18; 27 at 12k without `absorb_border_jog` but with `insideBorders`: the router's tracks, the pairs change from run to run of a changed instance); the gate asks for 0.)

### The 15 views

petri-net and state-tcp have no edges across containers (their drawings equal round 3's); layerweave-code (124 view nodes, 173 edges, 114 across; 3 of the 15 views run with the option, 12 fall back as in round 2 and 3):

#### layerweave-code nodes 124 edges 173
| version | 1 thread ms | 8 threads ms | vs default (8) | crossings | bends | area | hits/trav | shared pairs | load |
|---|---:|---:|---:|---|---|---|---|---|---:|
| default | 41.0 | | | 20 | 744 | 2.91e+07 | 0/0 | 0 | 12.75 |
| r3-individual | 116.6 | 77.4 | 0.53x | 22 (+10.0 %) | 1002 (+34.7 %) | 3.58e+07 | 0/0 | 0 | 12.75 |
| r4-individual | 115.1 | 76.0 | 0.54x | 22 (+10.0 %) | 896 (+20.4 %) | 3.58e+07 | 0/0 | 0 | 12.75 |
| r3-bundled | 44.0 | 25.0 | 1.64x | 64 (+220.0 %) | 1340 (+80.1 %) | 2.7e+07 | 0/0 | 4214 | 12.75 |
| r4-bundled | 43.6 | 25.5 | 1.61x | 64 (+220.0 %) | 964 (+29.6 %) | 2.7e+07 | 0/0 | 4214 | 12.45 |
| r3-auto | 43.2 | 25.6 | 1.60x | 19 (-5.0 %) | 1340 (+80.1 %) | 2.59e+07 | 0/0 | 4213 | 12.45 |
| r4-auto | 42.8 | 24.7 | 1.66x | 19 (-5.0 %) | 962 (+29.3 %) | 2.59e+07 | 0/0 | 4213 | 12.45 |


### Quality gate (defined in round 3), round 4

| criterion | `individual` | `bundled`, `auto` |
|---|---|---|
| 1 valid geometry | passes in every row (0 geometry issues, 0 overlaps) | passes |
| 2 complete, logical direction | passes (`endpointErrors` 0, `missingRoutes` 0) | passes |
| 3 0 hits, 0 container traversals | passes in every separate row | passes |
| 4 no unintended sharing | 2 to 28 pairs, as in round 3 (2 to 23): not 0 | close to the pairs of the bundles (as in round 3) |
| 5 bends and crossings (strict: not above the default, tolerant: at most +10 %) | bends +10.4 % at 3k, 12k and 24k (round 3: +31 %), just outside the tolerance; crossings +28 % (3k), +16 % (12k), +3.7 % (24k): **fails** at 3k and 12k, tolerant at 24k for crossings only | bends +50 % to +57 % (round 3: +59 % to +64 %): **fails**; crossings -8 % to +7 % |

## Step 2: toggle with `carryToggle`

`carryToggle` (provisional option, off; `crates/layout/src/separate/carry.rs`): a container whose edges and ports are those of the earlier layout and in which only one child changed its size is not laid out again:
the boxes right of and below the child move on by its growth (a smaller child lets them close up when nothing overlaps and no route folds, else it keeps its room), the routes follow by the same map of the plane as the lifted view's
push (`localToggle`, ADR 0037), the ends at the child are attached to its new ports, the container's own ports follow the map along their side. It declines (the container is laid out) when a route would run through a box, an end does not meet its
port, boxes would overlap, or more than one child changed. The structure hash `CachedContainer::structure` is the sub-graph without the children's sizes and the places of their ports, and without the edges' weights and kinds. The drawing is therefore **not** the
one a layout of the new view draws (the guarantee of round 3, test `a_local_toggle_draws_what_a_whole_layout_of_the_view_draws`, holds without `carryToggle`); it is gated by the criteria 1 to 3 and by bends and crossings against the full layout of the same view
(columns `bends on/off`, `crossings on/off`: carried over laid out, the same toggle). Test: `a_carried_toggle_is_valid_complete_and_carries`.

Also: the geometry check is made per container (`container_geometry`: the container with its children) and cached with it, the union being the layout's check (the containers are nested by construction), instead of a sweep over all boxes of the view after every layout:
260 ms of the 390 ms of the assembly at 12k with everything open (`geometry` 0.2 ms now; `finish_routes` 110 to 140 ms and the O(E) `prepare` and plan of 54 + 15 ms are what remains).

| view | scenario | version | toggles | local | median ms continued | median ms full layout of the same view | laid out / carried / taken over (median) | bends on/off | crossings on/off | hits | geometry issues |
|---|---|---|---:|---:|---:|---:|---|---|---|---:|---:|
| synthetic-dep-12000 | collapsed | lifted (round 3 push) | 24 | 24 | 3.6 | 27.1 |  | 1.000 | 1.005 | 0 | 0 |
| synthetic-dep-12000 | collapsed | bundled, no carry | 24 | 24 | 93.1 | 440.9 | 4 / 0 / 49.5 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-12000 | collapsed | bundled, carry | 24 | 24 | 29.4 | 441.1 | 1.5 / 2 / 49.5 | 1.000 | 1.001 | 0 | 0 |
| synthetic-dep-12000 | collapsed | auto, carry | 24 | 24 | 36.2 | 442.2 | 2 / 2 / 49.5 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-12000 | open1 | lifted (round 3 push) | 24 | 24 | 12.0 | 67.8 |  | 1.002 | 1.002 | 0 | 0 |
| synthetic-dep-12000 | open1 | bundled, no carry | 24 | 24 | 92.7 | 442.1 | 4 / 0 / 49.5 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-12000 | open1 | bundled, carry | 24 | 24 | 29.8 | 443.0 | 1.5 / 2 / 49.5 | 1.000 | 1.001 | 0 | 0 |
| synthetic-dep-12000 | open1 | auto, carry | 24 | 24 | 36.6 | 442.9 | 2 / 2 / 49.5 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-12000 | open-all | lifted (round 3 push) | 12 | 9 | 986.6 | 1609.3 |  | 1.000 | 0.997 | 0 | 0 |
| synthetic-dep-12000 | open-all | bundled, no carry | 12 | 12 | 408.5 | 4158.6 | 4.5 / 0 / 1575 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-12000 | open-all | bundled, carry | 12 | 12 | 337.4 | 4147.4 | 1.5 / 2 / 1575 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-12000 | open-all | auto, carry | 12 | 12 | 359.5 | 4337.8 | 2 / 1 / 1575 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-3000 | collapsed | lifted (round 3 push) | 32 | 32 | 0.9 | 4.2 |  | 1.032 | 1.004 | 0 | 0 |
| synthetic-dep-3000 | collapsed | bundled, no carry | 32 | 32 | 21.5 | 82.3 | 4 / 0 / 11 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-3000 | collapsed | bundled, carry | 32 | 32 | 10.0 | 81.9 | 2 / 2 / 11 | 1.000 | 1.030 | 0 | 0 |
| synthetic-dep-3000 | collapsed | auto, carry | 32 | 32 | 10.4 | 82.3 | 2 / 2 / 11 | 1.001 | 1.030 | 0 | 0 |
| synthetic-dep-3000 | open1 | lifted (round 3 push) | 32 | 32 | 2.6 | 11.6 |  | 1.027 | 1.041 | 0 | 0 |
| synthetic-dep-3000 | open1 | bundled, no carry | 32 | 32 | 21.5 | 81.9 | 4 / 0 / 11 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-3000 | open1 | bundled, carry | 32 | 32 | 9.9 | 81.9 | 2 / 2 / 11 | 1.000 | 1.030 | 0 | 0 |
| synthetic-dep-3000 | open1 | auto, carry | 32 | 32 | 10.4 | 82.2 | 2 / 2 / 11 | 1.001 | 1.030 | 0 | 0 |
| synthetic-dep-3000 | open-all | lifted (round 3 push) | 32 | 30 | 78.0 | 241.4 |  | 1.003 | 1.011 | 0 | 0 |
| synthetic-dep-3000 | open-all | bundled, no carry | 32 | 32 | 78.2 | 889.6 | 4 / 0 / 369 | 1.000 | 1.000 | 0 | 0 |
| synthetic-dep-3000 | open-all | bundled, carry | 32 | 32 | 68.8 | 889.2 | 2 / 2 / 369 | 1.000 | 1.001 | 0 | 0 |
| synthetic-dep-3000 | open-all | auto, carry | 32 | 32 | 68.1 | 923.7 | 2 / 2 / 369 | 1.001 | 0.999 | 0 | 0 |
| layerweave-code | collapsed | lifted (round 3 push) | 24 | 24 | 3.0 | 14.0 |  | 0.992 | 1.033 | 0 | 0 |
| layerweave-code | collapsed | bundled, no carry | 24 | 24 | 238.9 | 298.0 | 5 / 0 / 15.5 | 1.000 | 1.000 | 0 | 0 |
| layerweave-code | collapsed | bundled, carry | 24 | 24 | 57.8 | 295.8 | 1 / 3 / 15.5 | 1.000 | 1.018 | 0 | 0 |
| layerweave-code | collapsed | auto, carry | 24 | 24 | 65.5 | 302.9 | 2 / 3 / 15.5 | 1.000 | 1.056 | 0 | 0 |
| layerweave-code | open1 | lifted (round 3 push) | 24 | 24 | 9.1 | 56.8 |  | 0.998 | 1.011 | 0 | 0 |
| layerweave-code | open1 | bundled, no carry | 24 | 24 | 237.0 | 296.4 | 5 / 0 / 15.5 | 1.000 | 1.000 | 0 | 0 |
| layerweave-code | open1 | bundled, carry | 24 | 24 | 58.3 | 298.2 | 1 / 3 / 15.5 | 1.000 | 1.018 | 0 | 0 |
| layerweave-code | open1 | auto, carry | 24 | 24 | 65.3 | 302.6 | 2 / 3 / 15.5 | 1.000 | 1.056 | 0 | 0 |
| layerweave-code | open-all | lifted (round 3 push) | 12 | 12 | 221.4 | 440.9 |  | 1.001 | 0.971 | 0 | 0 |
| layerweave-code | open-all | bundled, no carry | 12 | 12 | 432.4 | 1393.8 | 10.5 / 0 / 146 | 1.000 | 1.000 | 0 | 0 |
| layerweave-code | open-all | bundled, carry | 12 | 12 | 140.9 | 1393.8 | 1.5 / 9 / 146 | 1.000 | 0.998 | 0 | 0 |
| layerweave-code | open-all | auto, carry | 12 | 12 | 199.0 | 1486.5 | 3 / 7 / 146 | 1.000 | 1.010 | 0 | 0 |


Reading (medians over the toggles; one measurement each, a shared machine; the lifted view draws aggregated edges, so its rows are not the same drawing):

- `collapsed` and `open1`, 12k with dependencies: `bundled` with `carryToggle` 29.4 and 29.8 ms (`auto` 36 ms) against 93 ms without it (the same code, geometry check per container in both) and 441 ms for the full separate layout; round 3 measured 102 and 97 ms
  without the carry. The lifted view's push: 3.6 and 12.0 ms. 3k: 10.0 ms against 21.5 and 82 (lifted 0.9 and 2.6). layerweave-code: 58 ms against 239 and 298 (lifted 3.0 and 9.1).
- `open-all`: 12k 337 ms (`auto` 360) against 408 without carry and 4147 for the full layout (the lifted push: 987 ms, 9 of 12 toggles local); 3k 69 ms against 78 and 890; layerweave-code 141 ms (`auto` 199) against 432 and 1394 (lifted 221 ms). At 12k the
  assembly bounds it: `finish_routes` 110 to 140 ms, composition 10 ms, `prepare` 54 ms and the plan 15 ms, all O(edges of the view); the geometry check, 260 ms of the 390 ms of the assembly before, is 0.2 ms now.
- A toggle of a top-level package changes the root's own edges (its ports), so the root is laid out (about 55 ms at 12k) and only the packages are carried. The carried toggles lay out 1 to 3 containers (the toggled one and its parent, whose ports change) and
  carry 1 to 9 (all those above, up to the root).
- Quality of the carried drawing against the full layout of the same view (same toggle): bends equal (ratio 1.000 in every row), crossings 1.000 to 1.030 (3k, `bundled`), 1.018 and 1.056 (layerweave-code `bundled` and `auto`), 0 line-node hits and 0 geometry issues in all 864 toggles of the sweep (428 of them with a carried container); no toggle failed.

The incremental assembly asked for (re-compose only the edges whose pieces changed) is **not built**: with a push the absolute coordinates of every edge that passes a moved container change, and `finish_routes` (ports, boundary crossings) is O(E) in any case; the part that was
avoidable, the geometry check, is cached per container.

## Verdict of round 4

- Built and tested: `insideBorders` and `absorb_border_jog` (default of the layout of a container, cached with it), `carryToggle` (opt-in), the geometry check per container; default output fingerprint-identical (15 views, threads 1 and 4); `cargo test --workspace --profile fast` green, the new tests also in the debug profile.
- Bends: `individual` +31 % to +10.4 % against the default (the tolerance of the gate is +10 %: missed by 0.4 points at every size; its crossings are +28 %, +16 % and +3.7 % at 3k, 12k and 24k); `bundled` +53 % to +57 % (+61 % to +64 %), `auto` +50 % to +52 %: **the gate is not passed**, and it is not reachable with the port
  and junction steps tried: the bundle's fan-out costs two bends per member that does not run straight on, and the lane change at every border is the cost of laying the containers out one at a time. On the real-shaped view layerweave-code `bundled` improves more (+80 % to +30 % bends; 1340 to 964).
- Toggle: with `carryToggle` 29 ms (`bundled`) and 36 ms (`auto`) at 12k with dependencies in `collapsed` and `open1` (93 ms without, 441 ms full separate layout, 3.6 and 12 ms the lifted push), 10 ms at 3k, 58 ms on layerweave-code (239 without); with everything open 337 ms against 4147 ms (12k) and 141 against 1394 (layerweave-code), where the carry is faster than the lifted push (987 and 221 ms) and the assembly bounds it.
- Open: tap junctions per child (a bus) or a top-down lane pass; the incremental assembly (`finish_routes`, `prepare`, plan O(E)); the carry for `individual` (its edge ids change with the view); a root whose edges do not change with the toggle of a top-level package; an idle machine; a real export.


# Round 5 (2026-12-05): `individual` in the order of the global plan

## Setup of round 5

- Machine: Apple M3 (8 logical CPUs), macOS (Darwin 25.0.0); Rust 1.99.0. Revision: `f3b060d` (branch `separate-containers`; `1c5f800` order of the global plan, `f3b060d` environment variables removed) on top of
  `d8e4a08` (round 4). Build: release, thin LTO, native, `cargo build -j 4 --release -p arqlet-runtime --features benchmark-timings --example separate_containers --example toggle_declines`.
  The round 4 toggle numbers were measured again with a binary built from `d8e4a08` in the same session.
- Load: **the machine was shared and loaded** (1-minute load 3 to 12 during the quality sweep, 13 to 16 at the end of the toggle sweep; `load1` is in every row of the quality rows). Times are the minimum of 4 runs (3k),
  2 (12k, 24k), 5 (views); toggles are single measurements, medians over the toggles. **Not an idle-machine result**; the ratios inside one run set are the figures to read, and the timings of the quality rows
  (default measured once per size, at its own load) are optimistic or pessimistic by the load difference printed in the rows. Quality figures (bends, crossings, shared pairs) are deterministic.
- Graphs and options as in rounds 3 and 4 (seed 1; `synthetic-dep`, `synthetic`; the 15 views at limit 100 through the import); `crossingEdges: individual`, 8 threads; the drawing is identical for 1 and 8 threads in every row (`identicalAcrossThreads`).
  `r5-plain-order` = the same code with the container's own order (`Variant::plain_order`, driver `SEPARATE_PLAIN_ORDER`), i.e. round 4 plus the fix of the hint chains (see below).
- Rows: `separate-containers-20261205-round5.jsonl` (time and quality), `-round5-views.jsonl`, `-round5-toggles.jsonl` (one line per toggle; blocks tagged `lifted`, `r4`, `r5`).
  Default fingerprints (15 views, release, threads 1 and 4, `benchmarks/fingerprint_compare.py` against `fingerprints-20261202-default-0.13.0.jsonl`): `summary: identical 15`.
- Diagnostics added to the driver (environment variables of the example only, the core crates read none): `SEPARATE_CROSSLEVEL=1` (crossings by the deepest container that holds them and the kind of the two edges), `SEPARATE_SHARED=1` (every pair that shares a stretch of a line, with
  the container that holds it and the edges' ends), `SEPARATE_PLAIN_ORDER=1` (round 5 off).

## Step 1: where the extra crossings came from, and what removed them

`synthetic-dep` 3k, composed edges, crossings by the deepest container that holds the crossing (`SEPARATE_CROSSLEVEL`; the default's 38 514 in brackets):

| where | default | round 4 `individual` | round 5 |
|---|---:|---:|---:|
| root | 26 042 | 35 256 | 26 068 |
| package | 11 287 | 12 385 | 13 046 |
| directory | 642 | 2 235 | 997 |
| file (S/S, S/X, X/X) | 751 | 271 | 1 282 |

So the excess was at the root (+9 200 of +10 900): the order of the ports along a container's border did not follow the order the global plan gave them. Measured as inversions between the plan's order of the units and
their order along the side (`synthetic-dep` 3k, 746 containers): 48 296 of 128 750 pairs (37 %, a mix of reversed and consistent containers), 7 294 (5.7 %) after the change. Causes, in the order they were found:

1. **The hint chain of the far ends was applied in the order of the ids.** `follow_hints` applied `after` hints one node at a time in the order of the node ids, so a chain (b after a, c after b) held only when the ids sorted like the chain.
   Now a hint that names a hinted sibling is applied after that sibling's (a cycle of hints falls back to the ids' order); the hint of a user without a chain is applied as before. Alone (`r5-plain-order`): 3k crossings 49 426 to 44 883, shared pairs 28 to 4.
2. **The container's own sweep reorders everything.** In a container's layout the far ends are stand-ins outside it, connected only to the container; every permutation of them is crossing-free, so the hierarchical sweep orders the border nodes by the
   inside and the ports follow the inside, not the plan. Hints do not reach the sweep. Ordering only the border ranks after the sweep did not help either (the dummies of the chains inside stay in the old order: crossings +15 % at 3k).
3. **Built: the global plan's order for the container, complete.** `plan_global` keeps the ranks of every area of the global plan (children, long-edge dummies, border nodes; the dummies and border nodes carry the same names in the global plan and in the container's layout, because the
   edges of `individual` keep their ids). `LayoutOptions::given_order` (internal, never serialized) carries them as groups into the container's layout: after the order of the placement and after the hierarchical sweep every group takes the places its nodes
   occupy among themselves in the group's order, nodes of other groups stay where they are (`placement_order::follow_group`); the stand-ins of the far ends (entering and leaving apart) are two more groups. Cached with the container (the options are part of its signature).
   `Variant::plain_order` switches it off.

Result against the default (8 threads; ratio = default time / time; `load1` in the rows; default row at its own load):

| form | version | time ms (8 threads) | speed | crossings | bends | area | hits/trav | shared pairs |
|---|---|---:|---:|---:|---:|---:|---|---:|
| synthetic-dep 3k | default | 1588 (1 thread) | | 38 514 | 11 096 | 1.0 | 0/0 | 0 |
| | r4 individual (jsonl round 4) | | | 49 426 (+28.3 %) | 12 252 (+10.4 %) | | 0/0 | 28 |
| | r5-plain-order | 619 | 2.56x | 44 883 (+16.5 %) | 12 210 (+10.0 %) | 0.23 | 0/0 | 4 |
| | **r5 individual** | 778 | 2.04x | **41 077 (+6.7 %)** | **11 434 (+3.0 %)** | 0.24 | 0/0 | **0** |
| synthetic-dep 12k | default | 5573 | | 382 313 | 47 750 | 1.0 | 1/0 | 1 |
| | r4 individual | | | 444 223 (+16.2 %) | 52 712 (+10.4 %) | | 0/0 | 15 |
| | r5-plain-order | 2975 | 1.87x | 433 320 (+13.3 %) | 52 372 (+9.7 %) | 0.19 | 0/0 | 18 |
| | **r5 individual** | 3070 | 1.82x | **401 220 (+4.9 %)** | **49 310 (+3.3 %)** | 0.22 | 0/0 | 26 |
| synthetic-dep 24k | default | 14 357 (1 thread) | | 1 385 501 | 95 478 | 1.0 | 9/11 | 5 |
| | r4 individual | | | 1 436 094 (+3.7 %) | 105 452 (+10.4 %) | | 0/0 | 18 |
| | r5-plain-order | 6212 | 2.31x | 1 424 666 (+2.8 %) | 104 422 (+9.4 %) | 0.17 | 0/0 | 15 |
| | **r5 individual** | 6511 | 2.20x | **1 419 299 (+2.4 %)** | **98 112 (+2.8 %)** | 0.19 | 0/0 | **22** |
| synthetic 3k | default | 854 (1 thread) | | 29 831 | 11 078 | 1.0 | 0/0 | 0 |
| | r5-plain-order | 570 | 1.50x | 41 408 (+38.8 %) | 11 740 (+6.0 %) | 0.22 | 0/0 | 10 |
| | **r5 individual** | 549 | 1.56x | **33 195 (+11.3 %)** | **11 540 (+4.2 %)** | 0.17 | 0/0 | **1** |
| synthetic 12k | default | 6507 | | 463 901 | 48 750 | 1.0 | 0/0 | 0 |
| | r5-plain-order | 3571 | 1.82x | 490 265 (+5.7 %) | 52 240 (+7.2 %) | 0.09 | 0/0 | 13 |
| | **r5 individual** | 3789 | 1.72x | **461 074 (-0.6 %)** | **49 282 (+1.1 %)** | 0.10 | 0/0 | **15** |
| synthetic 24k | default | 21 451 | | 1 907 057 | 98 938 | 1.0 | 0/0 | 5 |
| | r5-plain-order | 11 817 | 1.82x | 1 939 416 (+1.7 %) | 105 692 (+6.8 %) | 0.11 | 0/0 | 18 |
| | **r5 individual** | 13 301 | 1.61x | **1 890 327 (-0.9 %)** | **99 406 (+0.5 %)** | 0.12 | 0/0 | **22** |

(Round 4 rows: `separate-containers-20261204-round4.jsonl`, same graphs. The time of one thread is about the default's at 24k; the time is not what the gate asks.) The global order costs the planning time of round 2 (`planMs`, 15 % to 20 % of the default) as before.

The 15 views (limit 100): the three that run with the option (petri-net, state-tcp, layerweave-code) have 0 hits and 0 shared pairs. petri-net and state-tcp draw what the default draws (crossings 32 and 0, bends 84 and 26). layerweave-code: crossings 20 against 20, bends 672 against 744
(-9.7 %; round 4: 22 and 896); 70 ms against 36 ms by default (not a use for the option); the other twelve fall back as before.

Where the shared line pairs of `individual` come from (`SEPARATE_SHARED`, `synthetic-dep` 12k, 26 pairs, 16 at the root, 10 inside files): at the root two routes with the same pair of packages run on one vertical track over tens of thousands of units (the router's track assignment of the root layout,
which routes every edge from port to port; with `absorb_border_jog` off the root has 2 of them), inside a file parallel edges between the same two leaves or two routes that swap rows share a stretch of 1 to 8 units because the two ports lie on one line (also with the step off, 9 of the 10). Not removed.

## Step 2: carry for `individual`

Not built, because it cannot apply. A container is carried when its edges and ports are those of the earlier layout; with `individual` the edges of every ancestor of the toggled container change with the view: opening a container replaces the one aggregated
edge between it and another visible node by one edge per pair of ends (and the other way round when it closes), so the edge set of the toggled container's parent and of every container above it, up to the root, differs (`bundled` keeps one trunk per pair of containers, which is why the carry works there).
The toggled path is laid out again, the other containers are taken over by their signature, which does not depend on edge ids that change in the unchanged ones (laid out 4 / carried 0 / taken over 11 at 3k, 49.5 at 12k, `collapsed` and `open1`). Keying the signature by the source edges' ids would change nothing for the ancestors.
What costs is the root: at 12k with everything open 800 to 900 ms of a toggle of a top-level package are the root's own layout.

The toggled drawing uses the proxy plan (the global plan of the whole view would change with every toggle), so the order of step 1 does not apply to it: against the full layout of the same view (which does use the global plan) bends are 0.88 to 1.07 and crossings 0.75 to 1.31 times
(layerweave-code with everything open: 1.31, the worst). 0 line-node hits and 0 geometry issues in all toggles.

## Step 3: toggle time and assembly

Medians over the toggles (single measurements; load 13 to 16 at the end, so every figure is pessimistic and noisy; the lifted view draws aggregated edges, its rows are not the same drawing). Round 4 code measured again in this session (`individual`; round 4 had no row for it):

| view | scenario | version | toggles | local | median ms continued | median ms full layout | laid out / carried / taken over (median) | bends on/off | crossings on/off | hits | geometry issues |
|---|---|---|---:|---:|---:|---:|---|---|---|---:|---:|
| synthetic-dep-3000 | collapsed | lifted (round 3 push) | 32 | 32 | 1.0 | 4.3 |  | 1.032 | 1.004 | 0 | 0 |
| synthetic-dep-3000 | collapsed | round 4 code | 32 | 32 | 95.8 | 294.6 | 4 / 0 / 11 | 0.958 | 0.810 | 0 | 0 |
| synthetic-dep-3000 | collapsed | round 5 code | 32 | 32 | 97.3 | 297.6 | 4 / 0 / 11 | 0.882 | 0.952 | 0 | 0 |
| layerweave-code | collapsed | lifted (round 3 push) | 32 | 32 | 2.2 | 13.4 |  | 0.999 | 1.013 | 0 | 0 |
| layerweave-code | collapsed | round 4 code | 32 | 32 | 745.6 | 925.8 | 4 / 0 / 16.5 | 0.963 | 0.936 | 0 | 0 |
| layerweave-code | collapsed | round 5 code | 32 | 32 | 816.6 | 983.1 | 4 / 0 / 16.5 | 0.929 | 1.026 | 0 | 0 |
| synthetic-dep-12000 | collapsed | lifted (round 3 push) | 24 | 24 | 3.8 | 27.9 |  | 1.000 | 1.005 | 0 | 0 |
| synthetic-dep-12000 | collapsed | round 4 code | 24 | 24 | 726.5 | 1619.0 | 4 / 0 / 49.5 | 0.961 | 0.708 | 0 | 0 |
| synthetic-dep-12000 | collapsed | round 5 code | 24 | 24 | 733.9 | 1739.8 | 4 / 0 / 49.5 | 0.887 | 0.749 | 0 | 0 |
| synthetic-dep-3000 | open1 | lifted (round 3 push) | 32 | 32 | 2.6 | 11.8 |  | 1.027 | 1.041 | 0 | 0 |
| synthetic-dep-3000 | open1 | round 4 code | 32 | 32 | 96.1 | 295.1 | 4 / 0 / 11 | 0.958 | 0.810 | 0 | 0 |
| synthetic-dep-3000 | open1 | round 5 code | 32 | 32 | 98.4 | 294.6 | 4 / 0 / 11 | 0.882 | 0.952 | 0 | 0 |
| layerweave-code | open1 | lifted (round 3 push) | 32 | 32 | 7.7 | 59.1 |  | 0.999 | 1.006 | 0 | 0 |
| layerweave-code | open1 | round 4 code | 32 | 32 | 982.0 | 1494.6 | 4 / 0 / 16.5 | 0.963 | 0.936 | 0 | 0 |
| layerweave-code | open1 | round 5 code | 32 | 32 | 797.6 | 978.5 | 4 / 0 / 16.5 | 0.929 | 1.026 | 0 | 0 |
| synthetic-dep-12000 | open1 | lifted (round 3 push) | 24 | 24 | 23.1 | 115.0 |  | 1.002 | 1.002 | 0 | 0 |
| synthetic-dep-12000 | open1 | round 4 code | 24 | 24 | 1120.8 | 2784.3 | 4 / 0 / 49.5 | 0.961 | 0.708 | 0 | 0 |
| synthetic-dep-12000 | open1 | round 5 code | 24 | 24 | 1132.4 | 3523.8 | 4 / 0 / 49.5 | 0.887 | 0.749 | 0 | 0 |
| synthetic-dep-3000 | open-all | lifted (round 3 push) | 24 | 23 | 252.6 | 591.5 |  | 1.004 | 1.026 | 0 | 0 |
| synthetic-dep-3000 | open-all | round 4 code | 24 | 24 | 392.6 | 1887.6 | 16.5 / 0 / 334.5 | 0.991 | 0.772 | 0 | 0 |
| synthetic-dep-3000 | open-all | round 5 code | 24 | 24 | 350.8 | 1762.5 | 16.5 / 0 / 334.5 | 1.060 | 1.010 | 0 | 0 |
| layerweave-code | open-all | lifted (round 3 push) | 24 | 23 | 380.8 | 539.3 |  | 1.001 | 0.974 | 0 | 0 |
| layerweave-code | open-all | round 4 code | 24 | 24 | 5438.7 | 9245.6 | 10.5 / 0 / 146 | 0.967 | 0.921 | 0 | 0 |
| layerweave-code | open-all | round 5 code | 24 | 24 | 5779.6 | 8713.6 | 10.5 / 0 / 146 | 1.007 | 1.307 | 0 | 0 |
| synthetic-dep-12000 | open-all | lifted (round 3 push) | 12 | 9 | 946.5 | 1596.3 |  | 1.000 | 0.998 | 0 | 0 |
| synthetic-dep-12000 | open-all | round 4 code | 12 | 12 | 1311.2 | 6692.8 | 4.5 / 0 / 1575 | 0.994 | 0.748 | 0 | 0 |
| synthetic-dep-12000 | open-all | round 5 code | 12 | 12 | 1178.6 | 6945.8 | 4.5 / 0 / 1575 | 1.068 | 0.820 | 0 | 0 |


- `individual` toggles are the same in round 4 and round 5 within the noise (the step changes the layout of the containers laid out, not which ones): `collapsed`/`open1` at 12k 727 to 1132 ms against 1620 to 3520 ms for the full separate layout (`SEPARATE_ASM` in an earlier run: 340 to 390 ms at 12k with everything open
  when the load was 3 to 5; the table above was measured at 13 to 16). The lifted push is 3.8 to 23 ms where it applies.
- Where the time goes in a toggle with everything open at 12k (load 3 to 5, before the variable was removed): assembly 115 ms (composition 9.6, geometry 0.2, `placed_snapshot` 0.5, `finish_routes` 100: port resolution 44, copy of the routes 16, boundary crossings 44), `prepare` 54, plan 11, the levels
  about 150 (signature hashing of 1 550 containers and the few laid out). The copy of the routes in `finish_routes` is gone (2 to 3 ms); the others are O(E) in the generic code (`resolve_with`, `ports::boundaries`) and are not made incremental: re-composing only the edges whose pieces changed still leaves these two, and the boundary crossings of the
  separate path are the container ports, so they could be derived from the pieces, which needs a check that the result is the same as `ports::boundaries`. **Incremental assembly is not built.**

## Verdict of round 5

- Gate for `individual` (criteria of round 3): 1 geometry, 2 complete edges in logical direction, 3 no hits and no traversals: pass in every row. 5 bends and crossings: **tolerant pass** (at most +10 %) at every size of `synthetic-dep` (bends +3.0 %, +3.3 %, +2.8 %; crossings +6.7 %, +4.9 %, +2.4 %) and of
  `synthetic` at 12k and 24k (bends +1.1 %, +0.5 %; crossings -0.6 %, -0.9 %); **not at synthetic 3k** (crossings +11.3 %, bends +4.2 %); strict pass at none for bends. 4 no shared lines: **fails**, 0 at synthetic-dep 3k, 1 to 26 elsewhere (the default has 0 to 5).
  So `individual` passes the gate except criterion 4 and synthetic 3k crossings.
- Time against the default: 1.6x to 2.2x on 8 threads at 12k and 24k (loaded machine), about 1x on one thread at 24k.
- Open: the shared pairs (the root's track assignment; the step of `absorb_border_jog` adds 14 at the root), a carry that survives the aggregation (not possible with one edge per end pair), incremental assembly and the O(E) `prepare`, port resolution and boundary
  crossings, an order for the toggled drawing (the proxy plan: cache the plan's ranks with the containers), the 3k random form, an idle machine, a real export.
