# stableOrder: a patch that takes the hierarchical order from the earlier drawing (#257, ADR 0035, measurement)

Date: 2026-12-03. Machine: Apple M3, macOS (Darwin 25.0.0), rustc 1.99.0. Revision: main 9624c89 plus this branch (the commit that
adds this file). Profile: `--profile fast` for the stability and quality tables (release optimisation, no LTO), `--release`
for the fingerprint check. Load average 9 to 20 during the runs (other agents active, and cargo builds and tests of this
branch ran beside the synthetic runs), so every time column is a single noisy run and shows no more than that the three
variants are of the same order; no speed claim rests on it.

Raw lines: `benchmarks/results/stable-order-small-20261203.jsonl` (6 benchmark inputs, 5 patch positions each),
`benchmarks/results/stable-order-synthetic-20261203.jsonl` (3 positions at N=3000, 2 at N=12000; 2772 and 11781 nodes drawn).
The load was 8 to 20; the synthetic run (final code) ran at the lower end for most of its time.

## What the option does

`LayoutOptions::stableOrder` (default off, omitted when off). When a layout continues an earlier drawing with every node placed
again (what the `patch` operation does for a view that does not abstract: `compute(patched, Some(earlier), all nodes)`), and
all layered areas of the earlier drawing flow along one axis:

1. every area starts from the order of the earlier plans as it is (the plans are marked `fixed`, so the placement inserts new
   elements after their predecessors and does not improve each area on its own first; `crates/layout/src/lib.rs`, `warm_order`);
2. the hierarchical order of all areas runs from that order, which today's patch does not run at all (the sweep is an import
   step: `previous.is_none()`);
3. its other runs (reversed, shuffled starts; run 3 and 4) take over only when they draw 2 % fewer crossings than the best run so
   far (`hierarchy_order::hierarchical_sweep_margin`, `STABLE_MARGIN_PERCENT`; integer arithmetic in `u64`). Margin 0 is the
   import, bit for bit.

Why its own option and not `incrementalPatch`: the patch path that reaches this code is the full layout from the earlier drawing,
which `incrementalPatch` falls back to for every layered area (rule 4) and which a patch takes without the option; the order
fix helps both and does not depend on the local path. `incrementalPatch` keeps its meaning.

## Defaults unchanged

`python3 benchmarks/fingerprint_compare.py benchmarks/results/fingerprints-20261202-default-0.13.0.jsonl NEW.jsonl` on the 15
views of `benchmarks/run.sh` (limit 100, `bench --reps 1 --threads 1,4`, release build with `benchmark-timings`, the datasets
of the main checkout): `summary: identical 15`. The option's code runs only with `stableOrder` set.

## Measurement

For each graph: the graph is laid out (import, defaults), a patch is applied, and the patched graph is laid out three ways:
"import" (fresh, `compute(patched, None)`), "patch" (today's patch: `compute(patched, Some(earlier), all)`), "stableOrder" (the
same with the option). Subtree stable = the share of containers (root left out) that keep content and border contract, with all
containers below them, against the drawing before the patch (`border_contract::compare` on the stored plans of each result).
Quality: crossings, bends and line-node hits of `published_metrics`. Patches as in border-contract-stability-20261203.md
(OneInFile, OneAcross, TenInOne, TenSpread, RemoveNear, RemoveAcross). Driver:

    cargo build --profile fast -p arqlet-runtime --example border_contract --locked
    for f in layerweave-code uml-class workflow-dag bpmn-pools network-vlan org-chart; do
      target/fast/examples/border_contract patchpath file benchmarks/inputs/$f.json 5; done
    target/fast/examples/border_contract patchpath synthetic 3000 3
    target/fast/examples/border_contract patchpath synthetic 12000 2

## Results: synthetic nested graphs (uniform flow)

