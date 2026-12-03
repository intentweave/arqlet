# The second routing of routes in conflict, without the all-pairs and repeated work (#257, option b)

Date: 2026-12-03. Machine: Apple M3, macOS (Darwin 25.0.0), rustc 1.99.0. Base: main 0d230ec; after: branch `reroute-local-257`
(same base plus this change). Release builds, native, threads 1. Load average 8 to 17 during the runs (another agent builds and
tests in parallel; not quiet), so the figures are of a loaded machine: before and after were run alternately, 3 runs at 3000
nodes and 2 at 12 000, the minimum is stated.

## Cause (read from the code, and timed at the stage boundaries)

`reroute_with` (crates/layout/src/lib.rs, the hierarchical branch, called by `compute_counted_inner` for the routes in conflict):

1. the set of routes to route again was found by testing every pair of drawn routes with `shares_segment` (n^2/2 tests: 14 000
   routes at 12 000 nodes), though only 2 to 15 routes move;
2. the port context of the whole graph was built before the branch that needs it (the channel engine only);
3. its result was decorated (`labels::decorate`), then decorated again by the caller before `finish`, then a third time after
   `finish`, which changes nothing the decoration reads for a view of orthogonal edges only;
4. `labels::route_node_conflicts` (part of every decoration) tested every route against every node outline.

Remaining and not changed (named, not hidden): the legacy improvement itself (`improve_pass` in crates/routing: its rails are
global, so it is not provably local), the port resolution of `finish_routes` (a function of graph, boxes and options for the
whole graph, 25 ms at 3000 and about 380 ms at 12 000 under load), and the boundary crossings.

## Change (no output change)

- `PreparedRoutes::sharing_pairs` (crates/routing): the same pairs as testing all of them; segments are sorted by the coordinate of
  their line, only routes with a horizontal segment at the same `y` (or a vertical one at the same `x`, within `EPS`) become
  candidates, and each candidate is judged by `shares_segment` itself. Result set unchanged (it is a `BTreeSet`).
- `PortContext` built only in the channel branch.
- `decorate` is not repeated where it is a function of the same snapshot: not after `reroute_with` (except when every edge is
  straight, where `reroute_with` does not decorate), and not after `finish` when no edge is straight and every edge is orthogonal
  (`finish` then applies no straight segment, improves no route and only adds capability diagnostics that `decorate` lists).
- `route_node_conflicts` tests, per route, only the outlines whose box touches the box of one of its segments (uniform grid), in
  the original order; the exclusion set of an edge is built only when a hit is found.

## Byte identity

Release `bench`, 15 views of `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4 (`--threads 1,4 --reps 1`, limit 100,
`benchmarks/datasets` copied from the main checkout):

    python3 benchmarks/fingerprint_compare.py benchmarks/results/fingerprints-20261202-default-0.13.0.jsonl NEW.jsonl

Result: identical 15 of 15 (including `threadsIdentical`). With `--options '{"loopSpace":false}'` against
`fingerprints-20261115-stacked-default.jsonl` and `--options '{"sharedBorderRanks":false,"alignStacked":false,"loopSpace":false}'`
against `fingerprints-20261114-channels-by-demand-default.jsonl`: metadata only on 14 views (engine version and strategy fields,
as CLAUDE.md says of these files), `layerweave-code` "input changed" (the dataset is regenerated, not the same graph as in
those files). Against a build of the base revision (0d230ec) on the same inputs and options: identical 15 of 15 in both
configurations, including `layerweave-code`. The driver's bends and crossings of import, stable and fixed patch are equal
before and after (tables below).

## Measurement

Driver `crates/runtime/examples/border_contract.rs` (`--features benchmark-timings`), one sample, `BC_PATCH` default (a node and
an edge in a file), `import`: no previous layout; `stable`: `stableOrder`, all nodes placed again; `fixed`: `stableOrder` and
`fixedBlocks`. Command: `border_contract patchtime synthetic N 1`, alternating the two binaries. ms, wall time of
`compute_counted`.

| N | variant | before (runs, min) | after (runs, min) | bends / crossings (both) |
|---|---|---|---|---|
| 3000 (2773 nodes) | import | 991, 1001, 1008 (991) | 983, 984, 994 (983) | 11138 / 29967 |
| 3000 | stable | 1186, 1208, 1211 (1186) | 1072, 1085, 1086 (1072) | 11078 / 29836 |
| 3000 | fixed | 888, 895, 903 (888) | 789, 795, 796 (789) | 11032 / 29836 |
| 12 000 (11 782 nodes) | import | 13 813, 14 065 (13 813) | 12 320, 13 929 (12 320) | 48750 / 463901 |
| 12 000 | stable | 14 467, 14 901 (14 467) | 12 970, 13 467 (12 970) | 48760 / 463904 |
| 12 000 | fixed | 9889, 10 143 (9889) | 9029, 9148 (9029) | 48580 / 463902 |

Stage times of the fixed patch at 3000 nodes (`Instant` at stage boundaries, not kept), before to after: second routing
including its first decoration 175 to 78 ms (the all-pairs test 39 to 1 ms, the port context 20 to 0, the repeated
decoration 25 to 0, the second decoration after `finish` 25 to 0). At 12 000 the all-pairs test and the repeated decorations were
the larger part of what went; the second routing still takes roughly 1 s under load (legacy improvement about 250 ms,
`finish_routes` about 440 ms, one decoration about 270 ms), so the 2.07 s of the evidence file is about halved, not removed.
The import at 3000 nodes is unchanged within noise (991 to 983 ms); at 12 000 it is 10 % faster, but with one pair of runs on a
loaded machine that is an indication, not a result.
