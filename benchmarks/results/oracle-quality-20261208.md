# Comparison oracle, step 2: layout time, memory and quality by view size (#452), 2026-12-08

Status: first baseline, measured. Evaluation only; nothing here is a recommendation to adopt or replace a part (that needs an ADR, `docs/competitive-analysis.md` section 9 stays preliminary).
Driver: `benchmarks/eval/oracle-quality.mjs` (with `oracle-engine-run.mjs` for the external engines, `oracle-summary.mjs` for the tables), raw rows
`oracle-quality-20261208.jsonl` beside this file (`oracle-quality.sh` is the script of the run). Step 1 (stability) is `oracle-stability-20261208.md`.

## Setup

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0), Node v24.21.0, rustc 1.99.0. Shared machine; the 1-minute load average is in every row of the raw file
  (start and end of each series); **no row of this run is above load 4** (range 1.9 to 2.3), so the times are not marked indicative. Another process may still have run at
  load 2.
- Revision: the rows of the raw file carry `1acdbb9 (+ uncommitted changes)`: the run was made from the base `e64a703` (0.14.1) plus the first commits of the branch and uncommitted edits of the drivers
  (`oracle-quality.mjs`: the node limit of the re-import of the view and the node-count check; `oracle-summary.mjs`; `oracle_chain.rs`: the `import` subcommand, used for the in-process rows only after the run of the table).
  No engine code (`crates/*` other than the example driver) differed from `e64a703` in any of them, and the `graph` generator and the `layout-command` binary used for the numbers are the same in the final tree
  (the final tree adds the columns `wallMsMedian` to the summary and a `loadWaitTimedOut` field to new rows only). The numbers were not re-measured from the final committed tree (re-runs were stopped on request).
  Arqlet build: `cargo build --release`
  (thin LTO), `target/release/layout-command`, default options (single pass is the default since engine 0.2; `localToggleAuto` does not act on an import).
- External engines (exact pins, `benchmarks/eval/package.json`): elkjs 0.12.0; elk-rs = `@openedges/elk-layout` 0.12.1. Same adapter as the earlier comparisons
  (`benchmarks/eval/elk-adapter.mjs`): layered, ORTHOGONAL routing, INCLUDE_CHILDREN, leaves 180 x 54, containers sized by ELK, direction of the view.
- Views: Arqlet's bounded views (`import` with a node limit) of the synthetic graph of `crates/runtime/examples/oracle_chain.rs` (24 000 source nodes, the generator of ADR 0037 and of
  the patch drivers: package > dir > file > function, 70 % of the edges inside a file) at limits 150, 500, 1500, 3000, 6000 and 10 000, plus the 39 public benchmark datasets at the
  150-node limit of the earlier grid. The limit counts leaves; the view then has more nodes with its containers (307, 926, 2 521, 4 614, 8 357, 12 865 nodes). 10 000 is the largest
  limit the engine accepts (`View limit must be between 1 and 10000`), so the largest view is 12 865 nodes, not more.
- Every engine receives the same view graph. Arqlet gets it as a graph and a limit equal to the one that made it (the run checks that the node count is unchanged), so its input is the
  view and not the 24k source; ELK gets nodes, parents, edges.
- Runs: 3 repetitions per cell, each in its own process (median reported; min and max are in the raw rows); a 120 s timeout per run (`SIGKILL`), recorded in every row. **No run timed out or failed.**
  Slow runs (above 30 s wall) would be measured fewer times; none occurred.
- Time, two bases (both are in every row): **process wall time** of the whole process for every engine (`wallMsMedian`: process start, reading the view, layout and writing the answer; for ELK also the module start-up,
  one 40-node warm-up layout and writing the output file; for Arqlet the whole snapshot as JSON), and **layout time**: for ELK the in-process `layout()` call after the warm-up (conversion excluded), for Arqlet its process wall
  time (it has no separate in-process figure in the run; the rows `arqlet-in-process-import` below give one that also includes the selection of the view). The headline ratio is the process-wall one;
  the layout-only ratio is given next to it. No claim is made that either basis favours one engine. In-process time of Arqlet's
  default import, which includes the selection of the bounded view from the 24k source graph (rows `arqlet-in-process-import`, median of 3 after a warm-up, load 2.45):
  91 ms (limit 150), 190 ms (500), 594 ms (1500), 1 264 ms (3000), 3 531 ms (6000), 7 853 ms (10 000). At the large sizes it agrees with the wall time of the table; at 150 the selection from 24k
  nodes is the larger part of it.
- Memory: peak resident set of the process from `/usr/bin/time -l`; the table gives the maximum over the runs of a cell, while all times are medians of the runs. A node process starts at about 55 MB (elk-rs) to 100 MB (elkjs), so small-view figures for ELK are mostly the runtime;
  Arqlet's native process starts at about 10 MB. Not a counted heap and not comparable below a few hundred nodes.
- Settings of both sides (nothing was tuned for either): ELK gets its defaults except the options of the adapter (layered, ORTHOGONAL, INCLUDE_CHILDREN, direction of the view): node-to-node spacing 20, spacing between layers 20,
  edge-to-node 10, edge-to-edge 10, container padding 12 (measured on the output: leaves 20 apart, containers inset 12), no ports (edges attach to the node borders), leaves 180 x 54. Arqlet gets its defaults: `nodeSpacing` 24, `layerSpacing` 64
  (with `channelsByDemand` the channels take what their tracks need), `requiredClearance` 6, node margin 12, ports resolved by the engine (no explicit ports in the synthetic graph), leaves 180 x 54 as well, containers sized by the engine.
  So the two sides do not use equal spacings; the base gaps alone favour ELK in area (`docs/configuration.md`, *Spacing and area*: `nodeSpacing` 16 gave 10 % less area on the layered views).
