# Quadratic lookups in the layout pipeline: before and after (2026-12-03)

Follow-up to the factor-ten spike (`factor10-spike-20261203.md`, branch `factor10-spike`). Every fix replaces a linear search
or an all-pairs / all-nodes scan by an index or a sweep and leaves the output byte-identical. Rows:
[`quadratic-hunt-20261203.jsonl`](./quadratic-hunt-20261203.jsonl).

## Setup

- Machine: Apple M3, 8 logical CPUs, 16 GB, macOS (Darwin 25.0.0); Rust 1.99.0.
- Revisions: before = `e8a487e` (origin/main) plus the driver changes of this branch (driver only, same layout code); after =
  `73e2985` (branch `quadratic-hunt`, seven commits). Both built with
  `cargo build -j 4 --release -p arqlet-runtime --example border_contract --features benchmark-timings` (thin LTO, native,
  default `LayoutOptions`).
- Graph: the synthetic package > dir(5) > file(5) > symbol(8) form of the spike (1.5 edges per leaf, seed fixed in the driver);
  requested N 1500/3000/6000/12000/24000 gives 1386/2772/5775/11781/23793 nodes.
- Commands: `border_contract import synthetic N 1` (one JSON line per run; `snapshotHash` is FNV-1a over the snapshot JSON);
  patch: `BC_VARIANTS=fixed border_contract patchtime synthetic 12000 1` (stableOrder + fixedBlocks, a node and an edge in a
  file).
- Load: the machine was shared (another agent built and tested, 1-minute load average 3 to 20, one stretch above 60 during
  the test run, not during a measurement). Before and after runs were interleaved. Every value is the minimum over the runs
  of its row (3 runs for 1.4k to 12k, 2 for the 24k after, 4 for the 24k before, taken per field, so the phases of one row
  can come from different runs). Load range per row is in the jsonl (`loadMin`, `loadMax`). The 24k before value is high in
  part from load (the spike had 48.7 s at 24k under load 3 to 6); compare the exponents, not single cells.
- Byte identity: `snapshotHash` is identical before and after at 1.4k, 2.8k and 5.8k (checked at every fix) and, in the
  final runs, for all five sizes (the analysis asserts it). The 15 views of
  `fingerprints-20261202-default-0.13.0.jsonl` are `identical` at threads 1 and 4 after every fix (`fingerprint_compare.py`);
  the 15 views with `loopSpace: false`, with `sharedBorderRanks: false, alignStacked: false` and with
  `channelsByDemand: false` are `identical` to the base build run on the same machine (not to the old files, which were
  recorded with engine 0.5.0). `singlePassAuto: false` was not compared (the bench produced no rows with that option).
  `tools/platform-parity.mjs`: 71 of 71 identical native vs WASM. `cargo test --workspace --profile fast`: 1561 passed.

## Fixes (each its own commit)

1. `Graph::nearest` and `Graph::routing_constraint` (`crates/model/src/lib.rs`): with nothing declared the walk up the parents
   cannot find anything, but it still looked up every parent by a linear scan of `nodes` with string comparison. Now it
   returns the root value at once. With declarations it still scans; an index would need a field on `Graph` (43 literal
   constructors, `nodes` is public and mutable), so that case is not changed.
2. Track conflict check (`crates/routing/src/fixed_tracks.rs`, `conflicts`): all pairs of routes. Now a sweep over the segments'
   ranges with the coordinates in bands of one track yields the candidate pairs; each is decided by the unchanged pairwise
   `conflict`, and the pairs come out in the same order. A unit test compares it with the all-pairs scan on random orthogonal
   routes.
3. Placement (`crates/layout/src/lib.rs`): per area, `place` walked every edge of the graph twice (link multiplicities, border
   nodes), `area_ranks` every node, `plan_port_offsets` every edge, and the narrowed-channel track count counted the
   self-loops of every node by a scan of all edges. `GraphIndex` now has a depth-first order, the edges incident to each node,
   and the self-loop counts; the walks cover the subtree of the area only.
4. `plan_ends` and `port_keys` (`layered_plan.rs`, with the callers in `abstract_routing.rs`, `constructive.rs`): per edge a
   scan of the ranks of every plan on the way up; now `PlanMembers`, built once per pass (first occurrence, as before).
5. `check_organic_areas` and `check_tree_areas`: for every node a scan of all nodes to find out whether it has children, and per
   area a count by scan; now one pass.

