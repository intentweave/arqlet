# Layout slow paths of milestone 0.15, second round (#461, #315): pure speedups (2026-12-09)

Scope: the profile after round 1 ([layout-slow-paths-20261209.md](layout-slow-paths-20261209.md)) was flat; this round takes
`hierarchical_sweep_margin`, the string-keyed scans of the ordering setup and of `main_span`, and the `channel` pair loop.
Output is byte-identical to the base for every input measured; no option was added. Raw rows:
[layout-slow-paths-2-20261209.jsonl](layout-slow-paths-2-20261209.jsonl).

## Machine, load, build

Apple M3 (8 cores), macOS 26, rustc 1.99.0, `cargo build --release` (thin LTO), `layout-command` of the base `eb51cf1` (main)
and of branch `layout-slow-paths-2` (commits `3d9f21b`, `3351a0e`, `2c97d54`). The machine was **shared and very heavily loaded**
while measuring (1-minute load 12 to 160, other agents building and testing), so wall and user times are inflated by up to
2 to 3 times and differ between identical runs. The table therefore gives **instructions retired** and **cycles elapsed**
(`/usr/bin/time -l`, Apple silicon counters) next to user CPU: instruction counts do not depend on the load, cycles and
seconds do (memory-bound code suffers most). Runs alternate base and new. Treat every time as indicative; the instruction
counts are the reliable column. (A first timing of the new build was taken with a binary built with the `benchmark-timings`
feature switched on by building `bench` in the same cargo invocation; it ran 1.5 to 2 times slower and was discarded. The
figures below are from a `layout-command` built alone.)

Inputs: the `open1` view of `synthetic:N` (as in round 1): `dense_view export synthetic:N VIEW.json '{"levelOfDetail":{"depth":1}}' 10000`,
laid out as `{"op":"import","graph":VIEW,"limit":10000}` (no timings; the answer hash is compared). Views stay outside the
repository.

## Profile before (`sample`, 1 ms, base `layout-command`)

50k view (1,296 boxes, 10,069 routes), inclusive shares of the samples in the window.

Placement window (first 11.5 s of the run): `hierarchical_sweep_margin` 57.9 % (`Model::crossings` 22.5 %, `Model::sweep`
22.0 % of which `Model::place` 9.4 %), `layered_plan::transpose` 16.4 %. `memcmp` 9.5 %
(self time of `hierarchical_sweep_margin` 438 samples: the chain scans of `ports_of`, see below; `placement_order::compute`
201; the `places` closure of `place` 195).

Routing window (40 s from second 18; 30,000 samples): `realize_plan` 47.6 % (`build_with` 23.0 % with `channel` 13.2 %;
`widen_planned` 19.5 %; `joint::assign` 17.7 %; `continuity::assign` 10.3 %; `reroute` 10.0 %; `chains::assign` 9.8 %);
`Geometry::rect` 7.1 % and `Geometry::main_span` 6.1 % (callers: `widen_planned`, `realize_plan`, `coordination::Context::main_span`);
`memcmp` 18.6 % in all (`Geometry::rect` 1,456 samples, `realize_plan` 881, `Context::domain` 529, `continuity::assign` 377,
`channel_tracks_by_edges` 233). `constructive::dependent_order` 0.5 % (137 samples).

## What changed (all byte-identical)