- Quality: the `metrics` operation of `layout-command` (`crates/scene/src/metrics.rs`) on each engine's output, the same code for all, none skipped; the raw rows carry all of its fields
  (crossings, bends, area, length, line-node hits, sibling overlaps, shared lines and more). Area is the bounding box.

## Result by view size (synthetic, uniform layered view)

| view nodes | engine | layout time ms (Arqlet: process wall) | process wall ms | peak RSS MB (max of runs) | crossings | bends | area (M) | length (k) | line-node hits |
|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 307 | Arqlet | 45 | 45 | 26 | 172 | 540 | 99.6 | 341 | 0 |
| | elk-rs | 24 | 57 | 70 | 208 | 516 | 41.8 | 245 | 0 |
| | elkjs | 203 | 315 | 212 | 202 | 480 | 43.4 | 248 | 0 |
| 926 | Arqlet | 147 | 147 | 55 | 762 | 1 690 | 768.6 | 1 676 | 0 |
| | elk-rs | 81 | 117 | 98 | 979 | 1 486 | 398.1 | 1 479 | 0 |
| | elkjs | 518 | 635 | 309 | 916 | 1 508 | 377.7 | 1 477 | 0 |
| 2 521 | Arqlet | 556 | 556 | 167 | 8 385 | 5 408 | 7 312 | 17 776 | 0 |
| | elk-rs | 279 | 321 | 180 | 8 137 | 5 120 | 3 243 | 13 813 | 0 |
| | elkjs | 1 789 | 1 913 | 418 | 8 222 | 5 032 | 3 546 | 14 920 | 0 |
| 4 614 | Arqlet | 1 242 | 1 242 | 347 | 36 572 | 11 828 | 16 954 | 56 552 | 0 |
| | elk-rs | 646 | 695 | 290 | 39 263 | 11 192 | 9 029 | 47 472 | 0 |
| | elkjs | 3 935 | 4 080 | 626 | 40 306 | 11 134 | 9 086 | 47 237 | 0 |
| 8 357 | Arqlet | 3 515 | 3 515 | 818 | 181 256 | 26 556 | 88 183 | 269 489 | 0 |
| | elk-rs | 1 911 | 1 980 | 546 | 182 037 | 25 512 | 38 641 | 213 759 | 0 |
| | elkjs | 9 517 | 9 785 | 1 320 | 180 469 | 24 944 | 40 336 | 223 867 | 0 |
| 12 865 | Arqlet | 7 665 | 7 665 | 1 498 | 569 832 | 48 644 | 484 721 | 1 132 669 | 0 |
| | elk-rs | 4 354 | 4 458 | 918 | 572 144 | 47 484 | 119 973 | 689 954 | 0 |
| | elkjs | 21 473 | 21 772 | 2 487 | 572 646 | 48 506 | 121 954 | 684 897 | 0 |

(Times are medians of 3; the tables below the findings give every row, with the load of each.)

## Result on the 39 benchmark views at limit 150 (sums over the views; times and memory are medians over the views)

| engine | views ok | crossings | bends | line-node hits | area (M) | length (k) | layout time ms (median over views) | peak RSS MB (median over views of the max of runs) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Arqlet | 39 of 39 | 2 580 | 4 511 | 0 | 352 | 2 733 | 8.8 | 11 |
| elk-rs | 39 of 39 | 2 044 | 4 852 | 0 | 186 | 2 403 | 2.5 | 57 |
| elkjs | 39 of 39 | 2 088 | 4 838 | 0 | 181 | 2 343 | 29.2 | 105 |

Caveat for this table: Arqlet lays each view out with the strategies and directions the data carries (organic, radial, per-container directions); ELK gets the layered algorithm in the
view's default direction only (as in `docs/comparison.md`), so the 39 views are not like-for-like. The synthetic views above are uniform layered.

## Findings (numbers only; no gate, no recommendation)

