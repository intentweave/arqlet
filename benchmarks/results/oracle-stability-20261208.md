# Comparison oracle, step 1: stability under scripted toggle, reveal and patch chains (#452), 2026-12-08

Status: first baseline, measured; numbers, not a gate. Evaluation only. No recommendation to adopt or replace a part (that needs an ADR; `docs/competitive-analysis.md` section 9 stays preliminary).
Drivers: `crates/runtime/examples/oracle_chain.rs` (the Arqlet side, in process, as ADR 0037 measured), `benchmarks/eval/oracle-stability.mjs` (chains, ELK, metrics), `oracle-lib.mjs`
(the stability metrics, one implementation for every engine), `oracle-stability.sh` and `oracle-all.sh` (the runs), `oracle-summary.mjs` (the tables below), `oracle-elk-identity.mjs` (the identity check).
Raw rows, one per step: `oracle-stability-20261208.jsonl` beside this file (step 0 is the import; the "times" rows carry the per-step medians of the repetitions and the load before and after each repetition).

## Which rows come from which run (revisions)

The raw file holds two runs, because a second run was started to add columns and checks and was stopped on request after five series:

- **Re-run, revision `61a8b48`** (clean tree outside the results folder; the `series-start` rows say `rerun: true`): toggle chains 3k collapsed, 3k open1, 12k collapsed, 12k open1, 24k collapsed. New in this run: a hash of every property of
  every node and edge (labels, weights, kinds), a check that repetitions 1 and 2 of every mode equal repetition 0 in graph hash, geometry hash of the whole drawing and outcome at every step (the "times" rows say so; no repetition differed), the share
  kept after removing the median shift, and elkjs in interactive mode (in a child process under a timeout). The Arqlet scores of these series equal those of the first run to the printed digits, so the first run measured the same chains and code.
- **First run, revision `ed720f5`** (clean tree; its `series-start` rows say `ed720f5`): toggle 24k open1, and patch 12k and 24k. Their hash covers ids and ends only (a weight or label write of the patch chains is not covered by the hash);
  repetitions of the control were not compared with each other in this run (the other modes' repetitions were compared with the control's graph hash); they have no shift-aligned columns ("n/a") and no elkjs rows.
  Patch 3k carries `1acdbb9 (+ uncommitted changes)`: the uncommitted files were the step 2 drivers, not code of this series. The first 3k patch rows (made at a load of up to 12) were replaced by a second run of that series alone; the raw file holds only the second.
- Between `ed720f5` and `61a8b48` the code of the chains and metrics changed only by the additions listed above (hash, geometry check, aligned columns, elkjs, `loadWaitTimedOut`, a repo-relative `bin` in the `series-start` row).
- The ELK interactive rows of 24k open1 (first run) were re-run alone once (the first run's budget of 600 s ran out because the machine slept during the series); those rows say so in their `rerun` field.

## Setup

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0), Node v24.21.0, rustc 1.99.0. Shared machine; system processes (and for about two hours a Homebrew build) raised the load during the runs, see the load statements per series.
  Base `e64a703` (0.14.1). Arqlet build: `cargo build --release` (thin LTO), example `oracle_chain`.
- Graphs: the synthetic graph of ADR 0037 at 3 000, 12 000 and 24 000 source nodes (`synthetic(n)` of `patch_chain.rs`/`toggle_default.rs`, seeded); the 3k toggle chains show 93 (collapsed) and 158 (open1) boxes at the median.
  One graph family and one seed (1) per chain: the numbers are a baseline, not a distribution.
- Chains (seed 1, 50 steps each, a fixed LCG; the chain is generated from the view the snapshot shows, and every mode must see the same graph at every step):
  - toggle chain: every fifth step reveals a random hidden leaf (`reveal`, its closed ancestors open), the other steps toggle a random visible container; start state `collapsed` (level of detail depth 0)
    or `open1` (depth 1), lifted edges. 6 series: 3k, 12k, 24k times the two states.
  - patch chain: 50 random writes (`patch_chain.rs` mix `all`: edges across and inside containers, removed edges and nodes, weights, labels, node adds) in the plain layered view of the graph
    (import limit 10 000, so 12k and 24k are views of 11 251 and 12 865 boxes; 3k has 2 777). 3 series.
