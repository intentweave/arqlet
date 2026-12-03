# Border contracts: how stable is the abstract plan under a small patch? (#257, ADR 0035 draft, measurement)

Date: 2026-12-03. Machine: Apple M3, macOS (Darwin 25.0.0), rustc 1.99.0. Revision: main 9624c89 plus the driver
`crates/runtime/examples/border_contract.rs` (the commit that adds this file). Profile: `--profile fast` (release optimisation, no
LTO), native, default `LayoutOptions` (single pass), one thread of work. Load average 5 to 15 during the runs (other agents
active), so the layout times in the raw file are not for comparison. Single process, single run per row; the means are over
the samples of the column "samples" (patch positions drawn with a fixed LCG seed). Raw lines:
`benchmarks/results/border-contract-stability-20261203.jsonl`. `synthetic-2k` (benchmarks/inputs) was stopped after more than 30 s
CPU in its first layout and has no rows (not investigated).

Driver (production path untouched; it calls `arqlet_layout::layered_plans`, the layout of an import without refinement, and
`abstract_routing::build`, once before and once after each patch, on the whole graph, no view limit):

    cargo build --profile fast -p arqlet-runtime --example border_contract --locked
    for f in layerweave-code uml-class workflow-dag bpmn-pools network-vlan org-chart; do
      target/fast/examples/border_contract file benchmarks/inputs/$f.json 5; done
    target/fast/examples/border_contract synthetic 3000 5
    target/fast/examples/border_contract synthetic 12000 3

`synthetic N` is a nested generated graph (package > dir x5 > file x5 > symbol x8, 231 nodes a package; 1.5 edges a symbol:
70 % in the file, 15 % in the package, 15 % anywhere; seed 1), not `benchmarks/scaling/series.generate` of the baseline, so N
is the requested size (2772 and 11781 nodes were drawn) and the numbers are not comparable one to one with the baseline's.
A control (the same graph laid out twice) gives 100 % everywhere in every row: the plan is deterministic.

## What is compared

For every container (area) that exists before and after, the root left out:

- content: same flow, ranks (border and side nodes left out, order inside a rank included), chains, reversed links.
  "Order ignored": the same but the ranks compared as sets.
- contract: the border and side nodes of the area (`AreaPlan::borders`, `sides`) by rank and by order, as edge ids.
- both: content and contract. Subtree stable: the area and every container below it keep both (its inside could stay
  physically fixed as a block).
- Edges present before and after: keep their path (the `Section`s: area, channel, from, to) or path and lane (all channel
  assignments of the edge: channel, `Lane` of both ends, slot).
- Local share (an ESTIMATE, in units, not time): the share of placement units (elements of the ranks) and routing units (sections
  plus channel assignments) that lie in areas that are subtree stable and whose own units are equal. The root and every ancestor
  of a changed area count as recomputed (they hold the channels between the changed and the rest, and their children's sizes
  change). Units are counts; the real cost per unit differs (routing per channel pair constraints), so a time share can
  differ markedly.

## Results (means over samples, percent)

Patches: OneInFile = 1 node and 1 edge into the container of a random leaf, edge to that leaf; OneAcross = the same, edge to a
random other leaf; TenInOne = 10 nodes and 10 edges into one container; TenSpread = 10 nodes into 10 random containers;
RemoveNear / RemoveAcross = 1 edge removed inside one container / across containers.