- Time, process wall time against process wall time (`wallMsMedian`): Arqlet takes 0.80 times elk-rs at 307 nodes, 1.25 at 926 and 1.72 to 1.79 at 2 521 to 12 865 nodes; elkjs takes 4.9 to 6.0 times elk-rs (5.5 at 307, 4.9 at 12 865).
  Layout time against layout time (ELK `layout()` against Arqlet's process wall time): elk-rs is 1.76 to 1.99 times faster than Arqlet at every size, and elkjs 4.9 to 8.4 times slower than elk-rs. At small sizes the fixed cost of
  starting a Node process and loading the ELK module is most of ELK's wall time (57 ms at 307 nodes against a layout time of 24 ms).
  Arqlet's in-process import time (values above) is within 3 % of its wall time at the 6 000 and 10 000 limits.
- Memory: at 12 865 nodes the peak is 1.5 GB (Arqlet), 0.92 GB (elk-rs), 2.5 GB (elkjs). Below 2 500 nodes the native process is the smallest.
- Crossings: Arqlet 17 to 22 % fewer than elk-rs at 307 and 926 nodes, 3 % more at 2 521, 7 % fewer at 4 614, 0.4 % fewer at 8 357 and 12 865 nodes. On the 39 small views Arqlet has 26 % more crossings than elk-rs.
- Bends: on the synthetic views Arqlet has 2 to 14 % more bends than elk-rs at every size (14 % at 926 nodes, 2 % at 12 865). On the 39 small views it has 7 % fewer.
- Area: 1.9 to 2.4 times that of ELK from 307 to 8 357 nodes, 4.0 times at 12 865 nodes; length 1.1 to 1.4 times, 1.64 times at 12 865 nodes. This is the gap the earlier evaluation (2.5 to 10 times in area) already named.
  At 12 865 nodes the bounding box of Arqlet is 446 k wide and 1 088 k tall against 510 k by 235 k for elk-rs: the height grew 3.6 times from 8 357 nodes (302 k) while the nodes grew 1.5 times, and the 103 top-level packages
  fill only 1 % of the box (2 % at 8 357, 4 % at 4 614). Not investigated further.
- Line-node hits: 0 in every row of every engine; sibling overlaps 0.
- Not found by this run: any timeout or failure at 120 s up to 12 865 nodes.

## Not run

- **Graphviz dot**: not installed on this machine (`dot -V` not found); no system package was installed. Nothing is reported for it. (An npm WASM build of Graphviz exists; it would measure a different build with different time and memory behavior, so it was not substituted.)
- **MSAGL**: no .NET runtime on this machine; the JS port was not pinned and run in this pass.
- **OGDF Sugiyama**: not built here; it is GPL and would only run as a separate process from a pinned release; not run.
- Peak memory is the process peak, not a counted heap; the "counted heap" of `memory-1m-20261128.md` is not repeated.

## All rows

| view | nodes | edges | engine | status | layout ms (median of runs; Arqlet: process wall) | process wall ms (median) | peak RSS MB (max over runs) | crossings | bends | line-node hits | area | length | sibling overlaps | load (start/end) |
|---|---:|---:|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| synthetic-24k limit 150 | 307 | 194 | arqlet | ok | 45.42 (3) | 45.42 | 25.89 | 172 | 540 | 0 | 99.63 M | 341.1 k | 0 | 2.19/2.19 |
| synthetic-24k limit 150 | 307 | 194 | elk-rs | ok | 24.34 (3) | 57.04 | 69.94 | 208 | 516 | 0 | 41.76 M | 244.6 k | 0 | 2.19/2.19 |
| synthetic-24k limit 150 | 307 | 194 | elkjs | ok | 203.45 (3) | 315.35 | 212.41 | 202 | 480 | 0 | 43.44 M | 248.1 k | 0 | 2.19/2.19 |
| synthetic-24k limit 500 | 926 | 629 | arqlet | ok | 147.15 (3) | 147.15 | 54.81 | 762 | 1690 | 0 | 768.63 M | 1675.9 k | 0 | 2.19/2.19 |
| synthetic-24k limit 500 | 926 | 629 | elk-rs | ok | 80.91 (3) | 117.28 | 97.84 | 979 | 1486 | 0 | 398.06 M | 1478.6 k | 0 | 2.19/2.19 |
| synthetic-24k limit 500 | 926 | 629 | elkjs | ok | 518.39 (3) | 634.98 | 308.95 | 916 | 1508 | 0 | 377.65 M | 1476.5 k | 0 | 2.19/2.26 |
| synthetic-24k limit 1500 | 2521 | 1902 | arqlet | ok | 556.4 (3) | 556.4 | 166.66 | 8385 | 5408 | 0 | 7312.08 M | 17776.4 k | 0 | 2.26/2.26 |
| synthetic-24k limit 1500 | 2521 | 1902 | elk-rs | ok | 279.11 (3) | 320.59 | 180.38 | 8137 | 5120 | 0 | 3243.46 M | 13813.1 k | 0 | 2.26/2.26 |
| synthetic-24k limit 1500 | 2521 | 1902 | elkjs | ok | 1788.7 (3) | 1912.66 | 418 | 8222 | 5032 | 0 | 3545.75 M | 14920.4 k | 0 | 2.26/2.32 |
| synthetic-24k limit 3000 | 4614 | 3913 | arqlet | ok | 1242.19 (3) | 1242.19 | 347.2 | 36572 | 11828 | 0 | 16954.33 M | 56552.1 k | 0 | 2.21/2.21 |
| synthetic-24k limit 3000 | 4614 | 3913 | elk-rs | ok | 646.08 (3) | 695.46 | 289.72 | 39263 | 11192 | 0 | 9029.13 M | 47471.7 k | 0 | 2.21/2.2 |
| synthetic-24k limit 3000 | 4614 | 3913 | elkjs | ok | 3934.75 (3) | 4079.96 | 625.53 | 40306 | 11134 | 0 | 9086.49 M | 47237.2 k | 0 | 2.2/2.16 |
| synthetic-24k limit 6000 | 8357 | 8125 | arqlet | ok | 3514.5 (3) | 3514.5 | 817.95 | 181256 | 26556 | 0 | 88182.71 M | 269488.9 k | 0 | 2.07/2.23 |
| synthetic-24k limit 6000 | 8357 | 8125 | elk-rs | ok | 1910.94 (3) | 1979.72 | 545.53 | 182037 | 25512 | 0 | 38641.31 M | 213759.4 k | 0 | 2.13/2.12 |
| synthetic-24k limit 6000 | 8357 | 8125 | elkjs | ok | 9516.7 (3) | 9784.66 | 1320.42 | 180469 | 24944 | 0 | 40335.74 M | 223867.4 k | 0 | 2.12/1.99 |
| synthetic-24k limit 10000 | 12865 | 14258 | arqlet | ok | 7664.87 (3) | 7664.87 | 1497.91 | 569832 | 48644 | 0 | 484721.06 M | 1132669.3 k | 0 | 2.08/2.05 |
| synthetic-24k limit 10000 | 12865 | 14258 | elk-rs | ok | 4354.21 (3) | 4458.21 | 918.13 | 572144 | 47484 | 0 | 119972.69 M | 689953.8 k | 0 | 2.04/1.88 |
| synthetic-24k limit 10000 | 12865 | 14258 | elkjs | ok | 21473.4 (3) | 21771.53 | 2487.09 | 572646 | 48506 | 0 | 121954 M | 684896.8 k | 0 | 1.97/1.88 |
| activity-order limit 150 | 31 | 40 | arqlet | ok | 7.16 (3) | 7.16 | 11.7 | 69 | 79 | 0 | 1.94 M | 21.9 k | 0 | 1.89/1.89 |
| activity-order limit 150 | 31 | 40 | elk-rs | ok | 3.3 (3) | 39 | 57.47 | 29 | 90 | 0 | 1.62 M | 29.2 k | 0 | 1.89/1.89 |
| activity-order limit 150 | 31 | 40 | elkjs | ok | 42.33 (3) | 158.48 | 109.3 | 24 | 80 | 0 | 1.58 M | 31.7 k | 0 | 1.89/1.89 |
| arqlet-pipeline limit 150 | 32 | 33 | arqlet | ok | 6.92 (3) | 6.92 | 11.44 | 22 | 78 | 0 | 3.39 M | 18.2 k | 0 | 1.89/1.89 |
| arqlet-pipeline limit 150 | 32 | 33 | elk-rs | ok | 2.9 (3) | 35.51 | 57.39 | 5 | 56 | 0 | 1.96 M | 17.4 k | 0 | 1.89/1.89 |
| arqlet-pipeline limit 150 | 32 | 33 | elkjs | ok | 36.06 (3) | 152.33 | 117.59 | 5 | 50 | 0 | 2.03 M | 15.3 k | 0 | 1.89/1.89 |
| bpmn-pools limit 150 | 26 | 24 | arqlet | ok | 6.08 (3) | 6.08 | 11.03 | 10 | 59 | 0 | 1.94 M | 14.4 k | 0 | 1.89/1.89 |
| bpmn-pools limit 150 | 26 | 24 | elk-rs | ok | 2.53 (3) | 35.35 | 57.25 | 3 | 32 | 0 | 0.85 M | 14.3 k | 0 | 1.89/1.89 |
| bpmn-pools limit 150 | 26 | 24 | elkjs | ok | 30.6 (3) | 145.96 | 114.22 | 3 | 32 | 0 | 0.85 M | 14.3 k | 0 | 1.89/1.89 |
| can-bus limit 150 | 21 | 22 | arqlet | ok | 8.83 (3) | 8.83 | 10.48 | 0 | 32 | 0 | 1.21 M | 9.2 k | 0 | 1.89/1.89 |
| can-bus limit 150 | 21 | 22 | elk-rs | ok | 1.8 (3) | 34.1 | 56.97 | 5 | 30 | 0 | 0.71 M | 4.1 k | 0 | 1.89/1.89 |
| can-bus limit 150 | 21 | 22 | elkjs | ok | 24.38 (3) | 136.94 | 98.41 | 5 | 30 | 0 | 0.71 M | 4.1 k | 0 | 1.89/1.89 |
| cloud-architecture limit 150 | 34 | 32 | arqlet | ok | 8.96 (3) | 8.96 | 12.08 | 22 | 108 | 0 | 4.31 M | 34 k | 0 | 1.89/1.89 |
| cloud-architecture limit 150 | 34 | 32 | elk-rs | ok | 4.35 (3) | 37.03 | 57.84 | 15 | 106 | 0 | 1.88 M | 28.1 k | 0 | 1.89/1.89 |
| cloud-architecture limit 150 | 34 | 32 | elkjs | ok | 48.74 (3) | 165.54 | 119.08 | 15 | 110 | 0 | 1.77 M | 27.8 k | 0 | 1.89/1.89 |
| deployment-cluster limit 150 | 33 | 56 | arqlet | ok | 11.62 (3) | 11.62 | 13.52 | 95 | 227 | 0 | 4.71 M | 68.6 k | 0 | 1.89/1.89 |
| deployment-cluster limit 150 | 33 | 56 | elk-rs | ok | 5.79 (3) | 38.46 | 58.89 | 68 | 162 | 0 | 2.33 M | 46.6 k | 0 | 1.89/1.89 |
| deployment-cluster limit 150 | 33 | 56 | elkjs | ok | 63.14 (3) | 180.05 | 115.59 | 66 | 192 | 0 | 2.67 M | 45.8 k | 0 | 1.89/1.89 |
| er-diagram limit 150 | 44 | 12 | arqlet | ok | 4.96 (3) | 4.96 | 9.92 | 0 | 23 | 0 | 1.66 M | 3.1 k | 0 | 1.89/1.89 |
| er-diagram limit 150 | 44 | 12 | elk-rs | ok | 1.71 (3) | 34.72 | 57.34 | 1 | 14 | 0 | 1.36 M | 2.5 k | 0 | 1.89/1.89 |
| er-diagram limit 150 | 44 | 12 | elkjs | ok | 23.03 (3) | 136.35 | 98.45 | 1 | 14 | 0 | 1.36 M | 2.5 k | 0 | 1.89/1.89 |
| fixed-ports limit 150 | 5 | 7 | arqlet | ok | 3.83 (3) | 3.83 | 8.59 | 0 | 12 | 0 | 0.14 M | 1.9 k | 0 | 1.89/1.89 |
| fixed-ports limit 150 | 5 | 7 | elk-rs | ok | 0.37 (3) | 33.84 | 56.7 | 0 | 12 | 0 | 0.11 M | 1.3 k | 0 | 1.89/1.89 |
| fixed-ports limit 150 | 5 | 7 | elkjs | ok | 7.14 (3) | 119.75 | 92.53 | 0 | 12 | 0 | 0.11 M | 1.3 k | 0 | 1.89/1.82 |
| full-1000 limit 150 | 210 | 190 | arqlet | ok | 39.39 (3) | 39.39 | 22.31 | 457 | 593 | 0 | 51.14 M | 353.4 k | 0 | 1.82/1.82 |
| full-1000 limit 150 | 210 | 190 | elk-rs | ok | 22.04 (3) | 56.79 | 66.2 | 634 | 568 | 0 | 29.63 M | 324.6 k | 0 | 1.82/1.82 |
| full-1000 limit 150 | 210 | 190 | elkjs | ok | 201.4 (3) | 317.39 | 181.64 | 722 | 558 | 0 | 28.15 M | 322.4 k | 0 | 1.82/1.82 |
| full-3000 limit 150 | 212 | 187 | arqlet | ok | 34.02 (3) | 34.02 | 21.5 | 192 | 499 | 0 | 35 M | 266 k | 0 | 1.82/1.82 |
| full-3000 limit 150 | 212 | 187 | elk-rs | ok | 21.8 (3) | 56.83 | 65.94 | 157 | 528 | 0 | 22.22 M | 198.6 k | 0 | 1.82/1.82 |
| full-3000 limit 150 | 212 | 187 | elkjs | ok | 194.66 (3) | 311.21 | 204.27 | 141 | 480 | 0 | 19.68 M | 175.7 k | 0 | 1.82/1.82 |
| layerweave-code limit 150 | 176 | 294 | arqlet | ok | 55.02 (3) | 55.02 | 26.11 | 175 | 1073 | 0 | 58.64 M | 1008.4 k | 0 | 1.82/1.82 |
| layerweave-code limit 150 | 176 | 294 | elk-rs | ok | 21.1 (3) | 55.25 | 67.67 | 119 | 1046 | 0 | 39.24 M | 922.8 k | 0 | 1.82/1.82 |
| layerweave-code limit 150 | 176 | 294 | elkjs | ok | 200.04 (3) | 316.97 | 162.38 | 101 | 1048 | 0 | 41.31 M | 952 k | 0 | 1.82/1.82 |
| metro-map limit 150 | 17 | 21 | arqlet | ok | 4.46 (3) | 4.46 | 8.95 | 1 | 32 | 0 | 0.78 M | 4.1 k | 0 | 1.82/1.82 |
| metro-map limit 150 | 17 | 21 | elk-rs | ok | 1.23 (3) | 33.5 | 56.78 | 1 | 18 | 0 | 0.4 M | 1.8 k | 0 | 1.82/1.82 |
| metro-map limit 150 | 17 | 21 | elkjs | ok | 14.71 (3) | 127.96 | 96.33 | 1 | 18 | 0 | 0.4 M | 1.8 k | 0 | 1.82/1.82 |
| mixed-large limit 150 | 96 | 95 | arqlet | ok | 796.09 (3) | 796.09 | 13.45 | 976 | 150 | 0 | 21.45 M | 218.4 k | 0 | 1.84/1.84 |
| mixed-large limit 150 | 96 | 95 | elk-rs | ok | 12.32 (3) | 45.99 | 62.36 | 591 | 368 | 0 | 16.54 M | 322.2 k | 0 | 1.84/1.84 |
| mixed-large limit 150 | 96 | 95 | elkjs | ok | 115.93 (3) | 234.21 | 136.72 | 590 | 384 | 0 | 13.78 M | 267.1 k | 0 | 1.84/1.84 |
| mixed-layouts limit 150 | 18 | 16 | arqlet | ok | 22.78 (3) | 22.78 | 8.94 | 0 | 0 | 0 | 1.04 M | 2.8 k | 0 | 1.84/1.84 |
| mixed-layouts limit 150 | 18 | 16 | elk-rs | ok | 1.35 (3) | 33.58 | 57.03 | 0 | 14 | 0 | 0.42 M | 2.6 k | 0 | 1.84/1.84 |
| mixed-layouts limit 150 | 18 | 16 | elkjs | ok | 16.65 (3) | 129.48 | 95.48 | 0 | 14 | 0 | 0.42 M | 2.6 k | 0 | 1.84/1.84 |
| nested-tree-radial limit 150 | 160 | 121 | arqlet | ok | 9.38 (3) | 9.38 | 11.27 | 0 | 112 | 0 | 41.16 M | 21.1 k | 0 | 1.84/1.84 |
| nested-tree-radial limit 150 | 160 | 121 | elk-rs | ok | 5.71 (3) | 38.75 | 60.45 | 0 | 62 | 0 | 7.21 M | 5.1 k | 0 | 1.84/1.84 |
| nested-tree-radial limit 150 | 160 | 121 | elkjs | ok | 47.69 (3) | 164.85 | 117.56 | 0 | 62 | 0 | 7.21 M | 5.1 k | 0 | 1.84/1.84 |
| network-vlan limit 150 | 37 | 47 | arqlet | ok | 7.16 (3) | 7.16 | 11.78 | 23 | 106 | 0 | 3.04 M | 31.8 k | 0 | 1.84/1.84 |
| network-vlan limit 150 | 37 | 47 | elk-rs | ok | 3.01 (3) | 35.98 | 57.61 | 26 | 94 | 0 | 3.19 M | 52.1 k | 0 | 1.84/1.84 |
| network-vlan limit 150 | 37 | 47 | elkjs | ok | 38.41 (3) | 155.38 | 121.61 | 28 | 98 | 0 | 3.04 M | 44.4 k | 0 | 1.84/1.93 |
| org-chart limit 150 | 104 | 82 | arqlet | ok | 15.01 (3) | 15.01 | 14.72 | 37 | 335 | 0 | 17.88 M | 88.2 k | 0 | 1.93/1.93 |
| org-chart limit 150 | 104 | 82 | elk-rs | ok | 8.38 (3) | 41.14 | 60.53 | 22 | 148 | 0 | 10.45 M | 63.3 k | 0 | 1.93/1.93 |
| org-chart limit 150 | 104 | 82 | elkjs | ok | 84.65 (3) | 200.23 | 141.28 | 18 | 152 | 0 | 10.32 M | 64.4 k | 0 | 1.93/1.93 |
| organic-100 limit 150 | 100 | 119 | arqlet | ok | 64.79 (3) | 64.79 | 11.3 | 1 | 0 | 0 | 10.9 M | 12.8 k | 0 | 1.93/1.93 |
| organic-100 limit 150 | 100 | 119 | elk-rs | ok | 3.69 (3) | 37.07 | 59.13 | 0 | 72 | 0 | 1.84 M | 17.7 k | 0 | 1.93/1.93 |
| organic-100 limit 150 | 100 | 119 | elkjs | ok | 36.46 (3) | 153.66 | 112.02 | 0 | 72 | 0 | 1.84 M | 17.7 k | 0 | 1.93/1.93 |
| organic-200 limit 150 | 150 | 177 | arqlet | ok | 83.33 (3) | 83.33 | 12.27 | 2 | 0 | 0 | 11.12 M | 21.7 k | 0 | 1.93/1.93 |
| organic-200 limit 150 | 150 | 177 | elk-rs | ok | 6.96 (3) | 41.09 | 60.25 | 0 | 108 | 0 | 4.82 M | 33 k | 0 | 1.93/1.93 |
| organic-200 limit 150 | 150 | 177 | elkjs | ok | 62.63 (3) | 180.54 | 136.39 | 0 | 108 | 0 | 4.82 M | 33 k | 0 | 1.93/1.93 |
| organic-25 limit 150 | 25 | 29 | arqlet | ok | 12.68 (3) | 12.68 | 9.14 | 0 | 0 | 0 | 1.49 M | 2.8 k | 0 | 1.93/1.93 |
| organic-25 limit 150 | 25 | 29 | elk-rs | ok | 1.29 (3) | 33.48 | 56.86 | 0 | 20 | 0 | 0.45 M | 3.6 k | 0 | 1.93/1.93 |
| organic-25 limit 150 | 25 | 29 | elkjs | ok | 13.67 (3) | 126.86 | 94.84 | 0 | 20 | 0 | 0.45 M | 3.6 k | 0 | 1.93/1.93 |
| organic-300 limit 150 | 150 | 178 | arqlet | ok | 65.56 (3) | 65.56 | 12.75 | 2 | 0 | 0 | 10.62 M | 21.2 k | 0 | 1.93/1.93 |
| organic-300 limit 150 | 150 | 178 | elk-rs | ok | 5.97 (3) | 39.76 | 60.2 | 0 | 112 | 0 | 5.05 M | 30.9 k | 0 | 1.93/1.93 |
| organic-300 limit 150 | 150 | 178 | elkjs | ok | 54.49 (3) | 173.2 | 130.08 | 0 | 112 | 0 | 5.05 M | 30.9 k | 0 | 1.93/1.93 |
| organic-50 limit 150 | 50 | 59 | arqlet | ok | 22.68 (3) | 22.68 | 9.95 | 2 | 0 | 0 | 2.29 M | 6 k | 0 | 1.93/1.93 |
| organic-50 limit 150 | 50 | 59 | elk-rs | ok | 1.96 (3) | 34.17 | 57.36 | 0 | 40 | 0 | 1.09 M | 9.5 k | 0 | 1.93/1.93 |
| organic-50 limit 150 | 50 | 59 | elkjs | ok | 22.82 (3) | 136.1 | 100.98 | 0 | 40 | 0 | 1.09 M | 9.5 k | 0 | 1.93/2.09 |
| petri-net-shapes limit 150 | 24 | 41 | arqlet | ok | 83.94 (3) | 83.94 | 9.39 | 26 | 0 | 0 | 0.95 M | 5.8 k | 0 | 2.09/2.09 |
| petri-net-shapes limit 150 | 24 | 41 | elk-rs | ok | 1.94 (3) | 34.4 | 57.08 | 58 | 66 | 0 | 0.65 M | 10.8 k | 0 | 2.09/2.09 |
| petri-net-shapes limit 150 | 24 | 41 | elkjs | ok | 22.76 (3) | 135.86 | 98.59 | 58 | 66 | 0 | 0.65 M | 10.8 k | 0 | 2.09/2.09 |
| petri-net limit 150 | 24 | 41 | arqlet | ok | 7.1 (3) | 7.1 | 11.75 | 32 | 84 | 0 | 1.39 M | 24.2 k | 0 | 2.09/2.09 |
| petri-net limit 150 | 24 | 41 | elk-rs | ok | 1.94 (3) | 35.23 | 57.09 | 58 | 66 | 0 | 0.65 M | 10.8 k | 0 | 2.09/2.09 |
| petri-net limit 150 | 24 | 41 | elkjs | ok | 22.58 (3) | 135.7 | 98.69 | 58 | 66 | 0 | 0.65 M | 10.8 k | 0 | 2.09/2.09 |
| self-loops limit 150 | 9 | 20 | arqlet | ok | 5.66 (3) | 5.66 | 8.8 | 0 | 30 | 0 | 0.24 M | 2.5 k | 0 | 2.09/2.09 |
| self-loops limit 150 | 9 | 20 | elk-rs | ok | 1.01 (3) | 34.09 | 56.98 | 0 | 24 | 0 | 0.23 M | 1.3 k | 0 | 2.09/2.09 |
| self-loops limit 150 | 9 | 20 | elkjs | ok | 14.65 (3) | 127.65 | 93.34 | 0 | 24 | 0 | 0.23 M | 1.3 k | 0 | 2.09/2.09 |
| state-order limit 150 | 11 | 14 | arqlet | ok | 4.23 (3) | 4.23 | 8.91 | 0 | 19 | 0 | 0.43 M | 2.4 k | 0 | 2.09/2.09 |
| state-order limit 150 | 11 | 14 | elk-rs | ok | 0.82 (3) | 34.81 | 57.09 | 1 | 16 | 0 | 0.28 M | 1.8 k | 0 | 2.09/2.09 |
| state-order limit 150 | 11 | 14 | elkjs | ok | 16.02 (3) | 128.54 | 94.86 | 1 | 16 | 0 | 0.28 M | 1.8 k | 0 | 2.09/2.09 |
| state-tcp limit 150 | 11 | 19 | arqlet | ok | 4.71 (3) | 4.71 | 9.45 | 0 | 26 | 0 | 0.36 M | 5.3 k | 0 | 2.09/2.09 |
| state-tcp limit 150 | 11 | 19 | elk-rs | ok | 1.02 (3) | 33.78 | 56.75 | 0 | 30 | 0 | 0.31 M | 7.3 k | 0 | 2.09/2.09 |
| state-tcp limit 150 | 11 | 19 | elkjs | ok | 11.69 (3) | 124.03 | 93.61 | 0 | 30 | 0 | 0.31 M | 7.3 k | 0 | 2.09/2.09 |
| tree-100 limit 150 | 100 | 99 | arqlet | ok | 12.06 (3) | 12.06 | 10.19 | 0 | 0 | 0 | 7.75 M | 27.9 k | 0 | 2.09/2.09 |
| tree-100 limit 150 | 100 | 99 | elk-rs | ok | 2.97 (3) | 35.36 | 58.69 | 0 | 98 | 0 | 4.79 M | 28.4 k | 0 | 2.09/2.09 |
| tree-100 limit 150 | 100 | 99 | elkjs | ok | 29.16 (3) | 144.84 | 105.34 | 0 | 98 | 0 | 4.79 M | 28.4 k | 0 | 2.09/2.09 |
| tree-200 limit 150 | 150 | 149 | arqlet | ok | 19.43 (3) | 19.43 | 11.06 | 0 | 0 | 0 | 13.44 M | 47.8 k | 0 | 2.09/2.09 |
| tree-200 limit 150 | 150 | 149 | elk-rs | ok | 4.35 (3) | 38.08 | 59.47 | 0 | 148 | 0 | 8.24 M | 49.9 k | 0 | 2.09/2.09 |
| tree-200 limit 150 | 150 | 149 | elkjs | ok | 38.95 (3) | 154.96 | 109.77 | 0 | 148 | 0 | 8.24 M | 49.9 k | 0 | 2.09/2.09 |
| tree-25 limit 150 | 25 | 24 | arqlet | ok | 4.46 (3) | 4.46 | 8.56 | 0 | 0 | 0 | 1.38 M | 4.7 k | 0 | 2.09/2.09 |
| tree-25 limit 150 | 25 | 24 | elk-rs | ok | 1.14 (3) | 34 | 56.86 | 0 | 24 | 0 | 0.84 M | 4.8 k | 0 | 2.09/2.09 |
| tree-25 limit 150 | 25 | 24 | elkjs | ok | 12.07 (3) | 124.86 | 93.92 | 0 | 24 | 0 | 0.84 M | 4.8 k | 0 | 2.09/2.09 |
| tree-300 limit 150 | 150 | 149 | arqlet | ok | 19.63 (3) | 19.63 | 11 | 0 | 0 | 0 | 13.44 M | 47.8 k | 0 | 2.09/2.09 |
| tree-300 limit 150 | 150 | 149 | elk-rs | ok | 4.42 (3) | 38.58 | 59.5 | 0 | 148 | 0 | 8.24 M | 49.9 k | 0 | 2.09/2.09 |
| tree-300 limit 150 | 150 | 149 | elkjs | ok | 39.13 (3) | 155.67 | 109.66 | 0 | 148 | 0 | 8.24 M | 49.9 k | 0 | 2.09/2.01 |
| tree-50 limit 150 | 50 | 49 | arqlet | ok | 6.44 (3) | 6.44 | 9.22 | 0 | 0 | 0 | 3.27 M | 11.5 k | 0 | 2.01/2.01 |
| tree-50 limit 150 | 50 | 49 | elk-rs | ok | 1.58 (3) | 35.62 | 57 | 0 | 48 | 0 | 2.04 M | 11.8 k | 0 | 2.01/2.01 |
| tree-50 limit 150 | 50 | 49 | elkjs | ok | 18.42 (3) | 131.55 | 97.77 | 0 | 48 | 0 | 2.04 M | 11.8 k | 0 | 2.01/2.01 |
| uml-class limit 150 | 43 | 24 | arqlet | ok | 7.24 (3) | 7.24 | 11.48 | 3 | 49 | 0 | 3.63 M | 13.9 k | 0 | 2.01/2.01 |
| uml-class limit 150 | 43 | 24 | elk-rs | ok | 2.77 (3) | 35.79 | 57.77 | 2 | 38 | 0 | 1.01 M | 9.4 k | 0 | 2.01/2.01 |
| uml-class limit 150 | 43 | 24 | elkjs | ok | 35.38 (3) | 150.8 | 115.73 | 2 | 38 | 0 | 1.02 M | 7.8 k | 0 | 2.01/2.01 |
| vehicle-buses-organic limit 150 | 18 | 0 | arqlet | ok | 7.78 (3) | 7.78 | 8.97 | 0 | 0 | 0 | 0.67 M | 0 k | 0 | 2.01/2.01 |
| vehicle-buses-organic limit 150 | 18 | 0 | elk-rs | ok | 0.44 (3) | 33.51 | 56.7 | 0 | 0 | 0 | 0.19 M | 0 k | 0 | 2.01/2.01 |
| vehicle-buses-organic limit 150 | 18 | 0 | elkjs | ok | 7.14 (3) | 121.07 | 92.56 | 0 | 0 | 0 | 0.19 M | 0 k | 0 | 2.01/2.01 |
| vehicle-buses limit 150 | 18 | 0 | arqlet | ok | 4.81 (3) | 4.81 | 10.17 | 0 | 0 | 0 | 1.19 M | 0 k | 0 | 2.01/2.01 |
| vehicle-buses limit 150 | 18 | 0 | elk-rs | ok | 0.44 (3) | 33 | 56.63 | 0 | 0 | 0 | 0.19 M | 0 k | 0 | 2.01/2.01 |
| vehicle-buses limit 150 | 18 | 0 | elkjs | ok | 7.13 (3) | 119.85 | 92.7 | 0 | 0 | 0 | 0.19 M | 0 k | 0 | 2.01/2.01 |
| vehicle-metro limit 150 | 25 | 24 | arqlet | ok | 4.71 (3) | 4.71 | 9.05 | 0 | 0 | 0 | 4.44 M | 3.7 k | 0 | 2.01/2.01 |
| vehicle-metro limit 150 | 25 | 24 | elk-rs | ok | 1.13 (3) | 33.01 | 56.84 | 0 | 12 | 0 | 0.63 M | 1.1 k | 0 | 2.01/2.01 |
| vehicle-metro limit 150 | 25 | 24 | elkjs | ok | 12.35 (3) | 124.61 | 93.94 | 0 | 12 | 0 | 0.63 M | 1.1 k | 0 | 2.01/2.01 |
| vehicle-trunk limit 150 | 14 | 0 | arqlet | ok | 4.48 (3) | 4.48 | 8.95 | 0 | 0 | 0 | 0.37 M | 0 k | 0 | 2.01/2.01 |
| vehicle-trunk limit 150 | 14 | 0 | elk-rs | ok | 0.37 (3) | 32.57 | 56.66 | 0 | 0 | 0 | 0.15 M | 0 k | 0 | 2.01/2.01 |
| vehicle-trunk limit 150 | 14 | 0 | elkjs | ok | 6.54 (3) | 119.23 | 92.56 | 0 | 0 | 0 | 0.15 M | 0 k | 0 | 2.01/2.01 |
| vehicle-zonal limit 150 | 17 | 0 | arqlet | ok | 4.94 (3) | 4.94 | 10.06 | 0 | 0 | 0 | 0.96 M | 0 k | 0 | 2.01/2.01 |
| vehicle-zonal limit 150 | 17 | 0 | elk-rs | ok | 0.57 (3) | 33.78 | 56.83 | 0 | 0 | 0 | 0.22 M | 0 k | 0 | 2.01/2.01 |
| vehicle-zonal limit 150 | 17 | 0 | elkjs | ok | 8.47 (3) | 121.94 | 92.64 | 0 | 0 | 0 | 0.22 M | 0 k | 0 | 2.01/2.01 |
| workflow-dag limit 150 | 72 | 125 | arqlet | ok | 21.34 (3) | 21.34 | 17.05 | 433 | 785 | 0 | 11.83 M | 305.5 k | 0 | 2.01/2.01 |
| workflow-dag limit 150 | 72 | 125 | elk-rs | ok | 9.75 (3) | 43.14 | 61.27 | 249 | 434 | 0 | 3.65 M | 84.7 k | 0 | 2.01/2.01 |
| workflow-dag limit 150 | 72 | 125 | elkjs | ok | 103.23 (3) | 223.06 | 149.77 | 249 | 434 | 0 | 3.65 M | 84.7 k | 0 | 2.01/2.01 |
