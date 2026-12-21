# Away crossings: exchange of tracks (`uncrossTracks`, #1022)

Machine: Apple M3, heavily loaded while measuring (1-minute load 26 to 65, other builds and agents running), so the times are upper bounds and only their order is meaningful. Build: release (`layout-command`, `bench` with `benchmark-timings` for the fingerprints), revision a1e3686c plus this change. Options: default (off) against `{"uncrossTracks": true}`, `borderOrderByPeers` at its default (on). Gate: `benchmarks/eval/away-crossings-gate.mjs` (15 views, limit 100, import and refine, three runs, the minimum time of each arm; counts are identical in all runs). Classifier: `benchmarks/eval/shared-endpoint-classify.mjs` on the 13 local datasets of the earlier classifier run (import and refine, limit 100). elk-rs columns are copied from `ports-pass2-1022-20261221.md` (same views, same pin; not run again here: the elk-rs dependencies are not installed in this worktree).

## Step 1: which of the 41 are avoidable

The 41 pairs of the away class (13 datasets: activity-order 9, deployment-cluster 12, org-chart 4, cloud-architecture 8, bpmn-pools 2, layerweave-code 6) were tried with an offline oracle (a script, not committed: node, scored by the engine's own `metrics` operation, so by the same code as the gate). For every pair of routes the oracle exchanges the track coordinate of any set of up to three pairs of parallel inner segments (segment i of one route with segment j of the other, the routes keep their shape), screens the candidates by the crossings of the two routes with all routes, and keeps the best one that the metrics confirm: fewer crossings (crossings plus shared-endpoint crossings) and no more sibling overlaps, line-node hits, shared lines, near-node, hugging, container and near-parallel conflicts, touches or bends. Repeated over all pairs until nothing changes.

- Exchanges of equal-shape routes only (all inner segments, every permutation of a group of up to four routes): 4 of 41 pairs avoidable, 383 to 375 crossings on the six datasets with away pairs.
- Any matching of up to three segment pairs of two routes (also routes of different shapes): 9 of 41 pairs avoidable (41 to 32), 383 to 365 crossings on the six datasets, bends and every other conflict unchanged. org-chart 4 to 1, layerweave-code 6 to 1, deployment-cluster 12 to 11; activity-order (9), cloud-architecture (8) and bpmn-pools (2): none.
- The engine's implementation (below) reaches the same 41 to 32.
- The other 32 are not avoidable by exchanging track coordinates between two routes. That is a statement about this class of moves, not a proof: a route could take a different shape (more bends, or a different side for a back edge), or three or more routes could be ordered together (the fan-in of five routes at `join` in activity-order, and the three routes of `split`, have no pairwise exchange that helps; a permutation of the three equal-shape routes of `split` found nothing). The 6 pairs where a source and a target share a side (the back-edge case) were not changed by any exchange: the side is fixed by the ports, not by the track order. No oracle for the side choice of a back edge was built.

## Change

Option `uncrossTracks` (provisional, off by default, omitted when off; `LayoutOptions::uncross_tracks`, `crates/layout/src/track_uncross.rs`). After single pass has built its routes (before buses and the finishing step), every pair of routes that share an end node and cross is looked at. Candidates are the exchanges of up to three pairs of parallel inner segments between the two routes (at most 1,200 screened per pair, sets of one, then two, then three), screened by the crossings of the two routes with the routes whose bounding boxes meet them; a candidate whose pair crosses more than before is dropped without counting the others. The best six are checked with `route_conflicts` of the shared metric on a drawing of the routes and nodes near them: kept when the crossings of both routes (with all partners) are fewer and the line-node hits, shared lines, near-node segments, near-parallel runs and bends are not more, and the first and last segment keep their direction. At the end the engine's own test for a route through a node (`route_node_conflicts`, which also sees the header of a container) must show no new conflict, else the moves of that route are taken back (the shared metric alone let one such route through on synthetic-2k, in the first version). Three rounds over the pairs, a pair is not tried again unless one of its routes changed. Deterministic, no threads, no float function beyond comparisons: the result is the same for any `threads` value (test) and on every platform.

## Quality (refined, limit 100; crossings = crossings + shared-endpoint crossings)

| view | crossings off | on | elk-rs | shared off | on | elk-rs | bends off | on | elk-rs | length off | on | import ms off | on | refine ms off | on |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| cloud-architecture | 30 | 30 | 18 | 8 | 8 | 3 | 108 | 108 | 106 | 33963 | 33963 | 10 | 11 | 4 | 4 |
| activity-order | 91 | 91 | 36 | 22 | 22 | 7 | 79 | 79 | 90 | 21858 | 21858 | 7 | 7 | 4 | 4 |
| deployment-cluster | 109 | 107 | 71 | 14 | 12 | 3 | 227 | 227 | 162 | 68598 | 68598 | 11 | 20 | 5 | 5 |
| state-order | 0 | 0 | 1 | 0 | 0 | 0 | 19 | 19 | 16 | 2374 | 2374 | 4 | 3 | 3 | 2 |
| state-tcp | 0 | 0 | 0 | 0 | 0 | 0 | 26 | 26 | 30 | 5286 | 5286 | 4 | 4 | 3 | 3 |
| workflow-dag | 529 | 516 | 278 | 114 | 108 | 29 | 798 | 796 | 434 | 307223 | 307238 | 22 | 185 | 8 | 9 |
| arqlet-pipeline | 22 | 22 | 5 | 1 | 1 | 0 | 76 | 76 | 56 | 20110 | 20110 | 7 | 7 | 4 | 4 |
| org-chart | 47 | 41 | 23 | 10 | 4 | 1 | 335 | 335 | 148 | 88170 | 88146 | 15 | 15 | 6 | 7 |
| uml-class | 6 | 6 | 2 | 3 | 3 | 0 | 49 | 49 | 38 | 13873 | 13873 | 7 | 6 | 3 | 3 |
| er-diagram | 0 | 0 | 1 | 0 | 0 | 0 | 23 | 23 | 14 | 3084 | 3084 | 4 | 4 | 3 | 3 |
| bpmn-pools | 12 | 12 | 4 | 2 | 2 | 1 | 59 | 59 | 32 | 14449 | 14449 | 5 | 6 | 3 | 3 |
| network-vlan | 23 | 23 | 28 | 0 | 0 | 2 | 106 | 106 | 94 | 31332 | 31332 | 7 | 7 | 4 | 4 |
| petri-net | 32 | 32 | 58 | 0 | 0 | 0 | 84 | 84 | 66 | 24174 | 24174 | 6 | 6 | 3 | 3 |
| layerweave-code | 94 | 84 | 93 | 13 | 3 | 7 | 676 | 676 | 664 | 498778 | 498778 | 59 | 72 | 39 | 35 |
| synthetic-2k | 2191 | 2181 | 2168 | 146 | 146 | 145 | 1230 | 1230 | 1158 | 550259 | 549531 | 70 | 480 | 28 | 28 |
| total | 3186 | 3145 | 2786 | 333 | 309 | 198 | 3895 | 3893 | 3108 | 1683531 | 1682794 | 238 | 833 | 120 | 117 |

Lines through nodes: 0 and geometry issues 0 on every view, both arms. Valid geometry, every edge from its source to its target (test). Shared-endpoint crossings 333 to 309, crossings 3186 to 3145, bends 3895 to 3893 (workflow-dag -2), length 1,683,531 to 1,682,794. No view is worse in crossings, shared-endpoint crossings or bends; workflow-dag's length is 15 units longer (of 307,223). Against elk-rs the option closes 41 of the 400 crossings that separate the default from elk-rs (3186 against 2786) and 24 of the 135 shared-endpoint crossings.

Away pairs on the 13 local views, the classifier: 41 to 32 (same-side pairs 19 to 19).

## Time

Import: 238 ms for the 15 views without, 833 ms with the option (minimum of three runs, loaded machine). The cost is in two views: workflow-dag 22 to 185 ms, synthetic-2k 70 to 480 ms; the other views are 0 to 13 ms more (deployment-cluster 11 to 20, layerweave-code 59 to 72). Refine: 120 against 117 ms; refine changes nothing on these views and keeps the routes of the import. The first version (without the node filter of the verification drawing) took 1.2 s on synthetic-2k, so the cost depends on how the verification is built; it is not tuned further.

## Gates

- Default fingerprints unchanged: `fingerprint_compare.py fingerprints-20261221-default-0.20.0-border-order.jsonl` against a release `bench` run (threads 1 and 4): 14 identical, layerweave-code "input changed" (the drifted local input, as before).
- `cargo fmt --all -- --check`, `cargo check --workspace --locked`, `cargo test --workspace --profile fast`, the new tests in debug as well (`uncross_tracks::`): see the commit message of the last commit for the run.

## Is it good enough for the default?

On the order of `DEFAULT_OBJECTIVES` it is better or equal on every view (fewer crossings on 5 of 15, no view worse, bends -2, 0 hits), so by the rule "crossings before bends" nothing speaks against it. Against it: the gain is small (41 crossings of 3186, 1.3 %; 24 of 333 shared-endpoint crossings, 7 %), the import takes 0.16 to 0.41 s longer on the two largest views (a loaded machine; the other views are within 13 ms), and 32 of the 41 away pairs stay. The decision is the owner's; the default was not changed.

## Not done

- A better order of the tracks inside the realization (the choice of the order of the bends in `joint.rs`, which would also give the groups of three or more routes), and the side of a back edge: no oracle exists for either; the exchange here is a repair of the result.
- elk-rs was not run again (numbers copied); `tools/platform-parity.mjs` on other platforms.