| graph | nodes | areas | patch | samples | content % | content, order ignored % | contract % | both % | subtree stable % | edges keep path % | edges keep path+lane % | placement local % (est.) | routing local % (est.) |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| layerweave-code | 148 | 22 | OneInFile | 5 | 64.8 | 95.2 | 63.8 | 56.2 | 52.4 | 95.1 | 47.3 | 37.3 | 32.2 |
| layerweave-code | 148 | 22 | OneAcross | 5 | 39.0 | 72.4 | 30.5 | 26.7 | 24.8 | 92.3 | 10.5 | 2.8 | 1.7 |
| layerweave-code | 148 | 22 | TenInOne | 5 | 39.0 | 95.2 | 30.5 | 22.9 | 21.0 | 95.1 | 7.9 | 1.9 | 1.0 |
| layerweave-code | 148 | 22 | TenSpread | 5 | 39.0 | 70.5 | 37.1 | 26.7 | 22.9 | 84.0 | 9.3 | 2.1 | 1.2 |
| layerweave-code | 148 | 22 | RemoveNear | 5 | 71.4 | 96.2 | 66.7 | 62.9 | 60.0 | 95.5 | 66.1 | 39.5 | 34.5 |
| layerweave-code | 148 | 22 | RemoveAcross | 5 | 39.0 | 82.9 | 39.0 | 29.5 | 25.7 | 100.0 | 14.7 | 3.3 | 2.1 |
| uml-class | 43 | 21 | OneInFile | 5 | 95.0 | 95.0 | 95.0 | 95.0 | 90.0 | 100.0 | 100.0 | 80.4 | 51.3 |
| uml-class | 43 | 21 | OneAcross | 5 | 69.0 | 83.0 | 68.0 | 57.0 | 56.0 | 81.8 | 58.8 | 40.2 | 9.2 |
| uml-class | 43 | 21 | TenInOne | 5 | 62.0 | 95.0 | 50.0 | 27.0 | 27.0 | 100.0 | 38.2 | 14.0 | 0.0 |
| uml-class | 43 | 21 | TenSpread | 5 | 53.0 | 64.0 | 47.0 | 39.0 | 34.0 | 100.0 | 71.8 | 20.9 | 3.3 |
| uml-class | 43 | 21 | RemoveNear | 5 | 70.0 | 96.0 | 62.0 | 41.0 | 40.0 | 95.2 | 50.3 | 26.4 | 5.4 |
| uml-class | 43 | 21 | RemoveAcross | 5 | 82.0 | 90.0 | 65.0 | 59.0 | 58.0 | 100.0 | 47.1 | 44.0 | 17.1 |
| workflow-dag | 72 | 9 | OneInFile | 5 | 87.5 | 87.5 | 87.5 | 87.5 | 87.5 | 97.9 | 84.2 | 83.2 | 54.0 |
| workflow-dag | 72 | 9 | OneAcross | 5 | 0.0 | 5.0 | 0.0 | 0.0 | 0.0 | 86.0 | 5.2 | 0.0 | 0.0 |
| workflow-dag | 72 | 9 | TenInOne | 5 | 45.0 | 45.0 | 45.0 | 45.0 | 45.0 | 91.9 | 48.4 | 42.8 | 28.0 |
| workflow-dag | 72 | 9 | TenSpread | 5 | 5.0 | 7.5 | 5.0 | 5.0 | 5.0 | 77.8 | 6.3 | 3.9 | 2.7 |
| workflow-dag | 72 | 9 | RemoveNear | 5 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 95.7 | 61.8 |
| workflow-dag | 72 | 9 | RemoveAcross | 5 | 27.5 | 35.0 | 12.5 | 12.5 | 12.5 | 92.1 | 26.1 | 11.2 | 7.1 |
| bpmn-pools | 26 | 6 | OneInFile | 5 | 76.0 | 80.0 | 88.0 | 76.0 | 68.0 | 99.0 | 85.5 | 60.8 | 53.1 |
| bpmn-pools | 26 | 6 | OneAcross | 5 | 60.0 | 64.0 | 64.0 | 56.0 | 52.0 | 98.0 | 75.5 | 47.1 | 43.1 |
| bpmn-pools | 26 | 6 | TenInOne | 5 | 72.0 | 80.0 | 80.0 | 72.0 | 64.0 | 97.5 | 76.0 | 44.9 | 38.4 |
| bpmn-pools | 26 | 6 | TenSpread | 5 | 20.0 | 24.0 | 32.0 | 12.0 | 4.0 | 78.0 | 38.5 | 2.4 | 1.4 |
| bpmn-pools | 26 | 6 | RemoveNear | 5 | 64.0 | 72.0 | 60.0 | 56.0 | 56.0 | 86.2 | 62.6 | 46.8 | 39.4 |
| bpmn-pools | 26 | 6 | RemoveAcross | 5 | 40.0 | 52.0 | 36.0 | 36.0 | 36.0 | 96.2 | 58.9 | 26.8 | 19.6 |
| network-vlan | 37 | 6 | OneInFile | 5 | 48.0 | 80.0 | 80.0 | 48.0 | 28.0 | 87.5 | 78.8 | 24.2 | 14.8 |
| network-vlan | 37 | 6 | OneAcross | 5 | 16.0 | 68.0 | 64.0 | 16.0 | 12.0 | 83.0 | 42.4 | 7.5 | 3.3 |
| network-vlan | 37 | 6 | TenInOne | 5 | 48.0 | 80.0 | 80.0 | 48.0 | 28.0 | 90.7 | 80.3 | 21.6 | 13.1 |
| network-vlan | 37 | 6 | TenSpread | 5 | 4.0 | 12.0 | 20.0 | 4.0 | 4.0 | 35.8 | 20.3 | 1.7 | 0.4 |
| network-vlan | 37 | 6 | RemoveNear | 5 | 84.0 | 84.0 | 84.0 | 84.0 | 68.0 | 87.9 | 85.2 | 47.5 | 24.5 |
| network-vlan | 37 | 6 | RemoveAcross | 5 | 16.0 | 80.0 | 72.0 | 12.0 | 12.0 | 92.7 | 36.5 | 6.6 | 1.9 |
| org-chart | 104 | 34 | OneInFile | 5 | 97.0 | 97.0 | 97.0 | 97.0 | 90.9 | 99.3 | 97.4 | 86.4 | 81.6 |
| org-chart | 104 | 34 | OneAcross | 5 | 84.8 | 84.8 | 80.6 | 80.6 | 79.4 | 92.4 | 84.9 | 69.4 | 61.2 |
| org-chart | 104 | 34 | TenInOne | 5 | 87.9 | 87.9 | 87.9 | 87.9 | 79.4 | 92.9 | 87.1 | 68.3 | 58.2 |
| org-chart | 104 | 34 | TenSpread | 5 | 64.2 | 64.8 | 69.7 | 64.2 | 38.2 | 85.7 | 63.9 | 28.5 | 20.7 |
| org-chart | 104 | 34 | RemoveNear | 5 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 100.0 | 95.9 | 91.3 |
| org-chart | 104 | 34 | RemoveAcross | 5 | 97.0 | 97.0 | 95.8 | 95.8 | 90.9 | 98.8 | 97.1 | 87.1 | 82.3 |
| synthetic-3000 | 2772 | 373 | OneInFile | 5 | 0.0 | 99.7 | 2.2 | 0.0 | 0.0 | 99.9 | 6.1 | 0.0 | 0.0 |
| synthetic-3000 | 2772 | 373 | OneAcross | 5 | 11.0 | 98.4 | 18.7 | 9.6 | 9.0 | 100.0 | 17.1 | 6.1 | 5.2 |
| synthetic-3000 | 2772 | 373 | TenInOne | 5 | 0.5 | 99.7 | 2.0 | 0.3 | 0.3 | 99.9 | 6.6 | 0.1 | 0.1 |
| synthetic-3000 | 2772 | 373 | TenSpread | 5 | 0.2 | 97.4 | 2.1 | 0.2 | 0.2 | 99.4 | 5.6 | 0.1 | 0.0 |
| synthetic-3000 | 2772 | 373 | RemoveNear | 5 | 54.0 | 99.8 | 58.6 | 51.9 | 51.3 | 100.0 | 56.8 | 45.8 | 40.0 |
| synthetic-3000 | 2772 | 373 | RemoveAcross | 5 | 9.5 | 98.8 | 18.1 | 7.6 | 7.5 | 100.0 | 15.8 | 5.4 | 4.7 |
| synthetic-12000 | 11781 | 1582 | OneInFile | 3 | 99.9 | 99.9 | 99.9 | 99.9 | 99.8 | 100.0 | 99.9 | 81.0 | 66.2 |
| synthetic-12000 | 11781 | 1582 | OneAcross | 3 | 51.5 | 99.6 | 51.9 | 49.9 | 49.9 | 100.0 | 50.2 | 32.7 | 26.1 |
| synthetic-12000 | 11781 | 1582 | TenInOne | 3 | 67.1 | 99.9 | 69.5 | 66.9 | 66.9 | 100.0 | 69.3 | 53.7 | 43.9 |
| synthetic-12000 | 11781 | 1582 | TenSpread | 3 | 70.3 | 99.4 | 72.0 | 69.6 | 69.0 | 99.8 | 72.2 | 51.6 | 41.8 |
| synthetic-12000 | 11781 | 1582 | RemoveNear | 3 | 99.9 | 99.9 | 99.9 | 99.9 | 99.8 | 100.0 | 99.9 | 81.0 | 66.2 |
| synthetic-12000 | 11781 | 1582 | RemoveAcross | 3 | 37.2 | 99.7 | 40.2 | 36.7 | 36.7 | 100.0 | 42.4 | 28.5 | 23.2 |

