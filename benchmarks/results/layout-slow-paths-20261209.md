# Layout slow paths of milestone 0.15 (#461, #315, #310): first round, pure speedups (2026-12-09)

Scope: the quadratic channel pair loop (#461, #315) and the crossing-driven ordering (#461). Output is byte-identical to
the base for every input measured; no option was added. Raw rows: [layout-slow-paths-20261209.jsonl](layout-slow-paths-20261209.jsonl).

## Machine, load, build

Apple M3 (8 cores), macOS 26, **shared and heavily loaded** (1-minute load 6 to 48 while measuring; other agents were building
and testing), rustc 1.99.0, `cargo build --release` (thin LTO), `layout-command` of the base `a510c61` and of the same tree with the
changes below (commit `1d6bdfe` on branch `layout-slow-paths`, PR #506). The layout is single-threaded. Times are **user CPU seconds** of one process (`/usr/bin/time`); load inflates
them by up to 2 to 3 times (the same base run took 16 s, 27 s and 42 s at 50k), so the table gives the minimum of three runs
(runs alternate base and new) and, for the largest view, two pairs of runs started at the same moment (the same load for both).
Treat every figure as indicative.

Inputs: the `open1` view of `synthetic:N` (the generator of `patch_stream.rs`, depth 1), exported with
`dense_view export synthetic:N VIEW.json '{"levelOfDetail":{"depth":1}}' 10000` and laid out as `op: import` (limit 10000,
no timings, so the answer is comparable by hash). Views stay outside the repository.

## Profile before (where the time goes)

`sample` (1 ms) of the base `layout-command` on the 100k view (2,592 boxes, 21,902 routes), inclusive shares of the 150 s window
(`agg.py`-style aggregation of the call graph; the window covered placement and most of routing):

| share | where |
|---|---|
| 28.3 % | `abstract_routing::build_with` (the plan), of which `channel` 26.3 % (25.3 % self): the all-pairs loop over a channel's assignments, O(k^2) |
| 14.3 % | `place`: `placement_order::compute` 9.1 %, of which `layered_plan::transpose` 7.5 % |
| 10.1 % | `hierarchy_order::hierarchical_sweep_margin` (`Model::crossings` 4.4 %, `sweep` 2.8 %) |
| 10.2 % | `joint::assign` (`reserve_once` 6.8 %, `demand` 3.4 %) |
| 9.1 % | `growth::widen_planned` |
| 8.4 % | `continuity::assign` |
| 14.8 % | `memcmp` (self): string-keyed map lookups in `Geometry::rect` (6.5 %), `main_span` (5.7 %), `continuity::assign`, `realize_plan` |

At 50k (10,069 routes) the first 33 s of the base run (placement) were `layered_plan::transpose` 52 % (self) and
`hierarchical_sweep_margin` 35 %: `transpose` evaluated every adjacent pair with du x dv comparisons against both neighbouring
ranks, every pass, on every rank. In this graph family `dependent_order` (#315) does not appear in the profile
(channels of at most a few thousand changes); `continuity::assign` and `joint::reserve_once`, already indexed by #311, are
8 % and 7 % and grow with the routes, not with their square.

## What changed (all byte-identical)

1. `abstract_routing::channel`: lanes are ranked once per channel (`u32`), the pair loop compares integers with the closed ranges
   precomputed, and the dependency graph is built in two flat arrays (compressed offsets) instead of a `Vec<Vec<_>>` per node.
   The topological order uses a binary heap and a flag array in place of two `BTreeSet`s (same order: lowest ready index first,
   lowest remaining index on a cycle). The pair loop itself is still O(k^2): the dependency list is the output.
2. `layered_plan::transpose`: the crossings of a pair against a neighbouring rank are counted with the neighbour positions
   sorted once and searched (O((du + dv) log dv) instead of du x dv; pairs with du x dv up to 32 are counted directly), both
   directions from one pass; and a rank is not scanned again until it or a neighbouring rank has swapped (a rank without swap in
   its last scan and with unchanged neighbours would swap nothing, so the passes and the result are those of scanning all).
3. `hierarchy_order::weighted_inversions`: unstable sorts (equal places fall in one group, so the order within it does not change
   the count).

Tests (in-file, run in debug): `the_channel_of_ranked_lanes_equals_the_lane_by_lane_reference` (300 random channels with ties and
cycles against a copy of the old code) and `transpose_equals_the_pair_by_pair_reference` (200 random layered structures with
frozen ranks and groups against a copy of the old code).

## Before and after (user CPU seconds, minimum; identical answer hash in every row)

| view | boxes | routes | base | new | change |
|---|---|---|---|---|---|
| synthetic:4000 | 102 | 305 | 0.08 | 0.07 | within noise |
| synthetic:10000 | 258 | 1,206 | 0.80 | 0.77 | -4 % |
| synthetic:20000 | 516 | 3,222 | 4.76 | 4.26 | -11 % |
| synthetic:50000 | 1,296 | 10,069 | 16.2 | 13.5 | -17 % (loaded runs: 27 and 42 s base, 21 s new) |
| synthetic:100000 | 2,592 | 21,902 | 145.7 / 102.7 | 101.2 / 70.9 | -31 % (two pairs run at the same time) |

Reading: the gain grows with the size (the removed work is the quadratic part), but it is **not a change of exponent**. The
dense 21,902-route view is still about 1.8 powers of R: after the channel and `transpose` fixes the profile is flat (placement
`hierarchical_sweep_margin` with its crossing counts, `place`, the string-keyed geometry lookups, `joint` and `growth`), none of
them above 10 to 15 %. Sampling of the new build (80 s window, placement phase only): `hierarchical_sweep_margin` 57 % of the
window (`Model::crossings` 28 %, `sweep` 15 %), `transpose` 17 %.

The hierarchical bounded first view of #310 / #315 (containers of ten, 1.3 edges per node, uniform random endpoints,
`benchmarks/slow_paths_gen.py`, limit 1000, `scene: false`) did **not reproduce** the reported superlinear growth: the view
keeps about 2,600 boxes and 1,000 edges and the whole import takes 2.0 s at 20k, 2.2 s at 40k, 9.5 s wall at 80k (user CPU base
2.0 / 2.3 s at 20k / 40k, new 2.0 / 2.1 s). The reported view (25k routes at 160k sources) has far more edges entering it; the
generator of the report is not in the repository, so #310's `continuity::assign` case is not measured here.

## Fingerprints

- Default file `fingerprints-20261207-default-0.14.0.jsonl` (15 views, threads 1 and 4, `--release` bench build of this tree):
  **identical 15 of 15** (layerweave-code regenerated state: the dataset copied from the main checkout matched 2679/7489).
- Option files, base build against this tree on the same options and datasets (`fingerprint_compare.py`): `loopSpace: false`,
  `sharedBorderRanks: false, alignStacked: false`, `channelsByDemand: false`: **identical 15 of 15 each**. Against the stored files
  (engine 0.5.0) both give "metadata only" except `layerweave-code` (input changed, stale dataset in those files) and
  `state-order` in the channels-by-demand file (geometry changed; the same in the base build, so not from this change).
  `singlePassAuto: false` is not runnable any more in either build ("Abstract routing requires unflattened hierarchical
  placement ..."); `fingerprints-20261108-single-pass-default.jsonl` keys its datasets by path and cannot be compared by the tool.

## What remains

- `abstract_routing::channel` is still O(k^2) in the assignments of one channel (the dependency list is stored); a sweep over
  sorted ranges would avoid the pair loop but changes the representation (a `Channel` field), so it needs its own change.
- `constructive::dependent_order` (#315): the n x n swap matrix and the sifting rounds are untouched (not in this profile).
- Crossing-driven ordering (`hierarchical_sweep_margin`: five runs of up to 16 sweeps, a full crossing count after each) is now
  the largest single phase of dense views; fewer sweeps or an incremental count change the output and need an option with
  quality gates (not done).
- String-keyed lookups (`Geometry::rect`, `main_span`, `bends` keyed by cloned strings in `continuity::assign`) take about
  15 % in `memcmp`; interning the area and element ids once would cut them (byte-identical, wide change).
- The optional boundary-edge aggregation of #315 and the exact #310 scenario are not done.