1. **`hierarchy_order::hierarchical_sweep_margin`** (commit `3d9f21b`).
   - The crossings were counted for every rank pair of every area after every sweep (`Model::crossings`), though a sweep changes
     few ranks and `restore` and the run starts set ranks back to what they were. A count is kept per rank pair and invalidated
     only by a change of a rank it reads: its two ranks, and, when the area is a container, the pairs of its parent that its
     element stands in (a container's border ranks and side nodes are read there). `set_rank` records a change only when the
     order differs. The count is the sum of integers, so the cache cannot change it.
   - `ports_of` (and the `regionPorts` setup) scanned all chains of an area for each border edge (O(border edges x chains)):
     `chain_neighbour` finds the same chain with two key lookups (the smaller key of the two directions, as the ordered scan took
     the first). `ports_of` asked per container whether the parent's ranks hold it by scanning them, and `model_of` found each
     container's parent by scanning all plans: a set per parent and one map from element to the first area holding it.
2. **String-keyed lookups** (commit `3351a0e`): `Geometry::main_span` looked the plan, the area's box and the dummy of every
   element of two ranks up through `Geometry::rect` (three to four string-keyed map lookups per element). It now looks the plan and the
   origin up once per call (`rect_in`); `rect` keeps its behaviour and its errors. This is the hottest string-keyed site that
   stays inside one function; the others are listed under "What remains".
3. **`abstract_routing::channel` pair loop** (commit `2c97d54`): the pair loop is O(k^2) in the channel's assignments. A pair
   has a dependency only if a point (`from` or `to`) of one lies strictly inside the lane range of the other. For 64 or more
   assignments the candidate pairs are found from the points sorted by lane (the slice of points inside each range, plus the
   reverse lists), sorted per assignment so that the dependency list keeps the order of the pair loop, and the crossing pairs are
   counted by sorting with a Fenwick tree (all pairs minus the ones whose `from`s and `to`s compare alike). On the 20k view the
   channels of 50 or more assignments (63 channels) hold 23.7 M pairs of which 1.33 M (5.6 %) are candidates and 0.90 M
   dependencies. A channel whose candidate lists would reach half the pairs, or 16 Mi entries (64 MiB), takes the pair loop,
   so the worst case stays the old cost. Counts are in `u64` (32-bit `usize` in WASM).
4. **`dependent_order` (#315)**: not changed. It is 0.5 % of the dense 50k routing profile, and on the bounded hierarchical view
   of `slow_paths_gen.py` (80k nodes, limit 1000) the whole import takes 3.07 s of which construction (where it runs) 0.22 s.
   The rows-and-swap-matrix version of an earlier round is already tested against a reference
   (`reference_dependent_order`). The reported superlinear growth of #310/#315 did not reproduce here (see round 1).

Tests (in-file, run in debug): `the_cached_crossings_equal_the_count_from_nothing` (300 random nested models with containers,
border nodes, parallel sections, ties, empty ranks; 40 random rank changes, sweeps and no-op sets each; the cached count is
checked against a count from nothing after every step, and in every in-crate test that runs the sweep by an assertion in
`crossings`), `the_chain_neighbour_lookup_equals_the_scan_of_all_chains` (2,000 random chain maps with both directions of a
pair, equal ends and empty dummies), `main_span_equals_the_span_by_single_rects` (500 random geometries with missing boxes,
NaN and infinite dummies, both axes), `the_candidate_sweep_equals_the_pair_loop` (400 random channels of 0 to 300 assignments
with 2 to 400 lanes, so with many ties, with the sweep forced where it declines; at least 50 swept and 50 declined).

## Before and after (identical answer hash in every row)

Instructions retired (G = 10^9), cycles (G) and user CPU (s), base against new, two to three alternating runs per size
(`layout-slow-paths-2-20261209.jsonl` has every run):

| view | boxes | routes | instructions base | instructions new | change | cycles base / new (min of runs) | user s base / new (min of runs) |
|---|---|---|---|---|---|---|---|
| synthetic:10000 | 258 | 1,206 | 4.66, 4.65 | 4.68, 4.64 | 0 % | 1.67 / 1.64 | 0.61 / 0.60 |
| synthetic:20000 | 516 | 3,222 | 23.89, 23.82 | 23.24, 23.16 | -2.7 % | 8.82 / 8.78 | 3.33 / 3.35 (2.03 / 2.01 in a quieter pair) |
| synthetic:50000 | 1,296 | 10,069 | 187.8, 187.2 | 175.2, 175.4 | -6.6 % | 56.0 / 52.0 | 17.8 / 15.3 |
| synthetic:100000 | 2,592 | 21,902 | 461.8, 462.8, 468.6 | 383.0, 382.4, 394.2 | -17.5 % | 188.6 / 154.5 | 62.6 / 47.9 |

Reading: the gain grows with the size, as the removed work does (the pair loop and the quadratic setup), but it is **modest and
not a change of exponent**: at 50k the instruction count falls by 6.6 %, at 100k by 17.5 %; time falls by more (14 % at 50k, 23 % at
100k in the quietest pairs) because the removed work was memory-bound, but the cycle counts of identical runs differ by 10 to 25 %
under this load, so the time column is indicative only. Round 1 measured -17 % and -31 % at the same sizes; the two rounds are
not additive on one baseline (different load). Peak memory at 100k: `peak memory footprint` 4.06 GB new against 3.66 GB base in
the one pair that has it (maximum RSS is not comparable on this machine: it fell and rose with memory compression, 1.6 to 5.2 GB
for the same build). The sweep's lists are bounded to 64 MiB, so the difference is not explained by them; not isolated.

## Profile after (new build, 50k, whole run, 12,000 samples)

`hierarchical_sweep_margin` 14.5 % (`Model::crossings` 7.2 %, `Model::sweep` 4.4 %), `channel` 4.2 %, `Geometry::main_span` 3.4 %
with `rect_in` 4.5 %, `joint::assign` 17.0 %, `widen_planned` 11.6 %, `places` (placement geometry, `align_lanes`/`align_banded`
4.9 %) 11.2 %, `continuity::assign` 6.4 %, `reroute` 8.4 %, `memcmp` 18.6 % (spread: `rect_in` 218 samples, `places` 154,
`widen_planned` 124, `realize_plan` 107, `Context::domain` 101 + 43, `continuity::assign` 89, `joint::reserve_once` 87 + 49).

## Fingerprints

- Default file `fingerprints-20261207-default-0.14.0.jsonl` (15 views, threads 1 and 4, `--release` bench build of the final
  tree, `--reps 1`): **identical 15 of 15** (`fingerprint_compare.py`; layerweave-code from a copy of the local dataset: input
  matches, 2679/7489).
- Option files, base build against the new build on the same options and datasets (`bench --import-options`):
  `{"loopSpace":false}`, `{"sharedBorderRanks":false,"alignStacked":false}`, `{"channelsByDemand":false}`: **identical 15 of 15
  each**. Each option set changes the geometry against the default (1, 4 and 12 of 15 views), so the options were in force.
  `singlePassAuto: false` is not runnable in either build (see round 1).

## Checks

`cargo fmt --all -- --check`, `cargo check --workspace --locked`, `cargo test --workspace --profile fast --locked` (1,915 tests, 0
failed; includes the property tests of #385 and #423), the new tests in debug (above), `node --test packages/node/*.test.mjs`
against `packages/node/build.mjs --profile fast --features query` (34 passed, 6 skipped). **Not run:** `tests/e2e/*.test.mjs`
(`@electric-sql/pglite` is not installed in the worktree, all six files fail at import).

## What remains

- **`joint::assign`/`reserve_once` (17 %), `widen_planned` (11.6 %), `continuity::assign` (6.4 %), `Context::domain`** carry most of
  the remaining `memcmp`: they key by `(String, String, usize)` (`bends` in `continuity::assign` is a `BTreeMap` with three
  cloned strings per section; its keys can be an index per plan edge and section, with the care that two sections of one edge
  may share an area and a channel, the later wins), by area name and element id (`Geometry::rect` for `lane_domain`,
  `end` in `widen_planned` twice per element), and `shift_element` (three lookups per shifted element). An interned id per area
  and element, built once per `realize_plan`, would cut them; it touches `Geometry`, `Context`, `Drawing` and `Trial`, so it was
  not done in this round.
- **`places` in `place` (11.2 %)** (`placement_geometry::Memo::plan`, `align_lanes`, `align_banded`): string-keyed too; not looked at.
- **Crossing-driven ordering**: five runs of up to 16 sweeps remain; fewer sweeps changes the output (option and quality gates).
  `Model::place` of the sweep recomputes the sub-place of a container at every call; a cache by container would need the same
  invalidation as the crossing count (not done).
- The channel sweep keeps the pair loop below 64 assignments and for dense channels (candidates at least half of the pairs).
- The optional boundary-edge aggregation of #315 and the exact #310 scenario (`continuity::assign`) are still not done; PGlite e2e not run.
