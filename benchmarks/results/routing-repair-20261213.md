# First lens layout: the repair grid search (follow-up of best-route-cache-20261213.md), 2026-12-13

Case: `scopes_memory ops 1 lens` (synthetic, seed 586, 176,000 nodes), the 3,000-member subtree. Apple M3, 8 cores, macOS 27.2, rustc 1.99.0, release (thin LTO).
Base: `origin/main` at `2f6e3bc5` (PR #677 merged). The machine was shared with other agents (1-minute load 5 to 29 during the runs), so instructions retired are the figure to read.

## Finding: the repair step is about 1% of the run, not the main rest of `reroute`

macOS `sample` (40 s, whole `ops 1 lens` run on the base, 13,859 main-thread samples at 1 ms; the machine was at load about 20, so read shares, not milliseconds):

| inclusive samples | item |
|--:|---|
| 7,472 | `lay_out_pending` of the first views (all three cases) |
| 4,378 | `reroute` |
| 2,900 | of it `improve_pass` (two `improve_until_counted_with_fixed` calls: 1,482 and 1,433): `best_route` self 546 + 417 `crosses_points` + sorts and rails about 290 |
| 170 | of it `repair_raw` (the repair grid search) = 1.2% of the run, 131 of them in `FreeSteps::free` |
| 603 | `labels::decorate` |
| 463 | `finish_routes` (`ports::boundaries` 247) |

The "229 of 255 samples" of the earlier note was the share of the *second* `improve_until_counted_with_fixed` call that is the repair step, not of the run.

Counters (a temporary instrumented build, not committed) for the 3,000-member case: `grid_route` is called for 21 routes in the whole run; one route in the 3,000 case runs
23,099 pops and 25,498 `FreeSteps::free` calls. Per call, `BoxIndex::any_near` looked at about 140 candidate boxes (3,581,286 in 25,498 calls) and about 0.05 of one (1,348) was not apart from the query:
the index had a fixed 48 x 48 cells over the extent of 2,991 obstacles, so a cell held about 140 boxes.

## Change (`crates/routing/src/lib.rs`, pure speedup, output byte-identical)

`BoxIndex` (the obstacle index of `FreeSteps`, used by the repair search only): the cells along the longer side are `clamp(ceil(3 * sqrt(boxes)), 48, 192)` instead of 48. For up to 256 boxes nothing changes
(3 * 16 = 48), so the small views (the incremental reroutes) build the same index as before. Every box that meets the query is still tested exactly (`!apart` then `hits_outline_points`) and the test is pure,
so the answer of `any_near` does not depend on the cell size. Test `route_grid_tests::the_box_index_finds_every_box_that_meets_a_query_for_any_count`: 1 to 5,000 boxes (clustered, large, one far outlier),
200 queries each, the boxes `any_near` visits against all boxes that are not apart from the query.

Tried and not kept (no measurable gain): visiting a box once per query (the first cell both cover; instructions 122.30 G against 122.28 G, noise), and merging the corridor middles into the sorted rail values instead of a second sort
(-0.07% against the cell change alone).

## Before and after (n = 5, interleaved, whole `ops 1 lens` run; `/usr/bin/time -l` instructions retired)

| run | base ins | new ins | load (1 min) base / new |
|--:|--:|--:|--|
| 1 | 122.28 G | 122.16 G | 12.0 / 11.2 |
| 2 | 122.18 G | 122.08 G | 9.9 / 8.1 |
| 3 | 122.25 G | 122.12 G | 7.6 / 6.7 |
| 4 | 122.27 G | 122.12 G | 6.5 / 5.9 |
| 5 | 122.24 G | 122.11 G | 5.3 / 4.8 |

-0.10% of the whole run (about 0.12 G), the same in all five pairs. This is a real but very small change: the candidate scans were about 0.1% of the run's instructions. Repair is not where the time of the first lens
is; its 170 samples are mostly cache misses of the cell lists. No claim about milliseconds is made (load).

Small incremental reroutes (`improve_subset` on 30 and 300 nodes of #677's follow-up): not re-run. The change builds the same index for up to 256 obstacles, and the L-shaped routes of that case do not reach the repair search
(it runs only for a route that hits a node); for 300 obstacles the grid is 52 cells instead of 48 cells per side.

## Where the rest is (for the next step)

`improve_pass` (2,900 of 4,378 `reroute` samples): `best_route` self time (546, the pair counts through the grid and rail lists), `crosses_points` 417, the rail sorts 236
(`merge_without` of the cached track lists, `dedup`, the corridor sort and `select_nth` over the whole view's tracks, per edge and axis). The occupied-route scan of the rails
(`for route in grid.active_routes()`) did not show as its own item. `labels::decorate` (603) and `finish_routes` (463) are each larger than the whole repair step.

## Checks

- `cargo fmt --all -- --check` clean; `cargo check --workspace --locked` clean.
- `nice cargo test --workspace --profile fast --locked`: 75 result lines, 2,404 passed, 0 FAILED (including the new test; run with the git-ignored `benchmarks/datasets` copied into the worktree).
- Default fingerprints (`fingerprint_compare.py` against `fingerprints-20261212-default-0.16.0.jsonl`; release `bench --features benchmark-timings`, `--limit 100 --reps 1 --threads 1,4`, 14 views): identical 14; layerweave-code not run.
- Platform parity: `node tools/platform-parity.mjs` (release layout-command and WASM `--features query`): 107 of 107 identical.
