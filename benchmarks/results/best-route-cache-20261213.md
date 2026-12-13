# First lens layout: `best_route` obstacle cache and route grid (plan item 1 of first-lens-layout-20261213.md), 2026-12-13

Case: `scopes_memory ops 1 lens` (synthetic, seed 586, 176,000 nodes), the 3,000-member subtree, phase `firstScene`. Apple M3, 8 cores, macOS 27.2,
rustc 1.99.0, release (thin LTO). Base: branch `first-lens-layout` at `1f87f9bf` (PR #676, not yet merged; this work is based on it).
The machine was shared with other agents (1-minute load 4.8 to 12 during the runs, see the lines), so instructions retired are the figure to read.

## Change (`crates/routing/src/lib.rs`, pure speedup, output byte-identical)

1. `PassObstacles` (commit 3c52d69f): per pass, once, the node outlines (true body and with clearance), their boxes, and the track positions and box
   boundaries of every node sorted per axis. `best_route` removes the endpoints' ancestors, merges its own values (the endpoints, the extras, the occupied
   tracks) into the sorted lists and no longer clones all outlines, sorts all rects' tracks or sorts twice. The 48 nearest rails are selected with
   `select_nth_unstable_by` before the sort: the order is total (the values are distinct after the dedup), so the result is the first 48 of the full sort.
   Equal values by `total_cmp` are the same bits, so a merge gives the sequence a sort gives, and the sequential `dedup_by` sees the same input.
2. `RouteGrid` (commit 8ee50906): the occupied routes (placed, fixed, and in the second pass the ones still to come) lie in a 128 x 128 grid by their
   segment boxes widened by `EPS`; a candidate is tested with the exact `shares_probe`/`crosses_probe` only against the routes that share a cell with one
   of its segments (routes with a segment over more than 1,024 cells are listed for every query). Every route that can qualify is in the list, so every
   count and the early exits of `better_score` give the same result. Routes are replaced in the grid by deactivation and insertion (stale cell entries are skipped).
   Test `route_grid_tests::the_grid_lists_every_route_that_shares_or_crosses`: 300 seeded random routes (axis-parallel and diagonal, offsets of 5e-7 around `EPS`) against
   300 candidates; the counts through the grid equal the counts over all routes.

## Before and after (n = 5, interleaved, whole `ops 1 lens` run; `/usr/bin/time -l` instructions retired; `firstScene` ms of the 3,000-member case)

| run | base ins | new ins | base firstScene ms | new firstScene ms | load (1 min) base / new |
|--:|--:|--:|--:|--:|--|
| 1 | 131.75 G | 122.36 G | 5482 | 5078 | 11.96 / 11.16 |
| 2 | 131.74 G | 122.31 G | 5629 | 5145 | 9.75 / 8.56 |
| 3 | 131.75 G | 122.32 G | 5634 | 5164 | 7.70 / 7.24 |
| 4 | 131.72 G | 122.35 G | 5649 | 5157 | 6.44 / 5.60 |
| 5 | 131.70 G | 122.34 G | 5650 | 5291 | 5.31 / 4.80 |

Instructions: -7.1% of the whole run (about 9.4 G). `firstScene`: median 5634 to 5157 ms (-8.5%).

Steps (single runs, instructions): base 131.64 G; obstacle cache only 130.96 G (-0.5%); with the grid at 64 x 64 cells 124.09 G; at 128 x 128 122.30 G.
The cache alone gains little: after it the rail work is small and the pair tests (`crosses_points`, `shares_probe`) were two thirds of `improve_pass`.

## Profile after (macOS `sample`, one run of `ops 1 lens`, inclusive samples of 4,195)

`improve_pass` 426 to 254 samples (`best_route` self 95 inlined pair tests, `crosses_points` 69, rail work about 36, `RouteGrid::near` 8). The rest of `reroute`
is not `best_route`: `improve_until_counted_with_fixed` spends 229 of its 255 in the repair step (`repair_with_counted`, the grid search), `labels::decorate` 70, `finish_routes` 61.
That repair step is the next item of the routing profile (not touched here).

## Checks

- `cargo fmt --all -- --check` clean; `cargo check --workspace --locked` clean.
- `nice cargo test --workspace --profile fast --locked`: 75 result lines, 2,384 passed, 0 FAILED (the 2,383 of the base plus the new test).
- Default fingerprints (`fingerprint_compare.py` against `fingerprints-20261212-default-0.16.0.jsonl`; release `bench --features benchmark-timings`, `--limit 100 --reps 1 --threads 1,4`, 14 views): identical 14; layerweave-code not run.
- Platform parity (`node tools/platform-parity.mjs`, release layout-command and WASM `--features query`): 105 of 105 identical. As an identity check against the base, the same run with the
  native `layout-command` built from the base `crates/routing/src/lib.rs` (and the WASM of the new code) also gives 105 of 105 identical, so the new code answers byte-for-byte like the base on these requests.

## Follow-up: the grid is sized by the number of routes (review of PR #677)

The first version always allocated 128 x 128 cells. `RouteGrid::new` now takes the number of routes and uses `side = clamp(ceil(3 * sqrt(routes)), 1, 128)`
cells per axis (a small reroute gets a small grid); the counts are the same for any side, so the output does not change.

Incremental case: `improve_subset` on a view of n nodes and about n edges (one L-shaped route each), 3 changed edges, 400 calls per run (a temporary example, not
committed); `/usr/bin/time -l` instructions retired, n = 3 per cell (the three runs differ by under 0.4%), output hash identical in all three builds:

| view | base (`1f87f9bf`) | grid always 128 x 128 (`f65a06af`) | grid sized by routes |
|--|--:|--:|--:|
| 30 nodes | 1.38 G | 1.86 G (+35%) | 1.20 G (-13%) |
| 300 nodes | 8.11 G | 9.98 G (+23%) | 7.71 G (-5%) |

First lens again (`ops 1 lens`, n = 3 interleaved, load 5.1 to 8.6): 122.26 G (128 x 128) against 122.34 G (sized by routes), +0.07%: no loss.

Tests (`route_grid_tests`): routes and candidates far outside the grid's bounds on every side (clamping), routes on one line (zero width), a route over the whole 128 x 128 grid
(the `always` list), and routes taken out and put back changed (deactivate then insert); each compares the counts through the grid with the counts over all routes, for several grid sizes.
Checks after the change: fmt, `cargo check --workspace --locked`, `cargo test -p arqlet-routing --profile fast` (59 passed), default fingerprints identical 14, platform parity 107 of 107 identical (native and WASM, release, `--features query`).