| graph | patch | subtree stable % (import / patch / stableOrder) | crossings (import / patch / stableOrder) | bends | line-node hits | ms |
|---|---|---|---|---|---|---|
| synthetic-3000 | OneInFile | 0 / 59.7 / 99.2 | 29972.7 / 30132.3 / 29845.3 | 11144 / 10905.3 / 11087.3 | 0 / 0 / 0 | 1008 / 1037.7 / 1253 |
| synthetic-3000 | OneAcross | 7.7 / 59.5 / 98.4 | 29943.3 / 30222.7 / 29961 | 11145.3 / 10911.3 / 11096.7 | 0 / 0 / 0 | 1077.7 / 1031 / 1225.3 |
| synthetic-3000 | TenInOne | 0 / 59.7 / 99.2 | 29957.7 / 30134 / 29877.7 | 11167.3 / 10918.7 / 11106 | 0 / 0 / 0 | 1008 / 1027.7 / 1240 |
| synthetic-3000 | TenSpread | 0.3 / 57.5 / 93 | 29814.3 / 30145.7 / 29891.3 | 11184.7 / 10913.3 / 11137.3 | 0 / 0 / 0 | 1004.7 / 1030 / 1231.3 |
| synthetic-3000 | RemoveNear | 64.6 / 59.7 / 99.5 | 29872.3 / 30127.3 / 29832 | 11090 / 10906 / 11076 | 0 / 0 / 0 | 1077 / 1028 / 1226.7 |
| synthetic-3000 | RemoveAcross | 0 / 59.3 / 98.7 | 29913.3 / 30087 / 29789 | 11135.3 / 10902 / 11070 | 0 / 0 / 0 | 987.7 / 1026 / 1220 |
| synthetic-12000 | OneInFile | 99.8 / 60.9 / 99.8 | 463899 / 460592 / 463901 | 48746 / 48163 / 48756 | 0 / 0 / 0 | 14263 / 12585 / 14985 |
| synthetic-12000 | OneAcross | 29.2 / 60.9 / 99.6 | 471714 / 460909 / 464514 | 48852 / 48169 / 49001 | 0.5 / 0 / 0 | 14402.5 / 12642 / 15082.5 |
| synthetic-12000 | TenInOne | 99.3 / 60.9 / 99.8 | 463942 / 460583 / 463944 | 48768 / 48185 / 48791 | 0 / 0 / 0 | 14372.5 / 12661 / 17025 |
| synthetic-12000 | TenSpread | 96.6 / 60.5 / 98.2 | 463874 / 460598 / 463944 | 48757 / 48174 / 48792 | 0 / 0 / 0 | 14436 / 12919.5 / 15151 |
| synthetic-12000 | RemoveNear | 99.8 / 60.9 / 99.8 | 463900 / 460586 / 463904 | 48748 / 48162 / 48753 | 0 / 0 / 0 | 15778.5 / 17009 / 18607.5 |
| synthetic-12000 | RemoveAcross | 50.3 / 60.9 / 99.7 | 470025 / 460352 / 463624 | 48747 / 48152 / 48742 | 0 / 0 / 0 | 14434.5 / 15758.5 / 20671 |

Sums over all rows (ratio to the import of the same row, mean of the ratios; subtree: mean):
import subtree % 45.6 crossings x 1.0 bends x 1.0 hits max 0.5 ms x 1.0
patch subtree % 60.0 crossings x 0.998 bends x 0.983 hits max 0.0 ms x 0.98
stable subtree % 98.7 crossings x 0.997 bends x 0.998 hits max 0.0 ms x 1.18