## Reading

- Rank membership is stable on the synthetic graphs: with the order ignored, 97 to 100 % of the containers keep their content, and
  99.4 to 100 % of the edges keep their path (the section sequence). On the small benchmark graphs it is not (content as sets 5
  to 97 %, paths 36 to 100 %, worst for TenSpread and cross-container patches).
- The order is not. Across the 8 graphs the mean over containers that keep content and contract is 70 % (OneInFile), 37 %
  (OneAcross), 46 % (TenInOne), 28 % (TenSpread). It depends strongly on the case and not monotonically on size:
  synthetic-3000, OneInFile: 0.0 % (the order of nearly every container moves, content as sets 99.7 % unchanged); synthetic-12000,
  OneInFile: 99.9 %. The cause of the cascade at 3000 is a random restart that wins by a hair (next section).
- A patch that adds an edge across containers (OneAcross, RemoveAcross, TenSpread) changes the contract of every container on the
  path between the ends and the common ancestor, and with it their subtree; on synthetic-12000 that leaves 37 to 69 % of the
  containers stable where the in-file patches leave 99.8 %.
- Lanes follow the order: edges keeping path and lane are 6 % (synthetic-3000, OneInFile) to 99.9 % (synthetic-12000).
- Local share, synthetic-12000, OneInFile (the case of the baseline): placement 81 %, routing 66 % of the units lie in
  unchanged blocks. The rest is the chain package > dir > file and, above all, the root. ESTIMATE of the effect on the
  baseline's 13.3 s patch (phases 5.5 s routing, 3.7 s placement, 2.8 s construction, 0.9 s growth, 0.7 s finalization, 0.6 s plan):
  the plan stays global (0.6 s); if the other phases scale like their units, 19 to 34 % of 12.7 s, so about 3 to 5 s in
  all instead of 13 s, before the cost of the contract bookkeeping. It was not built or timed.
