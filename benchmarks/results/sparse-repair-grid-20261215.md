# `sparseRepairGrid`: remaining routes through boxes, causes and fixes (#203), 2026-12-15

Machine: Apple M3 (8 cores, 16 GB), macOS, rustc 1.99.0, Node 24.21. Revisions: the baseline is main `b23e3333` (the
option as merged in #216, called `on0` below); the fix is the same tree with the changes of this branch (`on`).
Build: `cargo build --release --locked -p arqlet-runtime --bin layout-command --bin bench --features
arqlet-runtime/benchmark-timings`, `CARGO_BUILD_JOBS=3`. Seeds: those of the generated views (`bus-mesh.mjs`, seed in
each view's name; `generate.py` datasets for the corpus views). **The machine was heavily loaded by other work**: the
1-minute load was 14.9 to 90.9 (median 28.9) during the timing runs, 30 to 50 during the quality runs. Counts, metrics
and drawings do not depend on it; times do, so only ratios of medians of three interleaved runs are given, and no
instruction counts were taken (CPU seconds, user plus system, from `wait4`).

Commands (`DIR` any scratch directory; `main` and `new` are the release `layout-command` of the baseline and of this
branch; the first two arms use the same binary with the option off and on):

```sh
python3 benchmarks/generate.py --no-manifest
python3 benchmarks/experiments/router_grid.py --work DIR --out before.jsonl --views report,other,large \
    --arm off=main --arm on=main,on --limit 600
python3 benchmarks/experiments/router_grid.py --work DIR --out after.jsonl --views report,other,large \
    --arm on=new,on --limit 600
python3 benchmarks/experiments/router_grid.py --work DIR --out times.jsonl --views report,other,large --runs 3 --times \
    --arm base=main --arm on=new,on --limit 600
LAYOUT_COMMAND=new node benchmarks/eval/sparse-grid-elk.mjs 60,200,500,7 40,200,500,7 100,120,500,7 150,200,600,7 \
    80,300,900,7 100,240,1000,7        # elk-rs (@openedges/elk-layout 0.12.1) on the same graphs
python3 benchmarks/experiments/router_grid.py --summarize before.jsonl after.jsonl --base off
```

Records are not committed (they hold the generated views' digests only); the tables below are the `--summarize` output.

## Result

- **Router routes through drawn boxes, 24 generated views: off 1 091, `on0` 52, `on` 0.** The 59 routes through boxes that
  the table's sum also shows are the corpus view `mixed-large`, which is within the bound (and unchanged by the option).
- **Lines through nodes (metrics): off 10 048, `on0` 1 529, `on` 1 306.** All of the remaining 1 306 are on the 18
  views with buses: the 6 generated views without a bus have 3 741 (off), 66 (`on0`), **0** (`on`), and `mixed-large` and the
  flat `large-*` views 0. What remains are the bus taps (521 tap routes through boxes, unchanged by the option; their
  causes are in `router-sparse-grid-20261126.md`, last section; separate issue #220), not the router.
- Edges complete in logical direction: no missing route and no route off its boxes that the baseline did not have (75 routes
  end beside their end's box on every arm, 42 of them on the generated views: bus taps and straight edges; `newlyOffTheirBoxes` 0). Geometry issues equal on
  every arm (326, all on main), sibling overlaps equal (39), boxes and area unchanged.
- Views within the bound are drawn as before: option off, the default fingerprints (14 datasets, `bench --limit 100
  --reps 1 --threads 1,4`) against `fingerprints-20261212-default-0.16.0.jsonl` by `fingerprint_compare.py`: "metadata
  only" on all 14 (layerweave-code is not in this run). Option on: the 4 views drawn the same as off are unchanged.
- The cost of closing the last routes: **shared line pairs rise**, 367 930 (off) / 311 834 (`on0`) to 458 716 (`on`) in sum,
  more than off on 15 of the 24 views (`on0`: 9). Routes that have no way but a channel of no width run on its one line,
  and routes that share a channel share its line.

## Causes of the remaining 52 routes (`on0`), found with an instrumented build

Instrumented: for each repair that found no route, the ends, the obstacles near them and the cells the search reached
(not committed). The 52 are 8 + 10 + 34 routes on three views. Two causes, both under the option only:

1. **Boxes that touch leave a channel of no width (45 routes: 8 of `mesh-100-0-240-1000-s7`, 3 of
   `mesh-150-0-200-600-s7`, 34 of `mesh-200-60-240-800-s31`; the 34 were closed by this fix alone, the others
   were diagnosed in the pocket form below).** The repair's obstacles are the boxes grown by
   the router's clearance (12). The layout leaves exactly twice the clearance between siblings, so after the growth the
   boxes touch: the way between them is one line, on the shared edge, which a segment may run along (it is not inside
   either box). `sparse_lines` gave a touching edge no line (edges closer than `EPS` are one), so ports in a pocket of
   such boxes had no way out: the search reached 230 to 460
   cells around the port. Fix: a second search of the sparse grid with a line on every edge where a box ends and another
   begins within `EPS` (`sparse_lines(..., touching)`), run only for a route that runs through a drawn box (the
   obstacle without its clearance) and had no way on the first grid. The earlier experiment that put these lines on
   every search (46 % more shared line pairs, 600 s on one view) is thereby limited to the routes that have no other way.
2. **A port closer to a neighbour than the shortest stub (7 routes of `mesh-150-0-200-600-s7`, left after the first fix).** The port is on the top of a
   container 12.4 units below a neighbour whose grown box ends 0.4 units above the port. The stub candidates (the
   clearance, 6 and 3 units, toward the route and outward) all run into the neighbour's grown box, so `search_turns`
   returned at once. Fix: for a route through a drawn box on the sparse grid, shorter stubs (1, 0.25, then none) are
   tried, so the route leaves along the 0.4-unit channel. The default stubs and every route that is not through a box
   are unchanged.

Not fixed (not the router): the bus taps, which `bus_line.rs` draws with a search of its own (a bound of 40 000 cells and a
window of 240 units, half a unit of free tolerance, the stretch along the bar). 521 tap routes through boxes remain, and
the 1 306 lines through nodes of the bus views; this is #220.

## Acceptance

`crates/runtime/tests/sparse_repair_grid.rs` (through `dispatch`): a generated view of 260 boxes over the bound
(60 units, 200 children, 500 edges, no bus: the Rust port of `bus-mesh.mjs 60 0 organic lines 200 500`). Without the
option 131 routes through boxes; with it 0, none missing, none off their boxes, and the answer with the option omitted
equals the one with it `false` and has no `sparseRepairGrid` key. With the baseline (`on0`) the same view has 11 routes
through boxes. Unit tests in `crates/routing`: `the_sparse_grid_runs_along_a_channel_of_no_width_only_when_it_must`,
`the_sparse_grid_leaves_a_port_in_a_gap_narrower_than_a_stub`.

## Gates

| Gate | Holds? |
| --- | --- |
| Valid geometry | yes: geometry issues, sibling overlaps, boxes and area equal to off on every view |
| Complete edges in logical direction | yes: 0 missing routes, 0 new routes off their boxes |
| 0 line-node hits | **not on views with buses** (1 306, all bus taps, #220); yes on every view without a bus (0 of 3 741) |
| Crossings against default | yes in sum (1 137 494 to 849 991 on the 24 views, with shared-endpoint crossings 204 987 to 85 756); more on 4 views |
| Bends against default | yes: 136 755 to 83 192, more on no view |
| Shared lines | **no**: 367 930 to 458 716 in sum, more on 15 of 24 views |
| Against elk-rs (6 bus-free views) | crossings: fewer than elk-rs on all 6; bends: 1.2 to 1.8 times elk-rs' (not parity); shared line pairs: elk-rs 0 (not parity); 0 line-node hits on all; area a tenth of elk-rs' |
| Timing | sum of the 28 medians 130.7 s to 117.5 s (-10 %); one view 6.1 times slower (`mesh-60-18-360-900-s37`, 0.69 to 4.15 s; the earlier record traces such rises to the layout's second routing pass, #219; not instrumented again), `mesh-80-0-300-900-s7` 1.29 times, the rest within 1.10 times or faster |
| Views within the bound and the default | yes (fingerprints, "metadata only"; the option off changes no byte) |

## Recommendation

Keep `sparseRepairGrid` off for now; do not change the default. Reasons: (1) line-node hits are 0 only on views without
buses; on bus views the 521 tap routes remain and need #220 first; (2) shared line pairs, ranked above crossings and
bends in the objectives, rise by a quarter in sum and on most views, the price of routes that now run on the single line
of a channel of no width; spreading them over the 24 units the layout leaves between the boxes (a track assignment after
the repair, or the second routing pass of #219) might remove part of it (not tried); (3) the elk-rs comparison
is not at parity on bends and shared lines (it uses ten times the area). What the option does give: routes through
boxes 1 091 to 0 and, with them, 3 741 to 0 lines through nodes on the views without buses, crossings -25 %, bends -39 %,
and a lower total time. If the shared lines are accepted as the price of valid routes, it can become the default
for views over the bound once #220 is done; that is the owner's decision.

## Quality, `on` (this branch) against off, every view

The table is `on` against off (`through boxes` router, taps; CPU seconds of one run each, under load); the sum table after it adds `on0`.

| View | Through boxes: router, taps | Lines through nodes | Shared line pairs | Crossings | Bends | Length | CPU s | In objective order |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| mesh-100-0-60-250-s7 | 0, 0 | 0 | 6888 | 5928 | 3356 | 670904 | 0.39 → 0.43 | same drawing |
| mesh-100-30-60-250-s7 | 19 → 0, 25 | 145 → 26 | 6505 → 6264 | 10831 → 8263 | 2969 → 1991 | 608311 → 606456 | 0.78 → 0.85 | better (lineNodeHits) |
| mesh-100-30-120-500-s7 | 11 → 0, 27 | 99 → 73 | 2888 → 6314 | 37547 → 24422 | 5128 → 3131 | 1192257 → 1216220 | 2.01 → 0.86 | better (lineNodeHits) |
| mesh-100-30-240-1000-s7 | 4 → 0, 20 | 109 → 73 | 15636 → 16820 | 174701 → 123811 | 10047 → 5879 | 3204652 → 3005008 | 6.53 → 6.51 | better (lineNodeHits) |
| mesh-100-30-0-0-s7 | 0, 1 | 4 | 237 | 1415 | 916 | 127239 | 0.46 → 0.56 | same drawing |
| mesh-100-0-120-500-s7 | 11 → 0, 0 | 61 → 0 | 3970 → 12560 | 39517 → 18848 | 5447 → 2810 | 1122033 → 1112395 | 2.16 → 0.81 | better (lineNodeHits) |
| mesh-100-0-240-1000-s7 | 178 → 0, 0 | 1296 → 0 | 46615 → 33176 | 117938 → 81367 | 8806 → 4832 | 3099018 → 3435385 | 1.21 → 1.68 | better (lineNodeHits) |
| mesh-100-30-60-250-s11 | 6 → 0, 32 | 145 → 36 | 1581 → 3259 | 23870 → 9635 | 4811 → 2077 | 922420 → 861678 | 3.32 → 1.59 | better (lineNodeHits) |
| mesh-100-30-60-250-s13 | 0, 10 | 28 | 1468 → 3473 | 14049 → 8450 | 2884 → 1924 | 513087 → 514738 | 1.11 → 0.67 | worse (sharedLinePairs) |
| mesh-100-30-120-500-s11 | 72 → 0, 27 | 433 → 54 | 19999 → 18471 | 36860 → 36906 | 5614 → 4152 | 1347012 → 1315680 | 1.60 → 1.72 | better (lineNodeHits) |
| mesh-100-30-120-500-s13 | 0, 31 | 93 | 7216 → 19963 | 62267 → 32985 | 5134 → 2930 | 1164318 → 1002583 | 3.21 → 0.96 | worse (sharedLinePairs) |
| mesh-200-60-120-500-s7 | 144 → 0, 66 | 2078 → 249 | 8329 → 17243 | 46741 → 46499 | 5161 → 4927 | 1640268 → 2075772 | 21.71 → 25.27 | better (lineNodeHits) |
| mesh-50-15-120-500-s7 | 15 → 0, 8 | 30 → 9 | 3037 → 10047 | 46641 → 24294 | 5245 → 2503 | 1180888 → 1102423 | 2.13 → 0.33 | better (lineNodeHits) |
| corpus:mixed-large | 59, 0 | 0 | 5 | 1030 | 150 | 218409 | 1.41 → 1.68 | same drawing |
| mesh-100-30-60-250-s17 | 0, 28 | 46 | 683 | 1350 | 1122 | 137715 | 0.57 → 0.59 | equal |
| mesh-100-30-120-500-s19 | 0, 15 | 24 | 5764 → 23374 | 75270 → 37035 | 5945 → 3213 | 1408266 → 1181707 | 3.06 → 1.01 | worse (sharedLinePairs) |
| mesh-100-30-240-1000-s23 | 0, 14 | 80 | 17056 → 61518 | 151691 → 77164 | 11110 → 5971 | 2740546 → 2169464 | 14.63 → 8.53 | worse (sharedLinePairs) |
| mesh-100-20-120-500-s29 | 99 → 0, 41 | 857 → 136 | 8348 → 9944 | 36428 → 35220 | 4858 → 3640 | 1150792 → 1518063 | 0.97 → 0.83 | better (lineNodeHits) |
| mesh-150-45-120-500-s7 | 35 → 0, 58 | 388 → 135 | 10758 → 14591 | 35457 → 36541 | 5869 → 3991 | 1236323 → 1264546 | 7.96 → 6.34 | better (lineNodeHits) |
| mesh-150-0-200-600-s7 | 72 → 0, 0 | 482 → 0 | 15674 → 22982 | 44199 → 30881 | 7750 → 3632 | 1684394 → 1688086 | 11.35 → 9.14 | better (lineNodeHits) |
| mesh-80-0-300-900-s7 | 218 → 0, 0 | 1902 → 0 | 36452 → 58391 | 78421 → 52598 | 7466 → 4552 | 2662764 → 3354565 | 0.88 → 0.91 | better (lineNodeHits) |
| mesh-200-60-240-800-s31 | 125 → 0, 58 | 926 → 98 | 71682 → 98441 | 115098 → 75282 | 10710 → 7182 | 3038787 → 3288675 | 31.89 → 35.16 | better (lineNodeHits) |
| mesh-300-90-120-500-s7 | 28 → 0, 43 | 261 → 63 | 2502 → 1820 | 69629 → 66233 | 4695 → 2843 | 7511010 → 7511132 | 2.38 → 2.94 | better (lineNodeHits) |
| mesh-480-0-60-250-s7 | 0, 0 | 0 | 828 → 500 | 8051 → 7975 | 1038 → 580 | 1254641 → 1255314 | 0.42 → 0.45 | better (sharedLinePairs) |
| mesh-60-18-360-900-s37 | 54 → 0, 17 | 561 → 79 | 73814 → 11757 | 108582 → 92645 | 10674 → 5038 | 3690355 → 3912793 | 0.80 → 4.87 | better (lineNodeHits) |
| large-500 | 0, 0 | 0 | 1 → 0 | 60 → 59 | 1276 → 1236 | 196325 → 196423 | 0.16 → 0.20 | better (sharedLinePairs) |
| large-1000 | 0, 0 | 0 | 2 → 7 | 44 → 37 | 2486 → 2426 | 2857924 → 2857890 | 0.51 → 0.64 | worse (sharedLinePairs) |
| large-2000 | 0, 0 | 0 | 0 | 130 | 5122 | 47468625 | 2.66 → 3.03 | same drawing |


### Sums over the 24 generated views

| | off (default) | on0 (main, option on) | on (this branch) |
| --- | --- | --- | --- |
| router routes through boxes | 1091 | 52 | 0 |
| bus taps through boxes | 521 | 521 | 521 |
| lineNodeHits | 10048 | 1529 | 1306 |
| crossings | 1137494 | 937879 | 849991 |
| sharedEndpointCrossings | 204987 | 134373 | 85756 |
| bends | 136755 | 83190 | 83192 |
| length | 43308001 | 45393787 | 44328540 |
| sharedLinePairs | 367930 | 311834 | 458716 |
| hugPairs | 18076 | 15224 | 14586 |

## Time

CPU seconds (user plus system) of one `layout-command` import, release build, baseline (option off) and this branch (option on) in turn, 3 runs each. 1-minute load: 14.9 to 90.9, median 28.9

| View | CPU s, base: median (range) | CPU s, on: median (range) | Ratio of the medians | Runs |
| --- | --- | --- | --- | --- |
| mesh-100-0-60-250-s7 | 0.41 (0.41 to 0.41) | 0.41 (0.40 to 0.42) | 1.01 | 3 |
| mesh-100-30-60-250-s7 | 0.80 (0.80 to 0.81) | 0.79 (0.79 to 0.80) | 0.99 | 3 |
| mesh-100-30-120-500-s7 | 2.10 (2.09 to 2.10) | 0.83 (0.82 to 0.85) | 0.40 | 3 |
| mesh-100-30-240-1000-s7 | 7.79 (5.48 to 7.87) | 6.11 (3.36 to 6.17) | 0.78 | 3 |
| mesh-100-30-0-0-s7 | 0.31 (0.31 to 0.39) | 0.32 (0.31 to 0.41) | 1.02 | 3 |
| mesh-100-0-120-500-s7 | 2.09 (1.80 to 2.45) | 0.68 (0.65 to 0.80) | 0.33 | 3 |
| mesh-100-0-240-1000-s7 | 1.37 (1.35 to 1.38) | 1.47 (1.47 to 1.60) | 1.07 | 3 |
| mesh-100-30-60-250-s11 | 2.84 (2.25 to 3.44) | 1.35 (0.90 to 1.48) | 0.48 | 3 |
| mesh-100-30-60-250-s13 | 1.07 (1.01 to 1.12) | 0.62 (0.55 to 0.62) | 0.57 | 3 |
| mesh-100-30-120-500-s11 | 1.74 (1.72 to 1.74) | 1.64 (1.51 to 1.65) | 0.94 | 3 |
| mesh-100-30-120-500-s13 | 3.33 (2.94 to 3.45) | 0.87 (0.87 to 0.91) | 0.26 | 3 |
| mesh-200-60-120-500-s7 | 23.02 (22.78 to 23.21) | 23.46 (23.42 to 23.54) | 1.02 | 3 |
| mesh-50-15-120-500-s7 | 2.28 (2.28 to 2.34) | 0.30 (0.29 to 0.32) | 0.13 | 3 |
| corpus:mixed-large | 1.57 (1.55 to 1.59) | 1.55 (1.52 to 1.61) | 0.99 | 3 |
| mesh-100-30-60-250-s17 | 0.56 (0.56 to 0.57) | 0.52 (0.51 to 0.54) | 0.92 | 3 |
| mesh-100-30-120-500-s19 | 3.34 (3.24 to 3.46) | 0.91 (0.89 to 0.93) | 0.27 | 3 |
| mesh-100-30-240-1000-s23 | 14.10 (13.35 to 16.25) | 9.04 (8.36 to 9.24) | 0.64 | 3 |
| mesh-100-20-120-500-s29 | 1.07 (1.02 to 1.07) | 1.06 (1.03 to 1.07) | 1.00 | 3 |
| mesh-150-45-120-500-s7 | 8.40 (7.89 to 8.40) | 8.58 (7.81 to 8.61) | 1.02 | 3 |
| mesh-150-0-200-600-s7 | 11.96 (10.16 to 12.35) | 12.19 (11.52 to 12.21) | 1.02 | 3 |
| mesh-80-0-300-900-s7 | 0.91 (0.90 to 0.91) | 1.17 (1.12 to 1.19) | 1.29 | 3 |
| mesh-200-60-240-800-s31 | 32.81 (29.59 to 33.07) | 33.20 (32.60 to 34.24) | 1.01 | 3 |
| mesh-300-90-120-500-s7 | 2.48 (2.42 to 2.49) | 2.73 (2.54 to 2.77) | 1.10 | 3 |
| mesh-480-0-60-250-s7 | 0.30 (0.28 to 0.30) | 0.30 (0.30 to 0.34) | 1.03 | 3 |
| mesh-60-18-360-900-s37 | 0.69 (0.64 to 0.85) | 4.15 (3.31 to 4.38) | 6.06 | 3 |
| large-500 | 0.18 (0.17 to 0.18) | 0.19 (0.17 to 0.19) | 1.06 | 3 |
| large-1000 | 0.56 (0.55 to 0.56) | 0.58 (0.57 to 0.59) | 1.05 | 3 |
| large-2000 | 2.61 (2.54 to 2.69) | 2.43 (1.93 to 2.85) | 0.93 | 3 |
| sum of the medians | 130.67 | 117.46 | 0.90 | |

## elk-rs on the same graphs (no bus views)

`benchmarks/eval/sparse-grid-elk.mjs`: elk-rs (`@openedges/elk-layout` 0.12.1, layered, orthogonal, hierarchy included, uniform direction, as `compare.mjs` gives it) and Arqlet with the option off and on, scored by the same `metrics` operation. View = units, children, edges, seed of `bus-mesh.mjs` with no bus. Crossings include those of edges with a common end. Load 30 to 40 during the runs.

| View | Engine | Lines through nodes | Crossings | Bends | Shared line pairs | Hugging pairs | Area (million) | Length |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 60,200,500,7 | arqlet | 1065 | 20770 | 4718 | 6004 | 333 | 13.2 | 1093927 |
| 60,200,500,7 | arqlet sparseRepairGrid | 0 | 20641 | 2718 | 11833 | 352 | 13.2 | 1582738 |
| 60,200,500,7 | elk-rs | 0 | 23438 | 1728 | 0 | 49 | 124.4 | 4947723 |
| 40,200,500,7 | arqlet | 471 | 18840 | 4704 | 10944 | 388 | 10.7 | 1091878 |
| 40,200,500,7 | arqlet sparseRepairGrid | 0 | 17487 | 2558 | 15429 | 401 | 10.7 | 1284556 |
| 40,200,500,7 | elk-rs | 0 | 23180 | 1722 | 0 | 36 | 112.9 | 5087611 |
| 100,120,500,7 | arqlet | 61 | 39517 | 5447 | 3970 | 344 | 10.6 | 1122033 |
| 100,120,500,7 | arqlet sparseRepairGrid | 0 | 18848 | 2810 | 12560 | 132 | 10.6 | 1112395 |
| 100,120,500,7 | elk-rs | 0 | 20463 | 1952 | 0 | 64 | 107.1 | 3366243 |
| 150,200,600,7 | arqlet | 482 | 44199 | 7750 | 15674 | 451 | 17.6 | 1684394 |
| 150,200,600,7 | arqlet sparseRepairGrid | 0 | 30881 | 3632 | 22982 | 407 | 17.6 | 1688086 |
| 150,200,600,7 | elk-rs | 0 | 33344 | 2070 | 0 | 78 | 184.4 | 5936367 |
| 80,300,900,7 | arqlet | 1902 | 78421 | 7466 | 36452 | 705 | 18.1 | 2662764 |
| 80,300,900,7 | arqlet sparseRepairGrid | 0 | 52598 | 4552 | 58391 | 196 | 18.1 | 3354565 |
| 80,300,900,7 | elk-rs | 0 | 77232 | 3206 | 0 | 79 | 309.3 | 15334785 |
| 100,240,1000,7 | arqlet | 1296 | 117938 | 8806 | 46615 | 658 | 24.7 | 3099018 |
| 100,240,1000,7 | arqlet sparseRepairGrid | 0 | 81367 | 4832 | 33176 | 142 | 24.7 | 3435385 |
| 100,240,1000,7 | elk-rs | 0 | 91919 | 3904 | 0 | 81 | 308.2 | 13716663 |