Not changed: a feature-only all-pairs loop in `joint.rs` (`channel_pairs`, only in `benchmark-timings` builds). Build with and
without the feature gave the same layout time within the noise (12k, 3 runs each: 9.0 s to 13.4 s, load 5 to 60).

## Import, before and after (ms, minimum of runs)

`k` is the log-log fit t = c N^k over the five sizes, `k 6k-24k` over the last three. `rest` = layout - placement - routing
(layering and ordering counters do not exist; labels, second routing, validation and the checks are in it).

| phase | build | 1386 | 2772 | 5775 | 11781 | 23793 | k | k 6k-24k |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| layout total | before | 374 | 1054 | 3406 | 11877 | 54315 | 1.74 | 1.96 |
| layout total | after | 329 | 832 | 2290 | 6305 | 21452 | 1.46 | 1.58 |
| placement | before | 135 | 368 | 1144 | 4266 | 21096 | 1.76 | 2.06 |
| placement | after | 113 | 259 | 572 | 1538 | 5103 | 1.32 | 1.54 |
| routing total | before | 194 | 466 | 1416 | 4230 | 17700 | 1.57 | 1.78 |
| routing total | after | 188 | 444 | 1319 | 3741 | 12661 | 1.48 | 1.60 |
| - abstract plan | before | 20 | 45 | 135 | 475 | 2659 | 1.70 | 2.10 |
| - abstract plan | after | 20 | 46 | 130 | 406 | 1652 | 1.54 | 1.80 |
| - growth | before | 43 | 95 | 243 | 623 | 2428 | 1.39 | 1.63 |
| - growth | after | 42 | 94 | 239 | 617 | 1831 | 1.32 | 1.44 |
| - construction | before | 105 | 248 | 767 | 2137 | 8248 | 1.53 | 1.68 |
| - construction | after | 102 | 246 | 770 | 2120 | 7105 | 1.49 | 1.57 |
| - finalization | before | 16 | 45 | 152 | 523 | 2126 | 1.71 | 1.86 |
| - finalization | after | 16 | 45 | 154 | 524 | 1938 | 1.68 | 1.79 |
| - port resolution | before | 13 | 36 | 121 | 481 | 2958 | 1.89 | 2.26 |
| - port resolution | after | 12 | 26 | 61 | 142 | 390 | 1.23 | 1.30 |
| - track conflict check | before | 6 | 24 | 100 | 410 | 1760 | 1.98 | 2.03 |
| - track conflict check | after | 2 | 4 | 8 | 16 | 37 | 1.08 | 1.12 |
| rest (not counted) | before | 44 | 219 | 847 | 3382 | 15519 | 2.03 | 2.05 |
| rest (not counted) | after | 29 | 129 | 399 | 1026 | 3688 | 1.65 | 1.57 |

Layout total at 12k: 11.9 s to 6.3 s (1.9x); at 24k: 54.3 s to 21.5 s (2.5x, see the load remark). Crossings and bends are
unchanged (463 901 and 48 750 at 12k).

## Patch with stableOrder + fixedBlocks, 12k (ms, minimum of 3 runs, interleaved, load 8 to 18)

| build | total | placement | routing |
|---|---:|---:|---:|
| before | 8803 | 1107 | 4668 |
| after | 6171 | 819 | 4221 |

Crossings 463 902 and bends 48 580 in both. The earlier import-vs-fixed runs of the same session (2 runs each, load up to 60)
are not in the jsonl; they agree in direction only.

## What is still superlinear

Nothing dominates any more; the remaining exponents are 1.3 to 1.8 in the phases. No single linear id search stands out in
the profile at 12k (self time of the largest line is under 5 % of the layout). What remains, by profile (inclusive, 12k):
the constructive completion (joint channel reservation, growth, continuity, the box grid of `BoxIndex::any`), the ordering
sweeps (`hierarchy_order` crossings), `reroute` and `labels::decorate` (about 10 % and 6 %), and the string-keyed `BTreeMap`
lookups (`memcmp` still about 20 % of the samples). These are algorithmic or constant-factor work, and the next steps (typed
indexes instead of string keys, a grid sized by segment length) would be larger changes. `Graph::nearest` with declared
container constraints is still a linear scan per ancestor step.

## Limits

One synthetic form, one seed, shared machine, minimum of 2 to 4 runs, one profile run per size (macOS `sample`, line tables
from a `debug = line-tables-only` release build). No 48k run.
