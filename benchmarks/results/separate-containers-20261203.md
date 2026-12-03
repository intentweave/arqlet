# `separateContainers` spike: every container laid out on its own (2026-12-03)

Measurement of the spike behind `LayoutOptions::separateContainers` ([ADR 0037](../../docs/adr/0037-separate-containers.md),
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
