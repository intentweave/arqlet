# Comparison oracle, step 1: stability under scripted toggle, reveal and patch chains (#452), 2026-12-08

Status: first baseline, measured; numbers, not a gate. Evaluation only. No recommendation to adopt or replace a part (that needs an ADR; `docs/competitive-analysis.md` section 9 stays preliminary).
Drivers: `crates/runtime/examples/oracle_chain.rs` (the Arqlet side, in process, as ADR 0037 measured), `benchmarks/eval/oracle-stability.mjs` (chains, ELK, metrics), `oracle-lib.mjs`
(the stability metrics, one implementation for every engine), `oracle-stability.sh` (the runs), `oracle-summary.mjs` (the tables below). Raw rows, one per step:
`oracle-stability-20261208.jsonl` beside this file (step 0 is the import; the "times" rows carry the per-step medians of the repetitions and the load before and after each).

## Setup

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0), Node v24.21.0, rustc 1.99.0. Shared machine (macOS system activity raised the load for minutes at a time during the run).
  Revision: `e64a703` (0.14.1, base of branch `oracle-baseline-452`) plus the commits of that branch (driver code only). Arqlet build: `cargo build --release` (thin LTO), example `oracle_chain`.
- Graphs: the synthetic graph of ADR 0037 at 3 000, 12 000 and 24 000 source nodes (`synthetic(n)` of `patch_chain.rs`/`toggle_default.rs`, seeded; the 3k toggle chains show 93 (collapsed) and 158 (open1) boxes at the median).
- Chains (seed 1, 50 steps each, deterministic: a fixed LCG; the chain is generated from the view the snapshot shows, and every mode must see the same graph at every step, checked by a hash of
  node and edge ids per step, in every repetition):
  - toggle chain: every fifth step reveals a random hidden leaf (`reveal`, its closed ancestors open), the other steps toggle a random visible container; start state `collapsed` (level of detail depth 0)
    or `open1` (depth 1), lifted edges. 6 series: 3k, 12k, 24k times the two states.
  - patch chain: 50 random writes (`patch_chain.rs` mix `all`: edges across and inside containers, removed edges and nodes, weights, labels, node adds) in the plain layered view of the graph
    (import limit 10 000, so 12k and 24k are views of 11 251 and 12 865 boxes; 3k has 2 777). 3 series.
- Arqlet modes (the driver names): `control` = `localToggleAuto: false` (full layout at every step; the reference of what is on screen after each step, also the input of the other engines);
  `auto` = the default (`localToggleAuto: true`, ADR 0037); `widen` = `localToggle` + `localToggleWiden` (`localToggleAuto: false`); `localPatch` = `localPatch: true` (patch chains; `control` is the default patch path).
  The `auto` rule only tries the local path for views whose estimated full layout is 200 ms to 2.2 s, so at 3k and in 24k open1 `auto` is the full layout (identical rows to `control`).