- Arqlet modes (the driver names): `control` = `localToggleAuto: false` (full layout at every step; the reference of what is on screen after each step, also the input of the other engines);
  `auto` = the default (`localToggleAuto: true`, ADR 0037); `widen` = `localToggle` + `localToggleWiden` (`localToggleAuto: false`); `localPatch` = `localPatch: true` (patch chains; `control` is the default patch path).
  The `auto` rule only tries the local path for views whose estimated full layout is 200 ms to 2.2 s, so at 3k and in 24k open1 `auto` is the full layout (identical rows to `control`).
- External engines, on the control's view graph at every step:
  - **elk-rs** (`@openedges/elk-layout` 0.12.1) `fresh`: the view as in step 2 (layered, ORTHOGONAL, INCLUDE_CHILDREN), no earlier drawing.
  - **elk-rs** and **elkjs 0.12.0** `interactive` (elkjs only in the re-run series, each layout in a child process with a timeout of 120 s): ELK's interactive mode with these options on the root and on every container (without them elk-rs rejects hierarchical
    input: "The hierarchy aware processor LayerSweep in a child graph is only allowed if the root graph uses the same processor"): `elk.interactiveLayout: true`, `elk.layered.layering.strategy: INTERACTIVE`,
    `elk.layered.crossingMinimization.strategy: INTERACTIVE`, `elk.layered.nodePlacement.strategy: INTERACTIVE`. Input positions: every node that was in the drawing before gets its earlier position relative to its parent; a new node gets the position
    of its first neighbour in the earlier drawing, else (0, 0). In the 24k collapsed series elkjs interactive stopped after step 20 (its budget of 600 s per engine and mode).
  - Graphviz **dot**: not installed on this machine (`dot -V`: command not found); no system package was installed. Not run. yFiles from-sketch needs a licence (step 5 of #452): not run.
- Repetitions: Arqlet modes 3 full replays of the chain (outputs of repetition 0 are scored; "median ms" is the median over steps of the per-step median of 3 repetitions); elk-rs and elkjs 3 runs per step in the toggle chains, 1 run per step in the patch chains. A step whose first
  run takes more than 20 s is measured once (rule in the driver). Each series waits for a 1-minute load of at most 4 before it starts, for up to 30 minutes; **if the load is still above 4 after that, the series starts anyway** (silently in the first run;
  the re-run rows carry `loadWaitTimedOut`, false in all five series). The series headers below print the highest load of any repetition.
- Load: above 4 means that the times of that series are indicative. This applies to the re-run series 12k collapsed (4.8), 12k open1 (8.7), 24k collapsed (13.3) and to 24k open1 of the first run (15.5); the other series stayed at 3.9 or below.
  The geometry columns do not depend on load.

## Metrics (per step, against the drawing of the step before; pooled over the 50 steps in the tables)

All computed by `oracle-lib.mjs` on absolute coordinates for every engine:

- unchanged nodes: present in both drawings with the same size, width and height each within 0.5 units. A container that grew or shrank, a node that was added or removed, drops out of the denominator and of every share below;
  with a toggle the opened container and its ancestors are therefore not counted, and the shares say nothing about them.
- kept exactly: share of unchanged nodes whose position moved by at most 0.01; kept within 10: by at most 10 units (a leaf is 180 x 54). Pooled over all steps weighted by the unchanged nodes.
- kept within 10 after median shift: the same after subtracting the median displacement of the unchanged nodes of that step (a drawing that moved as a whole, as fresh layouts and full layouts do, counts as kept). Raw values assume that the user does not pan; the shifted
  value assumes the user follows the drawing. Both are given; neither is "the" answer.
- mean disp.: mean over the steps of the per-step mean displacement of unchanged nodes (units); p95 disp.: median over the steps of the per-step 95th percentile. A few steps with a global relayout dominate the mean.
- rank flips: pairs of unchanged siblings (same parent in both drawings) whose coordinates along the flow axis, rounded to whole units, differ before (so they lie on different layers) and whose order is reversed after (strictly, after rounding);
  pairs that tie after rounding in either drawing are neither flips nor counted as compared. Order flips: the same along the cross axis. Pooled counts and pairs compared, per series.
- unchanged routes changed: edges present in both drawings whose both ends are nodes that did not move at all (at most 0.01): how many of them have a route that differs by more than 0.01 (points or count).
  "no eligible" means that no edge had both ends unmoved (ELK interactive moves everything).
- kept exactly, steps without a property-only write (patch series): the same share without the steps where `localPatch` kept the drawing because the write changed only a property (a label or weight); for every mode the same steps are left out.
- time: per step, the in-process time of the operation (Arqlet: `toggle_container`, `reveal_nodes` or `patch_snapshot`, a declined local path includes the full layout that follows); ELK: `layout()` only. The median and the 95th percentile over the 50 steps.
- outcomes (Arqlet): `local` = the local path ran, `kept` = the drawing was kept (patch of a property), `declined` = the local path declined and a full layout followed, `full` = the default path (not attempted).

## ELK interactive: identity check

`oracle-elk-identity.mjs`, rows `oracle-elk-identity-20261208.jsonl`: one step's view is laid out fresh, then laid out again in interactive mode with its own output positions as input. A configuration that does not return
its own drawing cannot keep an earlier drawing.

- Flat view (255 leaves of the 12k open1 step-0 view and their edges): 0 % of the nodes return to their position within 0.01 and within 10 units; mean displacement 71.5 units, 95th percentile 130 (elk-rs and elkjs the same). On a small flat
  graph the y coordinates return exactly and x moves by the layer gaps (interactive layering spaces layers differently).
- Nested view (306 nodes): 0 % exact; mean displacement 36 932 units for elk-rs (its interactive drawing is 126 700 wide against 52 680 fresh) and 2 307 for elkjs (48 590 wide against 52 680). elk-rs and elkjs give the same fresh layout but not the same interactive one.
- Variants tried on elk-rs (`considerModelOrder` NODES_AND_EDGES, `cycleBreaking` INTERACTIVE, both, `SEPARATE_CHILDREN`, interactive layering and crossing minimization only, placement SIMPLE): none returns more than 0.3 % of the nodes within 10 units; mean displacement 36 707 to 45 618 (nested)
  and 71 to 2 630 (flat). Positions relative to the parent and absolute positions gave identical results (the coordinates of children are read: reversing the input order of the children's y reverses the output order), so a frame mismatch does not explain it.
- Reading: **in this configuration** ELK's interactive mode does not return its own output, elk-rs least of all in nested views. The stability numbers of "interactive" below are for this configuration (these options, these input positions), not
  for the best ELK might do with other ones (none found here). elkjs interactive is far more stable than elk-rs interactive in the same chains (see the tables), so the elk-rs interactive rows are better read as an elk-rs behaviour than as ELK's.

## Findings (numbers; every figure is in the tables below)

- Local paths keep the drawing where they run. Patch chains (first run): `localPatch` keeps 73.8 to 80.7 % of the unchanged nodes exactly in place against 35.1 to 48 % for the default patch path (a warm full layout) and 28.2 to 46.9 % for fresh elk-rs. Without the steps where `localPatch` only kept the
  drawing for a property write (8 to 14 of 50 steps) the shares are 63.6 to 77 % for `localPatch`, 22.7 to 33.2 % for the default path and 13.3 to 24.4 % for fresh elk-rs. Median step 89 ms against 718 ms (3k), 724 against 4 603 ms (12k, 11 251 boxes), 940 against 6 378 ms (24k, 12 865 boxes);
  the 95th percentile of `localPatch` is 0.8 to 7.1 s: a decline (10, 12 and 14 of 50 writes) costs a full layout (reasons: a node added to a plain view, or the new route running through a box; one case of shared lines).
- Toggle chains at 12k (re-run; load above 4 in places, times indicative): `widen` and `auto` (identical there) keep 30 % (collapsed) and 28.7 % (open1) exactly against 14.1 % and 26.1 % for `control`; after the median shift 56.4 and 53.5 % against 38.4 and 32.6 %;
  median step 34 ms and 59 ms against 509 and 653 ms, with 1 and 3 declines in 50 steps (95th percentile 274 and 1 156 ms). At 3k the default is the full layout (identical to `control`; the 3k views have 93 and 158 boxes); `widen` takes 3.5 and 5.2 ms against 14 and 18 ms and keeps 49 and 39.9 % exactly.
- At 24k the rule matters: `auto` equals `control` in 24k open1 (all 50 steps full layout, first run) and is local in only 9 of 50 steps in 24k collapsed (declined 3, full layout 38; median 2 949 ms against 2 915 ms for `control`), while `widen` is local in 44 and 43 of 50 steps (median 143 and 449 ms, declined 6 and 7,
  95th percentile 5.8 and 6.3 s). Load above 4 in these series: indicative.
- Fresh elk-rs keeps 17 to 41 % of the unchanged nodes exactly in toggle chains (56.5 to 66 % after the median shift in the 3k and 12k series; its layouts are anchored at the origin; not analysed further). **ELK interactive in this configuration:** elk-rs keeps 1.1 to 9.9 % exactly in toggle chains and 0 % in patch chains;
  elkjs keeps 15.2 to 40 % exactly (34.5 to 74.9 % after the shift) in the 3k and 12k toggle chains and 1.6 % in 24k collapsed (20 steps), with 0 to 0.5 % order flips; its time per step is 47 to 1 106 ms in the 3k and 12k series and 9.4 s at 24k collapsed (child process, `layout()` only).
  In the 12k open1 chain elkjs interactive keeps more than the local toggle paths (40 % against 28.7 % exactly, 74.9 against 53.5 % after the shift) at 0.9 s per step against 59 ms; in 12k collapsed it keeps less (21.5 against 30 %). No claim about other ELK settings.
- Rank flips (layers swapping order) are 0 to 0.01 % of the pairs in every mode and engine. Order flips along the cross axis: Arqlet's full layouts (`control`) change the order of 4.4 to 19 % of the pairs in the toggle chains and 0.1 % in the patch chains; the local toggle paths 0 to 3 %; ELK fresh 0.3 to 13.2 % in the toggle chains and
  15.7 to 23.5 % in the patch chains; ELK interactive 0 to 0.7 %.
- Routes between unchanged nodes (both ends did not move): at most 1.2 % of them changed in any Arqlet series (e.g. 116 of 15 259 for `auto` at 12k open1, 305 of 24 915 for `widen` at 24k open1); the count is meaningful only where nodes stay.
- Not measured: Graphviz dot, yFiles, MSAGL, OGDF (not installed or licence-bound); layer flips by layer index; time with process and JSON cost for the chains (the in-process time is what ADR 0037 reports); a re-run of the 24k open1 toggle and the three patch series from the final tree (stopped on request).

## Tables

Reading: pooled over 50 steps, step 0 (the import) excluded; each header gives the load at the start and the end of the series and the highest of any repetition.


### toggle chain, 3000 source nodes, collapsed  (load average at start 3.32, at end 3.46, highest during the repetitions 3.46)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 93 | 19.1 % | 21.7 % | 42.4 % | - | 605.6 | 789.7 | 0 of 8776 (0 %) | 979 of 9579 (10.2 %) | 12 of 816 | 14 | 19.9 | full 50 |
| arqlet auto | 50 | 93 | 19.1 % | 21.7 % | 42.4 % | - | 605.6 | 789.7 | 0 of 8776 (0 %) | 979 of 9579 (10.2 %) | 12 of 816 | 13.9 | 20 | full 50 |
| arqlet widen | 50 | 93 | 49 % | 49.1 % | 68.5 % | - | 588.1 | 658.3 | 0 of 9057 (0 %) | 0 of 9747 (0 %) | 7 of 2021 | 3.5 | 7 | local 50 |
| elk-rs fresh | 50 | 93 | 17.2 % | 29.1 % | 66 % | - | 300 | 434 | 0 of 9220 (0 %) | 162 of 9648 (1.7 %) | 1 of 952 | 7 | 9.9 | full 50 |
| elk-rs interactive | 50 | 93 | 6.6 % | 20.5 % | 43.6 % | - | 316.9 | 515 | 0 of 8585 (0 %) | 58 of 8356 (0.7 %) | 24 of 173 | 4.9 | 7.7 | full 50 |
| elkjs interactive | 50 | 93 | 15.2 % | 29.5 % | 63.8 % | - | 304.3 | 446 | 0 of 8768 (0 %) | 33 of 8461 (0.4 %) | 36 of 600 | 46.6 | 62.5 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 3000 source nodes, open1  (load average at start 3.46, at end 3.86, highest during the repetitions 3.86)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 158 | 12.2 % | 21.7 % | 28 % | - | 356.7 | 798.8 | 0 of 12249 (0 %) | 2837 of 15352 (18.5 %) | 5 of 782 | 18.4 | 22.7 | full 50 |
| arqlet auto | 50 | 158 | 12.2 % | 21.7 % | 28 % | - | 356.7 | 798.8 | 0 of 12249 (0 %) | 2837 of 15352 (18.5 %) | 5 of 782 | 18.8 | 22.5 | full 50 |
| arqlet widen | 50 | 158 | 39.9 % | 40.7 % | 53 % | - | 345.2 | 553.6 | 0 of 13559 (0 %) | 399 of 16586 (2.4 %) | 3 of 2668 | 5.2 | 21.1 | local 47, declined 2, full 1 |
| elk-rs fresh | 50 | 158 | 26.4 % | 27.2 % | 61.5 % | - | 267.9 | 414.2 | 0 of 14497 (0 %) | 127 of 17108 (0.7 %) | 5 of 2319 | 9.6 | 11.5 | full 50 |
| elk-rs interactive | 50 | 158 | 9.9 % | 15.5 % | 25.7 % | - | 302 | 430 | 0 of 13847 (0 %) | 55 of 15909 (0.3 %) | 57 of 807 | 7 | 8.7 | full 50 |
| elkjs interactive | 50 | 158 | 38.9 % | 45.2 % | 73.3 % | - | 249.5 | 394 | 0 of 14198 (0 %) | 0 of 112 (0 %) | 8 of 3216 | 60.4 | 70.8 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 12000 source nodes, collapsed  (load average at start 3.86, at end 4.8, highest during the repetitions 4.8; above 4: times indicative)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 175 | 14.1 % | 17.2 % | 38.4 % | - | 2648.2 | 981.5 | 0 of 66179 (0 %) | 12985 of 68186 (19 %) | 5 of 4263 | 508.8 | 566.8 | full 50 |
| arqlet auto | 50 | 175 | 30 % | 30 % | 56.4 % | - | 587 | 905.9 | 1 of 67849 (0 %) | 403 of 69804 (0.6 %) | 51 of 11475 | 34 | 274 | local 49, declined 1 |
| arqlet widen | 50 | 175 | 30 % | 30 % | 56.4 % | - | 587 | 905.9 | 1 of 67849 (0 %) | 403 of 69804 (0.6 %) | 51 of 11475 | 33.9 | 276.5 | local 49, declined 1 |
| elk-rs fresh | 50 | 175 | 41.3 % | 43.2 % | 62.8 % | - | 286 | 444.4 | 1 of 69079 (0 %) | 228 of 70181 (0.3 %) | 23 of 22649 | 320.3 | 332.2 | full 50 |
| elk-rs interactive | 50 | 175 | 1.6 % | 2 % | 3.8 % | - | 2811.3 | 3266.8 | 1 of 65619 (0 %) | 311 of 66185 (0.5 %) | 21 of 95 | 161.2 | 172.8 | full 50 |
| elkjs interactive | 50 | 175 | 21.5 % | 22.2 % | 34.5 % | - | 2871.2 | 2277.1 | 3 of 67131 (0 %) | 115 of 23278 (0.5 %) | 19 of 9430 | 1106.4 | 1226.5 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 12000 source nodes, open1  (load average at start 3.25, at end 4.75, highest during the repetitions 8.74; above 4: times indicative)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 408 | 26.1 % | 26.1 % | 32.6 % | - | 3446 | 635 | 0 of 72079 (0 %) | 7956 of 75277 (10.6 %) | 18 of 14318 | 653.3 | 697.8 | full 50 |
| arqlet auto | 50 | 408 | 28.7 % | 28.7 % | 53.5 % | - | 719.1 | 432.1 | 0 of 88623 (0 %) | 673 of 91851 (0.7 %) | 116 of 15259 | 58.6 | 1156.3 | local 47, declined 3 |
| arqlet widen | 50 | 408 | 28.7 % | 28.7 % | 53.5 % | - | 719.1 | 432.1 | 0 of 88623 (0 %) | 673 of 91851 (0.7 %) | 116 of 15259 | 58.4 | 1159.1 | local 47, declined 3 |
| elk-rs fresh | 50 | 408 | 26.6 % | 33.9 % | 56.5 % | - | 330.1 | 254 | 2 of 91151 (0 %) | 991 of 94437 (1 %) | 37 of 16836 | 339.1 | 349.9 | full 50 |
| elk-rs interactive | 50 | 408 | 3.2 % | 4.9 % | 0.4 % | - | 2291.6 | 2503.2 | 0 of 79103 (0 %) | 546 of 82554 (0.7 %) | 33 of 709 | 178 | 182.1 | full 50 |
| elkjs interactive | 50 | 408 | 40 % | 44.8 % | 74.9 % | - | 268 | 198 | 1 of 88305 (0 %) | 0 of 489 (0 %) | 8 of 23015 | 917.7 | 1004.4 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 24000 source nodes, collapsed  (load average at start 2.97, at end 2.47, highest during the repetitions 13.27; above 4: times indicative)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 221 | 20.4 % | 22 % | 37.3 % | - | 2426 | 880 | 0 of 262958 (0 %) | 21293 of 265235 (8 %) | 98 of 15691 | 2914.8 | 3890 | full 50 |
| arqlet auto | 50 | 221 | 22.9 % | 24.4 % | 41.6 % | - | 2384.5 | 1176.5 | 0 of 262759 (0 %) | 19526 of 265041 (7.4 %) | 100 of 19484 | 2949 | 3917.4 | declined 3, local 9, full 38 |
| arqlet widen | 50 | 221 | 29.5 % | 29.5 % | 54.7 % | - | 1480 | 1285.6 | 0 of 261788 (0 %) | 7830 of 264032 (3 %) | 60 of 26148 | 143.4 | 5778.1 | declined 6, local 44 |
| elk-rs fresh | 50 | 221 | 30.8 % | 31.1 % | 45.2 % | - | 2629 | 758 | 0 of 265376 (0 %) | 35354 of 266981 (13.2 %) | 33 of 33102 | 2970.1 | 3164.6 | full 50 |
| elk-rs interactive | 50 | 221 | 1.1 % | 1.4 % | 0.3 % | - | 7274.4 | 7537.2 | 0 of 256932 (0 %) | 810 of 257648 (0.3 %) | 4 of 18 | 1219.8 | 1245.9 | full 50 |
| elkjs interactive | 20 | 158 | 1.6 % | 2.3 % | 0.4 % | - | 11484.4 | 6606.2 | 0 of 99041 (0 %) | 432 of 99202 (0.4 %) | 5 of 11 | 9362 | 9763.6 | full 20 |

- ext-stopped: elkjs interactive budget 600 s after step 20

- dot:   dot is not installed on this machine (no system package installed) 

### toggle chain, 24000 source nodes, open1  (load average at start 2.51, at end 1.78, highest during the repetitions 15.52; above 4: times indicative)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 714 | 33.1 % | 35.3 % | n/a | - | 6798.2 | 476 | 0 of 277789 (0 %) | 12314 of 279943 (4.4 %) | 22 of 47485 | 3426.3 | 3534.8 | full 50 |
| arqlet auto | 50 | 714 | 33.1 % | 35.3 % | n/a | - | 6798.2 | 476 | 0 of 277789 (0 %) | 12314 of 279943 (4.4 %) | 22 of 47485 | 3410.2 | 3508.6 | full 50 |
| arqlet widen | 50 | 714 | 20.8 % | 20.8 % | n/a | - | 1038.9 | 425.7 | 0 of 304328 (0 %) | 1162 of 306809 (0.4 %) | 305 of 24915 | 449.2 | 6300.9 | local 43, declined 7 |
| elk-rs fresh | 50 | 714 | 35.3 % | 37.6 % | n/a | - | 602.8 | 272.2 | 0 of 312426 (0 %) | 5434 of 315462 (1.7 %) | 15 of 54524 | 2986.3 | 3159.1 | full 50 |
| elk-rs interactive | 50 | 714 | 1.7 % | 2.5 % | n/a | - | 7858.6 | 7728.3 | 0 of 273855 (0 %) | 914 of 276618 (0.3 %) | 22 of 820 | 1333.2 | 1347.8 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### patch chain, 12000 source nodes, plain  (load average at start 2.07, at end 3.7, highest during the repetitions 3.78)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 11251 | 48 % | 53.1 % | n/a | 33.2 % | 4919.3 | 107.3 | 15 of 1364440 (0 %) | 1278 of 1751365 (0.1 %) | 51 of 329134 | 4603.3 | 5082.4 | full 50 |
| arqlet localPatch | 50 | 11251 | 77.4 % | 77.6 % | n/a | 68.7 % | 4481.1 | 0 | 11 of 1365048 (0 %) | 1264 of 1751999 (0.1 %) | 52 of 538992 | 723.7 | 5550.3 | declined 12, kept 14, local 24 |
| elk-rs fresh | 50 | 11251 | 44.3 % | 46.9 % | n/a | 20.9 % | 31209.5 | 144.8 | 27 of 1384943 (0 %) | 281354 of 1653613 (17 %) | 292 of 288976 | 3280.5 | 3688.3 | full 50 |
| elk-rs interactive | 50 | 11251 | 0 % | 0 % | n/a | 0 % | 19978.7 | 17569 | 14 of 1269639 (0 %) | 6742 of 1573581 (0.4 %) | no eligible | 1999.9 | 2379.8 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### patch chain, 24000 source nodes, plain  (load average at start 3.7, at end 3.11, highest during the repetitions 3.7)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 12865 | 48 % | 54.9 % | n/a | 32.6 % | 1791.7 | 101.9 | 13 of 1278191 (0 %) | 939 of 1611091 (0.1 %) | 71 of 333769 | 6378 | 6426.2 | full 50 |
| arqlet localPatch | 50 | 12865 | 73.8 % | 75.2 % | n/a | 63.6 % | 1596 | 0 | 13 of 1279103 (0 %) | 897 of 1612002 (0.1 %) | 36 of 523906 | 940.3 | 7065.4 | local 22, declined 14, kept 14 |
| elk-rs fresh | 50 | 12865 | 46.9 % | 48.5 % | n/a | 24.4 % | 42148.6 | 309.5 | 45 of 1221213 (0 %) | 219899 of 1404332 (15.7 %) | 137 of 311658 | 4707.7 | 5177.9 | full 50 |
| elk-rs interactive | 50 | 12865 | 0 % | 0 % | n/a | 0 % | 37912 | 24136.5 | 7 of 941506 (0 %) | 5390 of 1144095 (0.5 %) | no eligible | 2817.2 | 3834.1 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 

### patch chain, 3000 source nodes, plain  (load average at start 2.79, at end 2.38, highest during the repetitions 3.06)

| engine / mode | steps | boxes (median) | kept exactly | kept within 10 | kept within 10 after median shift | kept exactly, steps without a property-only write | mean disp. | p95 disp. | rank flips | order flips | unchanged routes changed | median ms | p95 ms | outcomes |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet control | 50 | 2777 | 35.1 % | 40.4 % | n/a | 22.7 % | 1467.7 | 650.3 | 6 of 333941 (0 %) | 340 of 442611 (0.1 %) | 26 of 56014 | 717.8 | 801.3 | full 50 |
| arqlet localPatch | 50 | 2777 | 80.7 % | 80.7 % | n/a | 77 % | 1338.6 | 0 | 5 of 334316 (0 %) | 322 of 443013 (0.1 %) | 115 of 133093 | 88.8 | 785.5 | local 32, declined 10, kept 8 |
| elk-rs fresh | 50 | 2777 | 28.2 % | 31.5 % | n/a | 13.3 % | 7839.3 | 22822 | 26 of 342278 (0.01 %) | 98628 of 419055 (23.5 %) | 55 of 42839 | 443.2 | 553.5 | full 50 |
| elk-rs interactive | 50 | 2777 | 0 % | 0 % | n/a | 0 % | 2116.3 | 2232.5 | 10 of 328087 (0 %) | 1895 of 412360 (0.5 %) | no eligible | 234.7 | 282.1 | full 50 |

- dot:   dot is not installed on this machine (no system package installed) 
