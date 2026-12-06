# `localPatch` step 3 (#431, ADR 0040): communities, detail tiers, reparent, smaller work budget, 2026-12-06

Driver: `crates/runtime/examples/patch_stream.rs`, config `lp` (`localPatch` alone) against `default` (and, at the 100k source,
`PHASES_ONLY`, `lp` only). Provisional, indicative; the machine was shared and loaded.

- Machine: Apple M3 (8 cores), 16 GB, macOS (Darwin 25.0.0). Build: `cargo build --profile fast` (release optimisation level, no LTO),
  not `--release`: times are comparable among themselves, not with the release numbers of `local-patch-lp-20261205.md`. Load average
  4 to 7 during the runs. Medians of 3 samples (2 at the 100k source), one process per view.
- Revision: branch `local-patch-431c` on origin/main `d19b8e3` (detail tiers, #463) plus the commits of this branch.
- Seed: the driver's xorshift stream starts at 7 for every kind; graph `synthetic:N` (package > dir > file > symbol, 70/15/15 %
  edges); `import_graph_with(.., limit 10000, ..)`. New driver variants: `comm` (`levelOfDetail.depth 1`, `communities: 200`) and
  `auto` (`levelOfDetail.detail: auto`, target 250 ms). Writes name source nodes, most below a collapsed container.
- Gates: G1 line-node hits 0 in every local patch; G2 geometry issues not above the fresh layout; G3 in the property test
  (every edge routed, ends at its ports); G4 hard violations not above the *drawing before* and no new shared line (see the note
  on inherited shared lines); G5 crossings and bends of local patches against fresh: 0.92 to 1.048 and 0.975 to 1.004.

## Outcome and time per write (ms, medians; fresh = the layout of the same patched view; `lp` outcome local/kept/declined)

2.8k source:

| view | kind | default | `lp` | fresh | outcome |
|---|---|---|---|---|---|
| open-all (2 772 boxes, 2 526 routes) | add_node | 323 | 136 | 322 | 3 / 0 / 0 |
| | remove_node | 582 | 149 | 630 | 3 / 0 / 0 |
| | add_edge | 570 | 211 | 628 | 3 / 0 / 0 |
| | remove_edge | 562 | 140 | 607 | 3 / 0 / 0 |
| | add_edge_across, property | 383, 643 | 4, 2 | 423, 684 | 0 / 3 / 0 |
| | reparent | 661 | 747 | 645 | 0 / 0 / 3 (a gate: a new route within the clearance of a box, through a box, a shared line) |
| comm (72 boxes, communities collapsed) | all 7 kinds | 20 to 36 | 1 to 3 | 19 to 35 | 19 kept, 2 local (remove_node, reparent), 0 declined |
| auto (1 121 boxes, 893 routes) | all 7 kinds | 83 to 212 | 94 to 275 | 82 to 227 | 0 / 0 / 21: hubs (tier set `hubRefs`) 15, partition changed 6 |

12k source:

| view | kind | default | `lp` | fresh | outcome |
|---|---|---|---|---|---|
| open1 (306 boxes, 1 545 routes) | add_node, add_edge, add_edge_across, property | 612 to 1 364 | 3 to 10 | 603 to 1 203 | 12 kept |
| | remove_node | 1 124 | 56 | 1 114 | 2 local, 1 kept |
| | remove_edge | 633 | 5 | 625 | 1 local, 2 kept |
| | reparent | 618 | 56 | 629 | 3 / 0 / 0 |
| comm (same view; the communities divide nothing here) | | as open1 | | | as open1 |
| auto (1 174 boxes, 879 routes) | all 7 kinds | 116 to 117 | 130 to 132 | 111 to 113 | 0 / 0 / 21: hubs 20, partition changed 1 |

In the `auto` views every decline costs 10 to 90 ms over the default path in the table above, which was taken before the early
decline for hubs (below); with it the decline is said before any layout work.