Reading: with `stableOrder`, 93 to 99.8 % of the containers keep content and contract after a patch at both sizes
(today's patch: 57 to 61 %; an import: 0 to 8 % at 2772 nodes where a shuffled run wins, 29 to 50 % at 11781 nodes for the
patches with a cross-container edge). Crossings are those of an import (at 11781 nodes at most 0.02 % above it, and 1.4 to 1.5 % below it where the import's own order is worse; at 2772 nodes 0.4 % below to 0.26 % above),
bends within 0.5 %, line-node hits 0 (the import has 0.5 on one row; never above). Time: not a gain. The option makes the
order stable, and the placement and routing still run for the whole view, so the patch costs about an import or somewhat
more (single runs at load: 1.2 times the import's in the mean over the rows; the patch without the option is 0.98 times).

## Results: the benchmark inputs (small, mostly mixed axes)

| graph | patch | subtree stable % (import / patch / stableOrder) | crossings (import / patch / stableOrder) | bends | line-node hits | ms |
|---|---|---|---|---|---|---|
| layerweave-code | OneInFile | 52.4 / 67.6 / 60 | 568.8 / 614.4 / 573.4 | 804.8 / 823.2 / 810 | 0 / 0 / 0 | 33.8 / 27.2 / 38.2 |
| layerweave-code | OneAcross | 24.8 / 64.8 / 34.3 | 631.6 / 732.4 / 621 | 842.8 / 814 / 832 | 0 / 0 / 0 | 32.8 / 34.8 / 40.4 |
| layerweave-code | TenInOne | 21 / 67.6 / 50.5 | 694.2 / 612 / 584.4 | 852.4 / 840.4 / 834.4 | 0 / 0 / 0 | 31.4 / 27.8 / 38.4 |
| layerweave-code | TenSpread | 22.9 / 48.6 / 34.3 | 631.2 / 664.8 / 608.6 | 812.4 / 822.4 / 833.6 | 0 / 0 / 0 | 33 / 26.6 / 36.6 |
| layerweave-code | RemoveNear | 60 / 64.8 / 52.4 | 583.8 / 601.6 / 575.8 | 794.4 / 810.8 / 809.2 | 0 / 0 / 0 | 32.8 / 26.8 / 36.8 |
| layerweave-code | RemoveAcross | 25.7 / 61.9 / 52.4 | 635.4 / 606.2 / 555.4 | 800.4 / 812.8 / 799.6 | 0 / 0 / 0 | 33.6 / 28 / 37.2 |
| uml-class | OneInFile | 90 / 90 / 90 | 3 / 3 / 3 | 49 / 49 / 49 | 0 / 0 / 0 | 2.8 / 2 / 2 |
| uml-class | OneAcross | 56 / 82 / 82 | 8.6 / 9.4 / 10.8 | 57.4 / 53.8 / 54.2 | 0 / 0 / 0 | 3 / 2.4 / 2.2 |
| uml-class | TenInOne | 27 / 90 / 90 | 3 / 3 / 3 | 65 / 67 / 67 | 0 / 0 / 0 | 3 / 2 / 2 |
| uml-class | TenSpread | 34 / 51 / 51 | 3.8 / 3 / 3.6 | 52.2 / 53 / 55 | 0 / 0 / 0 | 3.4 / 2 / 2 |
| uml-class | RemoveNear | 40 / 85 / 85 | 2.8 / 3.4 / 3.4 | 47 / 47.4 / 47 | 0 / 0 / 0 | 2.2 / 1.6 / 1 |
| uml-class | RemoveAcross | 58 / 80 / 80 | 1.2 / 2 / 2.2 | 43 / 43 / 43.4 | 0 / 0 / 0 | 2 / 1.2 / 1 |
| workflow-dag | OneInFile | 87.5 / 45 / 87.5 | 449.6 / 430.4 / 449.8 | 781.6 / 795.8 / 783.8 | 0 / 0 / 0 | 15.2 / 11 / 10.6 |
| workflow-dag | OneAcross | 0 / 40 / 75 | 454.2 / 435 / 452.6 | 794.4 / 811.2 / 801.6 | 0 / 0 / 0 | 13.4 / 12.2 / 11.4 |
| workflow-dag | TenInOne | 45 / 45 / 87.5 | 448.8 / 494.2 / 489.4 | 798.8 / 814 / 801.8 | 0 / 0 / 0 | 14.2 / 10.8 / 10.6 |
| workflow-dag | TenSpread | 5 / 17.5 / 35 | 608.8 / 629.4 / 632 | 757.2 / 774 / 782.2 | 0 / 0 / 0 | 15 / 10.8 / 10.4 |
| workflow-dag | RemoveNear | 100 / 50 / 100 | 433 / 415 / 433 | 785 / 798 / 785 | 0 / 0 / 0 | 14.2 / 10 / 10 |
| workflow-dag | RemoveAcross | 12.5 / 37.5 / 75 | 435.6 / 406 / 429.8 | 790.4 / 795.8 / 779.8 | 0 / 0 / 0 | 13.8 / 9.6 / 9.8 |
| bpmn-pools | OneInFile | 68 / 72 / 72 | 10.4 / 10.4 / 11.6 | 61 / 61.2 / 65.4 | 0 / 0 / 0 | 3 / 1.8 / 2 |
| bpmn-pools | OneAcross | 52 / 60 / 60 | 11.8 / 13.2 / 14.2 | 63.6 / 63.8 / 67 | 0 / 0 / 0 | 2.8 / 1.6 / 1.6 |
| bpmn-pools | TenInOne | 64 / 72 / 72 | 11 / 19.4 / 26 | 76.8 / 78.2 / 91.4 | 0 / 0 / 0 | 2.4 / 1.6 / 1.4 |
| bpmn-pools | TenSpread | 4 / 8 / 8 | 12 / 21.6 / 30.8 | 66.8 / 82.2 / 92.8 | 0 / 0 / 0 | 2 / 2 / 1.8 |
| bpmn-pools | RemoveNear | 56 / 68 / 68 | 8.6 / 9.4 / 10.4 | 55.8 / 56.2 / 57.8 | 0 / 0 / 0 | 1.4 / 1 / 1 |
| bpmn-pools | RemoveAcross | 36 / 40 / 40 | 3.8 / 7.6 / 7.6 | 49 / 52 / 52 | 0 / 0 / 0 | 1 / 1 / 1 |
| network-vlan | OneInFile | 28 / 60 / 60 | 23 / 23 / 24 | 114.4 / 114.4 / 114.4 | 0 / 0 / 0 | 3.2 / 2 / 2 |
| network-vlan | OneAcross | 12 / 52 / 52 | 26 / 29 / 47.8 | 115.8 / 120 / 125 | 0 / 0 / 0 | 3 / 2.2 / 2.2 |
| network-vlan | TenInOne | 28 / 60 / 60 | 25 / 25 / 33 | 131.4 / 131.4 / 132.8 | 0 / 0 / 0 | 3 / 2 / 2 |
| network-vlan | TenSpread | 4 / 8 / 8 | 29.4 / 30.2 / 70.8 | 137 / 141 / 152.4 | 0 / 0 / 0 | 3 / 2.2 / 2.4 |
| network-vlan | RemoveNear | 68 / 68 / 68 | 22.8 / 22.8 / 22.8 | 112 / 112 / 112 | 0 / 0 / 0 | 2 / 2 / 2 |
| network-vlan | RemoveAcross | 12 / 64 / 64 | 21.8 / 22.4 / 34 | 102.8 / 103.2 / 104 | 0 / 0 / 0 | 2 / 2 / 2 |
| org-chart | OneInFile | 90.9 / 90.9 / 90.9 | 41.8 / 41.8 / 41.8 | 341.4 / 341.2 / 341.2 | 0 / 0 / 0 | 9.2 / 7 / 7 |
| org-chart | OneAcross | 79.4 / 83.6 / 83.6 | 45 / 45.8 / 49.8 | 340.2 / 349 / 350.8 | 0 / 0 / 0 | 9.6 / 7.6 / 7.6 |
| org-chart | TenInOne | 79.4 / 90.9 / 90.9 | 48.4 / 67 / 67 | 356.2 / 357.6 / 357.6 | 0 / 0 / 0 | 9.6 / 7 / 7 |
| org-chart | TenSpread | 38.2 / 49.1 / 49.1 | 50.8 / 67.4 / 68.4 | 333.6 / 370 / 380.6 | 0 / 0 / 0 | 9.6 / 7.4 / 7.4 |
| org-chart | RemoveNear | 100 / 100 / 100 | 37 / 37 / 37 | 335 / 335 / 335 | 0 / 0 / 0 | 9 / 6 / 6 |
| org-chart | RemoveAcross | 90.9 / 91.5 / 91.5 | 38.2 / 37.2 / 37.2 | 332 / 332.6 / 332.6 | 0 / 0 / 0 | 8.8 / 6 / 6 |

Sums over all rows (ratio to the import of the same row, mean of the ratios; subtree: mean):
import subtree % 46.5 crossings x 1.0 bends x 1.0 hits max 0.0 ms x 1.0
patch subtree % 61.8 crossings x 1.125 bends x 1.018 hits max 0.0 ms x 0.76
stable subtree % 65.6 crossings x 1.263 bends x 1.036 hits max 0.0 ms x 0.8

Per input, mean over the six patch kinds (subtree stable %: import / patch / stableOrder; crossings relative to the import:
patch / stableOrder): layerweave-code 34 / 63 / 47 and 1.03 / 0.94; uml-class 51 / 80 / 80 and 1.13 / 1.21; workflow-dag 42 / 39 / 77
and 0.99 / 1.02; bpmn-pools 47 / 53 / 53 and 1.46 / 1.74; network-vlan 25 / 52 / 52 and 1.03 / 1.53; org-chart 80 / 84 / 84 and
1.12 / 1.14.

Reading: on the small inputs the option does not help in general. It helps on workflow-dag (mixed axes, 39 % to 77 %, crossings
as the import), and lowers crossings on layerweave-code (0.94 of the import) but keeps fewer containers than today's patch
(47 % against 63 %: the sweep finds more than 2 % to gain and reorders). On the others it changes little (uml-class, org-chart) or
draws more crossings than an import (bpmn-pools 1.74, network-vlan 1.53; a patch of 10 nodes is a quarter of a 37 node view).
Line-node hits are 0 in every cell. A first version without the margin on the first run, and a first guard-free version
(it ran on mixed-axes views too) gave 0 to 27 % stable containers on workflow-dag, bpmn-pools and org-chart: the earlier
orders did not carry over where the axes differ, hence the guard (one axis).

## Not measured

The runtime path (`patch` operation) end to end at 12 000 nodes: the driver calls `compute(patched, Some(earlier), all, options)`
as the runtime's fallback does; the incremental local path (`continue_patch`) is not touched, and `stableOrder` is off there
(not every node is placed again). Times on an idle machine. A larger sample than 2 to 5 positions. Edge-only patches at
12 000 nodes, where `continue_patch` could skip the full layout, are not different from the RemoveNear row here.

## Amendment (review of #399)

The orders are now frozen only where the sweep runs (one axis and `hierarchicalOrdering` on). Before, a patch into a drawing
with mixed axes froze them without a sweep, so new elements kept their predecessor's place without any crossing reduction. The
rows of this file on mixed-axis inputs (bpmn-pools, network-vlan, and the other small inputs with mixed axes) were measured
before this change and are not repeated here; with the change those inputs take the path of today's patch. The one-axis rows
are unaffected.
