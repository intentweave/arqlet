# uncrossTracks: import cost, second step (#1048)

Machine: Apple M3, macOS (Darwin 27.2.0), rustc 1.99.0, release build. "Before" is revision bcee0a35 (PR #1093); "after" is that revision plus this change. Measured with `crates/runtime/examples/uncross_tracks_cost.rs` (import through `dispatch`, limit 100, `uncrossTracks` off and on, median of 3 after a warm-up, threads 1 and 4). Load: 1-minute load 45 to 176 during the runs (raw rows in `uncross-tracks-cost-1048b-20261222.jsonl`), so the millisecond figures are noise; the instruction counts (`proc_pid_rusage`, whole request) do not depend on the load and are the figure to read. The target of the owner (on at most 1.2 times off, on every view) is met on 13 of 15 views at thread 1; it is NOT met on workflow-dag (1.80) and synthetic-2k (1.48).

## Change (pure speedup)

In `crates/layout/src/track_uncross.rs`: the walk over candidates keeps one buffer per route (no clone per candidate); the pair's own crossings skip parallel segments of the orthogonal routes; the count of the others' crossings per candidate segment is cached by the exchanges at the segment and its two neighbours (cheap hasher) and stops as soon as it reaches the old total (only totals below it are used); the segments of the other routes are held per orientation (horizontal sorted by `y`, vertical by `x`), so an axis-parallel segment searches only the perpendicular ones in a range; the near routes of a checked candidate are found with the segment boxes built once. In `crates/scene/src/metrics.rs`: `route_conflicts_replaced` gives the conflicts of two routes before and after replacing their points with one validation, one set of node rectangles and one set of route data (`route_conflicts_of` is unchanged in behaviour).

## Identity

The hash is the FNV-1a of the serialized snapshot of the import answer, per arm. Before and after are equal on all 15 views at threads 1 and 4, off and on (30 of 30 rows; `hashEqual` in the jsonl); they also equal the hashes of `uncross-tracks-cost-1048-20261222.md`. The default path (release `bench`, limit 100, threads 1 and 4, `threadsIdentical`) against `fingerprints-20261221-default-0.20.0-border-order.jsonl`: 14 views "metadata only" (geometry fingerprint equal), layerweave-code "input changed" (local drift).

## Cost (import, thread 1; instructions in millions)

| view | off | on before | ratio before | on after | ratio after | hash on (before = after) |
|---|---|---|---|---|---|---|
| cloud-architecture | 60 | 71 | 1.13 | 67 | 1.11 | 72baf94112a9f70f |
| activity-order | 42 | 50 | 1.13 | 47 | 1.12 | c6c7cb73965a1b8a |
| deployment-cluster | 93 | 121 | 1.31 | 107 | 1.16 | 03cfc91c41e1764e |
| state-order | 9 | 9 | 0.96 | 9 | 1.03 | 16f8f4720d497ce7 |
| state-tcp | 13 | 12 | 0.96 | 13 | 1.00 | 830e2f762f70cfff |
| workflow-dag | 251 | 609 | 2.41 | 451 | 1.80 | 46306cd81ef2a027 |
| arqlet-pipeline | 41 | 39 | 0.98 | 40 | 0.96 | ac8766b3ea088f7a |
| org-chart | 133 | 138 | 1.02 | 138 | 1.04 | 1fd75fee443b31c4 |
| uml-class | 41 | 40 | 0.98 | 41 | 1.00 | a751b720b4b71794 |
| er-diagram | 15 | 15 | 0.99 | 15 | 1.00 | 1ccdd155cf36ad28 |
| bpmn-pools | 29 | 31 | 1.12 | 30 | 1.04 | 35a92165e646cec5 |
| network-vlan | 45 | 44 | 0.99 | 44 | 0.98 | e54f8f4842747e25 |
| petri-net | 40 | 38 | 0.97 | 38 | 0.95 | d06addbc2f1308e6 |
| layerweave-code | 691 | 726 | 1.07 | 710 | 1.03 | 6d4fdf9893d4c4f6 |
| synthetic-2k | 841 | 1570 | 1.85 | 1247 | 1.48 | 5a6c0eaffe1bb3ad |

Ratios of the "before" column differ slightly from the earlier file because the machine measured them again (the instruction counter varies by a few percent with the load).

## What remains (workflow-dag 1.80, synthetic-2k 1.48)

Profile (`sample`, synthetic-2k, share of the samples inside `uncross_tracks`): about 45 percent screening candidates (`cross` 14 percent, the screening closure 12, the pair's crossings 5, the enumeration `walk` 4, collecting candidate routes 6), about 25 to 33 percent the check of the (about one per pair) best candidate (`route_conflicts_replaced`: `touches` and `pair_stats` on the sub-drawing, `validate` and its string comparisons), about 3 percent `route_node_conflicts` after the moves. Counts per import on synthetic-2k: 122 pairs improved, 46,954 candidates walked, 16,285 reach the others' count (20,833 segment counts computed), 388 are found, 151 checks. A further factor of 3 to 4 needs either an incremental conflict check inside the scene metrics (only the segments a candidate changes against an index of the others, which changes the metric code path and must keep its results) or a cap on the walk per pair (a smaller `BUDGET`), which changes the output and was not built.