## 100k source (`PHASES_ONLY`, ms)

| view | write | `lp` | what happened |
|---|---|---|---|
| open1 (2 592 boxes, 21 902 lifted routes; import 71 s) | add_node, add_edge, remove_edge, remove_node (below a collapsed container) | 67 to 81 | the view did not change: the drawing is kept |
| | property | 45 to 84 | properties only: kept |
| | remove_node (a lifted edge goes) | 998 | local, 21 901 of 21 901 routes carried |
| | add_edge_across | 4 828 | local, 8 routes built, 521 million of 904 million steps |
| | add_edge_across (the other sample) | 92 937 | declined: work budget 904.6 million of 904.2 million steps; local attempt 3 108, then the layout 89 800 |
| | reparent | 90 111 and 99 219 | declined: work budget (908 million of 904 million steps); local attempt 7 122 and 3 061, layout 82 961 and 96 122 |
| comm (259 boxes, 1 957 routes; import 0.6 s) | 9 writes | 28 to 38 | the view did not change: kept (this is also the cost of staging, the partition and the comparison at 100k) |
| | reparent | 358 | declined: the partition changed (a node moved between communities), layout 322 |
| auto (221 boxes, 913 routes; import 1.6 s) | 8 of 10 writes | 180 to 190 | declined: hubs (the tier set `hubRefs`), layout 153 |
| | reparent | 271 and 189 | partition changed / hubs |

Budget: 904 million steps (20 million plus 50 000 per route of the touched root area) against 1 485 million before. A step took
3.4 to 7.8 ns here (3 108 ms and 7 122 ms for about 905 million steps; the successful 521 million took 4 800 ms). A declined patch at
100k spent 3.1 to 7.1 s on the local attempt against 83 to 96 s for the layout it falls back to (at most 7 to 8 %); in this run
the step budget was not the dominant cost of a decline, the full layout is. The cap of a quarter of the estimate does not bind at
this view (1.8 billion steps); it binds for small views (the cap of the 2.8k open-all view is about 38 million steps).

## Findings

- The tier's choice is the limit of what localPatch can do for `detail: auto`: at the default target the views are small (221 to
  1 174 boxes), the tier sets `hubRefs` in almost all of them, and the whole layout costs about the target (153 ms at 100k). Local
  `hubRefs` would be the step that makes the path apply there; for these views the gain is at most the layout time of 100 to 150 ms.
- The partition is the second limit: in the random streams with communities, 50 of 96 writes moved a node between communities
  (the nested Louvain levels move with a single edge). A reparent between communities of one container could be handled by the
  same machinery (a moved node), which the partition check declines on purpose.
- The first random reparent stream found a repaired route that hugged a box (hard violation 1 against 0 in the fresh layout): the
  local gates did not check the required clearance. Now they do for a patch's new and changed routes; the share of declines for a
  gate went up in the streams at depth 2 (from 3 to 9 of 23 declines).
- Inherited shared lines: the base drawing of 2.8k open-all has one shared line pair; a local patch that does not touch it keeps it
  (hard 1) where a fresh layout of the patched view has 0 in 2 of 3 samples (remove_node, remove_edge). G4 holds against the drawing
  before (no new pair), not against fresh there, as in the baseline of ADR 0040.
- `patch` results of the default path dropped `Snapshot::detail` (the report of the first view); it is kept now.

## Fingerprints and tests

The 15 default views of `fingerprints-20261202-default-0.13.0.jsonl` (release `bench`, limit 100, threads 1 and 4, one repetition;
`fingerprint_compare.py`): `identical 14, input changed 1`. The one is layerweave-code: the dataset file in the checkout was
regenerated since the reference (the known drift, `graphNodes`/`graphEdges` differ), so it is not comparable; it was not restored
here. The other 14 are byte-identical. `cargo test --profile fast --workspace` passes (runtime `all`: 814 passed, 10 ignored), and
`local_patch::` also in the debug profile (18 passed).
