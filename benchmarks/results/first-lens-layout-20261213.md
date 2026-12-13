# First lens layout: profile and one pure speedup (ADR 0049), 2026-12-13

Case: `scopes_memory ops 6 lens` (synthetic, seed 586, 176,000 nodes), the 3,000-member subtree, phase `firstScene` (the `scene` op after
`openScope` with `layout: "defer"`). Apple M3, 8 cores, macOS 27.2, rustc 1.99.0, release (thin LTO), revision `a4ac6742` plus the change below.
The machine was shared with other agents (1-minute load 3.2 to 8.7 during the runs, see the lines), so instructions retired are the figure to read.

## Profile (macOS `sample`, 1 ms, one run of `ops 1 lens`, main thread; inclusive samples)

`firstScene` is 97% layout (`lay_out_pending`, 3,625 of 3,735 samples); the scene and serialization are about 3%. Options: engine defaults of the
scope (single pass, no refinement in this op; layout runs on the one calling thread).

| Share of layout | Phase | Samples |
|--:|---|--:|
| 59% | constructive abstract realization (`completion::run_impl`) | 2,141 |
|  | of it: `realize_plan` (joint `assign` 436, `chains::endpoint_bound` 284, continuity `assign` 172, `construction` 133, joint `reserve` 121) | 1,541 |
|  | of it: `growth::widen_planned` 398, `planning` 318 | |
| 27% | `reroute` (`routing::best_route`, rail sort 530+, `crosses_points` 334, `shares_probe` 292) | 973 |
| 16% | `place` (inside `compute_once` 136, plus its own call 452 under `reroute`/other callers) | 588 to 892 |
| 5% | `border_alignment::align_borders` (string keys, `neighbour`, `lane_at`) | 175 |

Samples overlap (inclusive). The largest single item with a contained fix was `endpoint_bound`: a linear `find` over all probe bends
with string comparison for every endpoint of every adjacent lane pair (`_platform_memcmp` was the top symbol of the whole run, 997 samples).

## Change

`crates/layout/src/constructive/abstract_realization/chains.rs`: `select` builds one `HashMap<(&str, section), bounds>` of the probe's bends
(first bend wins, as `find` did) and `endpoint_bound` looks up in it. No change of behaviour.

## Before and after (n = 5, interleaved, whole `ops 1 lens` run; `/usr/bin/time -l` instructions retired, `firstScene` ms of the 3,000-member case)

| run | base ins | new ins | base firstScene ms | new firstScene ms | load (1 min) base / new |
|--:|--:|--:|--:|--:|--|
| 1 | 141.40 G | 131.70 G | 6113 | 5726 | 7.4 / 6.4 |
| 2 | 141.37 G | 131.70 G | 6078 | 5724 | 5.7 / 5.1 |
| 3 | 141.38 G | 131.66 G | 6103 | 5706 | 4.6 / 4.2 |
| 4 | 141.39 G | 131.64 G | 6071 | 5705 | 3.9 / 3.7 |
| 5 | 141.33 G | 131.71 G | 6134 | 5794 | 3.5 / 3.2 |

Instructions: -6.9% of the whole run (about 9.7 G; the run holds the 3,000, 500 and 91-member cases). `firstScene`: median 6103 to 5724 ms (-6.2%).

A second candidate (partial selection of the 48 best rails in `best_route`, replacing a full sort) was built and measured with the same method:
no gain (131.80 G against 131.70 G), so it was reverted.

## Checks

Platform parity (`node tools/platform-parity.mjs`, release layout-command and WASM `--features query`): 105 of 105 identical (a first run timed out in one overview request at load 28; the rerun at load 1.5 passed).
Tests: `nice cargo test --workspace --profile fast --locked`: 75 result lines, 2,383 passed, 0 FAILED. fmt and `cargo check --workspace --locked` clean.

Default fingerprints: `fingerprint_compare.py` against `fingerprints-20261212-default-0.16.0.jsonl` (release `bench`, `--limit 100 --reps 1 --threads 1,4`):
identical 14, layerweave-code not run.

## Ranked plan for the rest (6 s is about 5.7 s now)

1. `best_route` (routing, 27% of layout): it rebuilds all obstacles and two rail lists (sort of all rects' tracks) for every edge in every pass: O(edges x nodes).
   Cache the per-pass obstacle outlines and sorted boundaries (only exclusions and own clearance differ per edge); `crosses_points` and `shares_probe` can use a spatial index.
2. `joint::assign` / `reserve_once` / `continuity::assign` (about 700 samples): string keyed `BTreeMap`s; intern edge and area ids to indices once per plan.
3. `growth::widen_planned` and `planning::Session::build` (about 700): look for work repeated per round (the realization runs several rounds on a growing plan).
4. `border_alignment` `neighbour`/`lane_at`: `String` allocations per call (`others`, `(String, String)` keys), 5%.
5. `place` (16%): `placement_geometry::Memo::plan` and `place` closures; not looked at in detail.
Structural: the first lens lays out a scope no earlier layout of its members exists for; reuse is only possible across `expandScope` (not part of firstScene).