- External engines: **elk-rs** (`@openedges/elk-layout` 0.12.1) laid out the control's view graph at every step, in two modes, via `benchmarks/eval/elk-adapter.mjs`:
  - `fresh`: the view as in step 2 (layered, ORTHOGONAL, INCLUDE_CHILDREN), no earlier drawing.
  - `interactive`: ELK's interactive mode, with exactly these options on the root and on every container (without them elk-rs rejects hierarchical input: "The hierarchy aware processor LayerSweep in a child
    graph is only allowed if the root graph uses the same processor"): `elk.interactiveLayout: true`, `elk.layered.layering.strategy: INTERACTIVE`, `elk.layered.crossingMinimization.strategy: INTERACTIVE`,
    `elk.layered.nodePlacement.strategy: INTERACTIVE`. Input positions: every node that was in the drawing before gets its earlier position relative to its parent; a new node gets the position of its first
    neighbour in the earlier drawing, else (0, 0). Both elkjs 0.12.0 and elk-rs 0.12.1 accept these options (checked on a small flat graph); ELK's interactive mode orders layers and nodes by the input
    coordinates but does not keep them: x is snapped to the layer grid and y recomputed (the "kept" shares below show this). elkjs was not run in step 1 (elk-rs is the same ELK code and faster).
  - Graphviz **dot**: not installed on this machine (`dot -V`: command not found); no system package was installed. Not run.
  - ELK interactive is the only "stable baseline" run here; yFiles from-sketch needs a licence (step 5 of #452) and was not run.
- Repetitions: Arqlet modes 3 full replays of the chain (outputs of repetition 1 are scored; the "median ms" is the median over steps of the per-step median of 3 repetitions; the chain is
  identical in all of them); elk-rs 3 runs per step in toggle chains, 1 run per step in patch chains (slow views). A series waits for a 1-minute load of at most 4 before it starts
  (the driver waits up to 30 minutes).
- Load (1-minute average, the highest of any repetition of the series, from the "times" rows): 3k and 12k toggle series 2.1 to 2.7; **24k collapsed up to 6.4 and 24k open1 up to 7.3 for `control` and 15.5
  for `auto`: their times are indicative**; patch series 2.5 to 3.8 (3k patch re-run alone after a load of 12 in its first run, then 3.1). All other rows were measured at load of at most 4.
  The geometry columns do not depend on load.

## Metrics (per step, against the drawing of the step before; pooled over the 50 steps in the tables)

All computed by `oracle-lib.mjs` on absolute coordinates for every engine:

- unchanged nodes: present in both drawings with the same size (a container that grew or a node that was added or removed is not counted).
- kept exactly: share of unchanged nodes whose position moved by at most 0.01; kept within 10: by at most 10 units (a leaf is 180 x 54). Pooled over all steps weighted by the unchanged nodes.
- mean disp.: mean over the steps of the per-step mean displacement of unchanged nodes (units); p95 disp.: median over the steps of the per-step 95th percentile. A few steps with a global relayout
  (all nodes move far) dominate the mean; the p95 column and the exact share tell more.
- rank flips: pairs of unchanged siblings that lie on different layers (more than 1 unit apart along the flow axis) before and swap order along it; order flips: the same along the cross axis
  (the order within and across layers). Pooled counts of all steps with the pairs compared.
- unchanged routes changed: edges present in both drawings whose both ends are nodes that did not move at all (exactly): how many of them have a route that differs by more than 0.01 (points or count).
  "no eligible" means that no edge had both ends unmoved (ELK interactive moves everything).
- time: per step, the in-process time of the operation (Arqlet: `toggle_container`, `reveal_nodes` or `patch_snapshot`, a declined local path includes the full layout that follows); ELK: `layout()` only.
  The median and the 95th percentile over the 50 steps.
- outcomes (Arqlet): `local` = the local path ran, `kept` = the drawing was kept (patch of a property), `declined` = the local path declined and a full layout followed, `full` = the default path (not attempted).

## Findings (numbers; every figure is in the tables below)

- Local paths keep the drawing where they run: in the patch chains `localPatch` keeps 73.8 to 80.7 % of the unchanged nodes in exactly the same place against 35.1 to 48 % for the default patch path
  (the control, a warm full layout), and elk-rs fresh 28.2 to 46.9 %; median step 89 ms against 718 ms (3k), 724 ms against 4 603 ms (12k, 11 251 boxes), 940 ms against 6 378 ms (24k, 12 865 boxes).
  The median hides the declines: the 95th percentile of `localPatch` is 785 ms to 7 065 ms, a decline costs a full layout (10 of 50, 12 of 50, 14 of 50 writes; the reasons: a node added to a plain view (6 at 3k), or the new route
  running through a box; one case of shared lines at 24k).
- In the toggle chains `widen` (`localToggle` + `localToggleWiden`) at 12k: 30 % kept exactly in collapsed and 28.7 % in open1 (`control`: 14.1 % and 26.1 %); median step 34 ms against 496 ms (collapsed) and 59 ms against 652 ms (open1);
  one and three declines in 50 steps (95th percentile 279 and 1 179 ms). The default (`auto`) is identical to `widen` at 12k (the rule tries the local path there). At 3k the default is the full layout, identical to `control`
  (the 3k collapsed view has 93 boxes, the full layout 13 ms); `widen` is 3.4 ms median against 13 ms but keeps only 49 % exactly.
- At 24k the rule matters: `auto` equals `control` in 24k open1 (all 50 steps full layout, 3 410 ms median, estimate above the window) and is local in only 9 of 50 steps in 24k collapsed (declined 3, full layout 38; median 2 781 ms against 2 737 ms
  for `control`), while `widen` is local in 44 and 43 of 50 steps (median 144 ms and 449 ms, declined 6 and 7, 95th percentile 5.8 s and 6.3 s). These 24k times are indicative (load above 4).
- Fresh elk-rs keeps 17 to 41 % of the unchanged nodes in place in toggle chains (its layouts are anchored at the origin, so a change late in the flow leaves the early part where it is; not analysed further); ELK interactive keeps 1.1 to 9.9 % in toggle chains and 0 % in patch
  chains with the options above (it reorders layers but snaps positions), i.e. in this configuration it is not the more stable engine. Its cross-axis order flips are lower than fresh in patch chains (0.4 to 0.5 % against 15.7 to 23.5 %),
  which is what the interactive ordering is for.
- Rank flips (layers swapping order) are 0 to 0.01 % of the pairs in every mode and engine. Order flips along the cross axis: Arqlet's full layouts (`control`) change the order of 4.4 to 19 % of the pairs in the toggle chains
  (10.2 and 18.5 % at 3k, 19 and 10.6 % at 12k, 8 and 4.4 % at 24k) and 0.1 % in the patch chains; the local toggle paths 0 to 3 % (`widen`: 0, 2.4, 0.6, 0.7, 3, 0.4 %); ELK fresh 0.3 to 13.2 % in the toggle chains and 15.7 to 23.5 % in the patch chains.
- Routes between unchanged nodes (both ends did not move): at most 1.2 % of them changed in any series (e.g. 116 of 15 259 for `auto` at 12k open1, 305 of 24 915 for `widen` at 24k open1); the count is meaningful only where nodes stay, so read it with the kept shares. ELK interactive has almost no eligible edges because it moves the nodes.
- Not measured: Graphviz dot, yFiles, MSAGL, OGDF (not installed or licence-bound, see above); layer flips by layer index; time with process and JSON cost for the chains (the in-process time is what ADR 0037 reports).

## Tables

Reading: pooled over 50 steps, step 0 (the import) excluded; the toggle series state the load at the start and the end of the series, and the highest load of any repetition is given in Setup.


### toggle chain, 3000 source nodes, collapsed  (load average at start 2.4, at end 2.41)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 93 | 19.1 % | 21.7 % | 605.6 | 789.7 | 0 of 8776 (0 %) | 979 of 9579 (10.2 %) | 12 of 816 | 13.2 | 18.7 | full 50 |
| arqlet auto | 50 | 93 | 19.1 % | 21.7 % | 605.6 | 789.7 | 0 of 8776 (0 %) | 979 of 9579 (10.2 %) | 12 of 816 | 13.4 | 19.1 | full 50 |
| arqlet widen | 50 | 93 | 49 % | 49.1 % | 588.1 | 658.3 | 0 of 9057 (0 %) | 0 of 9747 (0 %) | 7 of 2021 | 3.4 | 6.9 | local 50 |
| elk-rs fresh | 50 | 93 | 17.2 % | 29.1 % | 300 | 434 | 0 of 9220 (0 %) | 162 of 9648 (1.7 %) | 1 of 952 | 7.2 | 9.9 | full 50 |
| elk-rs interactive | 50 | 93 | 6.6 % | 20.5 % | 316.9 | 515 | 0 of 8585 (0 %) | 58 of 8356 (0.7 %) | 24 of 173 | 4.8 | 7.6 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 3000 source nodes, open1  (load average at start 2.41, at end 2.35)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 158 | 12.2 % | 21.7 % | 356.7 | 798.8 | 0 of 12249 (0 %) | 2837 of 15352 (18.5 %) | 5 of 782 | 18.3 | 22.1 | full 50 |
| arqlet auto | 50 | 158 | 12.2 % | 21.7 % | 356.7 | 798.8 | 0 of 12249 (0 %) | 2837 of 15352 (18.5 %) | 5 of 782 | 18.6 | 22.1 | full 50 |
| arqlet widen | 50 | 158 | 39.9 % | 40.7 % | 345.2 | 553.6 | 0 of 13559 (0 %) | 399 of 16586 (2.4 %) | 3 of 2668 | 5.2 | 20.7 | local 47, declined 2, full 1 |
| elk-rs fresh | 50 | 158 | 26.4 % | 27.2 % | 267.9 | 414.2 | 0 of 14497 (0 %) | 127 of 17108 (0.7 %) | 5 of 2319 | 9.8 | 11.7 | full 50 |
| elk-rs interactive | 50 | 158 | 9.9 % | 15.5 % | 302 | 430 | 0 of 13847 (0 %) | 55 of 15909 (0.3 %) | 57 of 807 | 7 | 8.9 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 12000 source nodes, collapsed  (load average at start 2.35, at end 2.16)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 175 | 14.1 % | 17.2 % | 2648.2 | 981.5 | 0 of 66179 (0 %) | 12985 of 68186 (19 %) | 5 of 4263 | 495.7 | 557.7 | full 50 |
| arqlet auto | 50 | 175 | 30 % | 30 % | 587 | 905.9 | 1 of 67849 (0 %) | 403 of 69804 (0.6 %) | 51 of 11475 | 34.5 | 279.6 | local 49, declined 1 |
| arqlet widen | 50 | 175 | 30 % | 30 % | 587 | 905.9 | 1 of 67849 (0 %) | 403 of 69804 (0.6 %) | 51 of 11475 | 34.3 | 279.3 | local 49, declined 1 |
| elk-rs fresh | 50 | 175 | 41.3 % | 43.2 % | 286 | 444.4 | 1 of 69079 (0 %) | 228 of 70181 (0.3 %) | 23 of 22649 | 312.4 | 321.5 | full 50 |
| elk-rs interactive | 50 | 175 | 1.6 % | 2 % | 2811.3 | 3266.8 | 1 of 65619 (0 %) | 311 of 66185 (0.5 %) | 21 of 95 | 162.5 | 170.9 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 12000 source nodes, open1  (load average at start 2.16, at end 2.27)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 408 | 26.1 % | 26.1 % | 3446 | 635 | 0 of 72079 (0 %) | 7956 of 75277 (10.6 %) | 18 of 14318 | 652.2 | 697.2 | full 50 |
| arqlet auto | 50 | 408 | 28.7 % | 28.7 % | 719.1 | 432.1 | 0 of 88623 (0 %) | 673 of 91851 (0.7 %) | 116 of 15259 | 58.8 | 1179.2 | local 47, declined 3 |
| arqlet widen | 50 | 408 | 28.7 % | 28.7 % | 719.1 | 432.1 | 0 of 88623 (0 %) | 673 of 91851 (0.7 %) | 116 of 15259 | 58.9 | 1178.8 | local 47, declined 3 |
| elk-rs fresh | 50 | 408 | 26.6 % | 33.9 % | 330.1 | 254 | 2 of 91151 (0 %) | 991 of 94437 (1 %) | 37 of 16836 | 330.8 | 338.9 | full 50 |
| elk-rs interactive | 50 | 408 | 3.2 % | 4.9 % | 2291.6 | 2503.2 | 0 of 79103 (0 %) | 546 of 82554 (0.7 %) | 33 of 709 | 176.4 | 180.8 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 24000 source nodes, collapsed  (load average at start 2.27, at end 2.51)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 221 | 20.4 % | 22 % | 2426 | 880 | 0 of 262958 (0 %) | 21293 of 265235 (8 %) | 98 of 15691 | 2736.8 | 3602.8 | full 50 |
| arqlet auto | 50 | 221 | 22.9 % | 24.4 % | 2384.5 | 1176.5 | 0 of 262759 (0 %) | 19526 of 265041 (7.4 %) | 100 of 19484 | 2780.8 | 3678.4 | declined 3, local 9, full 38 |
| arqlet widen | 50 | 221 | 29.5 % | 29.5 % | 1480 | 1285.6 | 0 of 261788 (0 %) | 7830 of 264032 (3 %) | 60 of 26148 | 144 | 5792.7 | declined 6, local 44 |
| elk-rs fresh | 50 | 221 | 30.8 % | 31.1 % | 2629 | 758 | 0 of 265376 (0 %) | 35354 of 266981 (13.2 %) | 33 of 33102 | 2977.4 | 3153.5 | full 50 |
| elk-rs interactive | 50 | 221 | 1.1 % | 1.4 % | 7274.4 | 7537.2 | 0 of 256932 (0 %) | 810 of 257648 (0.3 %) | 4 of 18 | 1235.8 | 1256.5 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 24000 source nodes, open1  (load average at start 2.51, at end 1.78)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 714 | 33.1 % | 35.3 % | 6798.2 | 476 | 0 of 277789 (0 %) | 12314 of 279943 (4.4 %) | 22 of 47485 | 3426.3 | 3534.8 | full 50 |
| arqlet auto | 50 | 714 | 33.1 % | 35.3 % | 6798.2 | 476 | 0 of 277789 (0 %) | 12314 of 279943 (4.4 %) | 22 of 47485 | 3410.2 | 3508.6 | full 50 |
| arqlet widen | 50 | 714 | 20.8 % | 20.8 % | 1038.9 | 425.7 | 0 of 304328 (0 %) | 1162 of 306809 (0.4 %) | 305 of 24915 | 449.2 | 6300.9 | local 43, declined 7 |
| elk-rs fresh | 50 | 714 | 35.3 % | 37.6 % | 602.8 | 272.2 | 0 of 312426 (0 %) | 5434 of 315462 (1.7 %) | 15 of 54524 | 2986.3 | 3159.1 | full 50 |
| elk-rs interactive | 50 | 714 | 1.7 % | 2.5 % | 7858.6 | 7728.3 | 0 of 273855 (0 %) | 914 of 276618 (0.3 %) | 22 of 820 | 1333.2 | 1347.8 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### patch chain, 12000 source nodes, plain  (load average at start 2.07, at end 3.7)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 11251 | 48 % | 53.1 % | 4919.3 | 107.3 | 15 of 1364440 (0 %) | 1278 of 1751365 (0.1 %) | 51 of 329134 | 4603.3 | 5082.4 | full 50 |
| arqlet localPatch | 50 | 11251 | 77.4 % | 77.6 % | 4481.1 | 0 | 11 of 1365048 (0 %) | 1264 of 1751999 (0.1 %) | 52 of 538992 | 723.7 | 5550.3 | declined 12, kept 14, local 24 |
| elk-rs fresh | 50 | 11251 | 44.3 % | 46.9 % | 31209.5 | 144.8 | 27 of 1384943 (0 %) | 281354 of 1653613 (17 %) | 292 of 288976 | 3280.5 | 3688.3 | full 50 |
| elk-rs interactive | 50 | 11251 | 0 % | 0 % | 19978.7 | 17569 | 14 of 1269639 (0 %) | 6742 of 1573581 (0.4 %) | no eligible | 1999.9 | 2379.8 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### patch chain, 24000 source nodes, plain  (load average at start 3.7, at end 3.11)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 12865 | 48 % | 54.9 % | 1791.7 | 101.9 | 13 of 1278191 (0 %) | 939 of 1611091 (0.1 %) | 71 of 333769 | 6378 | 6426.2 | full 50 |
| arqlet localPatch | 50 | 12865 | 73.8 % | 75.2 % | 1596 | 0 | 13 of 1279103 (0 %) | 897 of 1612002 (0.1 %) | 36 of 523906 | 940.3 | 7065.4 | local 22, declined 14, kept 14 |
| elk-rs fresh | 50 | 12865 | 46.9 % | 48.5 % | 42148.6 | 309.5 | 45 of 1221213 (0 %) | 219899 of 1404332 (15.7 %) | 137 of 311658 | 4707.7 | 5177.9 | full 50 |
| elk-rs interactive | 50 | 12865 | 0 % | 0 % | 37912 | 24136.5 | 7 of 941506 (0 %) | 5390 of 1144095 (0.5 %) | no eligible | 2817.2 | 3834.1 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### patch chain, 3000 source nodes, plain  (load average at start 2.79, at end 2.38)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 2777 | 35.1 % | 40.4 % | 1467.7 | 650.3 | 6 of 333941 (0 %) | 340 of 442611 (0.1 %) | 26 of 56014 | 717.8 | 801.3 | full 50 |
| arqlet localPatch | 50 | 2777 | 80.7 % | 80.7 % | 1338.6 | 0 | 5 of 334316 (0 %) | 322 of 443013 (0.1 %) | 115 of 133093 | 88.8 | 785.5 | local 32, declined 10, kept 8 |
| elk-rs fresh | 50 | 2777 | 28.2 % | 31.5 % | 7839.3 | 22822 | 26 of 342278 (0.01 %) | 98628 of 419055 (23.5 %) | 55 of 42839 | 443.2 | 553.5 | full 50 |
| elk-rs interactive | 50 | 2777 | 0 % | 0 % | 2116.3 | 2232.5 | 10 of 328087 (0 %) | 1895 of 412360 (0.5 %) | no eligible | 234.7 | 282.1 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 