- Where the order cascades (synthetic-3000, all patches but RemoveNear; the small benchmark graphs with a cross-container
  patch) the local share is 0 to 6 % at 3000 (RemoveNear 46 %) and mostly below 50 % on the small graphs: block reuse would find nothing to keep.

## Limits

Small samples (3 to 5 positions), one seed, one synthetic shape, whole graph (no bounded view). The abstract plan is compared,
not the physical layout: a container with an unchanged plan could still move if its parent's channel changes its offset
(that is a translation, not a relayout), or change its size if a descendant changed (counted as changed here). No
timing of any block-wise relayout exists. The benchmark inputs are small and mostly flat; they say little about code-like views.

## Cause of the order cascade (investigated 2026-12-03, follow-up)

Found by a temporary trace (an `eprintln` in `hierarchical_sweep`, reverted, not committed; `BC_TRACE`, base layout of the
synthetic graph, `--profile fast`). The default single pass orders all areas together in `hierarchy_order::hierarchical_sweep`
(`crates/layout/src/hierarchy_order.rs`, called at `crates/layout/src/lib.rs:5288`; `RUNS_SINGLE_PASS` = 5 runs). Run 0 starts from
the given order (the per-area order, local), run 1 sweeps the other way, run 2 starts from the top ranks reversed, runs 3 and 4
start from every rank of every area shuffled (`hierarchy_order.rs:1007` to `1024`: one xorshift stream seeded from the run number
and `order_seed`, consumed rank by rank over `model.areas` in map order). The fewest crossings win, ties keep the earlier run
(`hierarchy_order.rs:1044`). Crossings of the five runs (the function is called twice per import with the same result):

| graph | before | run 0 | run 1 | run 2 | run 3 | run 4 | winner |
|---|---|---|---|---|---|---|---|
| synthetic 2772 nodes | 38182 | 31763 | 32364 | 31763 | 34291 | 31687 | run 4 (shuffled), by 76 (0.24 %) |
| synthetic 11781 nodes | 480571 | 458075 | 466644 | 459997 | 459594 | 462690 | run 0 (given order), by 1519 (0.33 %) |

So the winner is a coin flip between near-tied runs. When run 0 wins, the result is the given, local order: a patch moves only
what it touches (99.9 % stable). When a shuffled run wins (2772 nodes), the result is the product of a stream of random numbers
that is consumed over every rank of every area: one added node changes the length of one rank and so shifts the stream for
every area after it in map order, which gives a different shuffle everywhere, a different winner order, and a changed order in
nearly every container (0.0 % stable) with the membership unchanged (99.7 %). This is not size dependent in itself: the
12 000 case also leaves 50 % (OneAcross) to 37 % (RemoveAcross) when a patch with a cross-container edge lets a shuffled run
win; whether run 0 or a shuffle wins in a given view is an accident of near-equal crossings.

Not the cause (checked in the code): `Mode::Chooser` and the auto choice (`singlePassAuto`) do not run in this path; the
earlier order is passed (`placement_order.rs` `follow_order`) but `hierarchical_sweep` starts every shuffled run from scratch;
`hierarchical_order` in `layered_plan.rs` (global layering) is not called by the default.

Fixes (none built; each changes the default output, so each needs a gate and an option):
1. Seed each shuffle per area and rank (a hash of area id, rank index, run, `order_seed`) instead of one stream: the shuffles
   become local, so a patch no longer re-shuffles untouched areas. Cheap (a few lines at `hierarchy_order.rs:1008` to `1022`).
   Not byte-identical to today: the shuffles differ, so views where a shuffled run wins change their order.
2. Prefer run 0 with a margin (a shuffled run must win by more than some share of the crossings), or with a previous plan, start
   only the runs from it: keeps the order of untouched areas, may cost crossings (here 0.2 %).
3. Both: stability where it is cheap, plus a warm start for the patch. The quality gates decide; the cost measured here is the
   0.24 % crossings between run 0 and the winner at 2772 nodes.
