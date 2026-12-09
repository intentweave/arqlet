# Layout slow paths of milestone 0.15, third round (#461, #315, #310): string keys in the routing realization (2026-12-10)

Scope: the routing realization (`crates/layout/src/constructive/abstract_realization`) compared and looked up edges, areas and
elements by string in its hottest places. This round replaces the string keys of `joint::assign`, `continuity::assign`,
`Context::domain` / `Context::main_span`, the realization's junction, section and track maps, and the far-end scan of
`widen_planned` by integer ranks, borrowed lookups and hash lookups. Output is byte-identical to the base for every input
measured; no option was added. Raw rows: [layout-slow-paths-3-20261210.jsonl](layout-slow-paths-3-20261210.jsonl).

The round starts from `origin/main` (`45f4651`), not from #515 (`layout-slow-paths-2`). It does not touch `hierarchy_order.rs`,
`abstract_routing.rs` or `Geometry::main_span`, and `Geometry` keeps its fields and methods. A full interning of area and
element ids (dense `u32` for every id of the realization, including `Geometry::rect`) was **not** done; see "What remains".

## Machine, load, build

Apple M3 (8 cores), macOS 27.2, rustc 1.99.0, `cargo build --release` (thin LTO), `layout-command` of the base `45f4651`
and of branch `layout-slow-paths-3` (commit `18fc254`), built alone (no `benchmark-timings`). The machine was **shared and very
heavily loaded** while measuring (1-minute load 142 to 211, other agents building and testing; the builds and the workspace
tests of this task ran at the same time as some of the measured runs), so cycles and seconds are inflated and differ between
identical runs by 5 to 10 %. The reliable column is **instructions retired** (`/usr/bin/time -l`), which does not depend on the
load. Runs alternate base and new. Every row has the load of its start in the jsonl file.

Inputs: the `open1` view of `synthetic:N`, as in rounds 1 and 2: `dense_view export synthetic:N VIEW.json
'{"levelOfDetail":{"depth":1}}' 10000`, laid out as `{"op":"import","graph":VIEW,"limit":10000}` (no timings; the answer is
hashed with SHA-256, the first 16 hex digits are in the jsonl). The views were exported by the base build and stay outside the
repository. A first pair at 10k and 20k was taken with an earlier state of the change (before the hash-map step, rows
"new, before the hash-map step"): -3.8 % instructions at both sizes, same hashes.

## Profile before (`sample`, 1 ms, base `layout-command`)

Whole run, inclusive shares of the samples (20k: 2,378 samples; 50k: 29,391 samples).

| where | 20k | 50k |
|---|---|---|
| `realize_plan` (all callers) | 45.0 % | 32.2 % |
| `place` (placement) | 19.5 % | 30.0 % |
| `joint::assign` (`reserve_once` 15.4 % / 12.4 %) | 14.4 % | 13.1 % |
| `widen_planned` (includes its `realize_plan` for demand) | 18.9 % | 12.9 % |
| `places` closure of `place` (`Memo::plan` 13.0 % / 10.1 %; `align_banded` + `align_lanes` 7.9 % / 6.5 %) | 18.2 % | 13.8 % |
| `chains::assign` | 21.6 % | 7.5 % |
| `Geometry::rect` | 7.6 % | 2.1 % self, 5.6 % with its `memcmp` |
| `memcmp` (all, self) | 21.8 % | 17.9 % |
| SipHash (`HashMap` of the routing and placement code, self) | 4.8 % | 2.2 % |

The shares of round 2 hold: `joint::assign` 17 % and `widen_planned` 11.6 % at 50k after round 2, 13.1 % and 12.9 % here (the
base here is `origin/main`, so without round 2's ordering changes, which shifts the shares of the placement).

`memcmp` by caller (self samples of `memcmp` below each function; 20k / 50k):

| caller | 20k | 50k |
|---|---|---|
| `Geometry::rect` | 110 | 1,011 |
| `realize_plan` (the `members`, `sections`, `tracks` maps and the junction lookup) | 69 | 759 |
| `places` closure (placement geometry) | 64 | 546 |
| `Context::domain` | 20 | 319 |
| `hierarchical_sweep_margin` | | 244 |
| `joint::reserve_once` | 16 | 229 |
| `continuity::assign` | 10 | 178 |
| `joint::assigned_in` | 23 | 79 |

`Geometry::rect` is called by `Geometry::main_span` for 1,271 of its inclusive samples at 50k, by `realize_plan` (`lanes`) 161,
by `Context::domain` 101, by `lane_domain` 85. `main_span` is the part #515 changes (`rect_in`), so it is left alone here.
`Context::domain` is called by `reserve_once` (750 samples) and `continuity::assign` (178).

## What changed (all byte-identical)

1. **`continuity::assign` and `joint::reserve_once`: edges compared by rank.** The reservations and longitudinal intervals carry
   `erank: u32`, the rank of the edge name among the sorted, deduplicated edge names of the plan (one binary search per edge).
   The sorts (`reservations`, `longitudinal`, `LaneSweep::new`), the lower/upper test of a pair and `a.edge == b.edge` compare
   the rank: the same order and the same equality as the names, as the ranks come from the sorted names. `constraints` numbered
   the edges through a `BTreeMap<&str, usize>` (one string lookup per reservation); it takes the rank.
2. **The bends of the joint order** (`BendKey = (String, String, usize)` map, three cloned strings per bend and per lookup,
   twice per section in `continuity::assign`): `joint::assign` returns `Bends = BTreeMap<String, Vec<(area, rank, coordinate)>>`
   and `continuity::assign` keeps the coordinate of each section in a vector aligned with `plan.edges`. Two sections of one
   edge with the same area and channel get the same value in every case (it depends on the edge, the area and the channel
   only), so a vector per section equals "the later insert wins". `bend_at` scans the edge's few bends from the end, which is
   the map's replacement semantics. The error text of a missing bend is unchanged (the key is built only on the error).
3. **`Context` caches** (`spans`, `domains`): nested `area -> rank` and `area -> element` maps, looked up with borrowed text.
   A hit builds no key (before: two `String` clones per `domain` call, one per `main_span` call). The work counters count as before.
4. **`realize_plan`**: the junction members (`members`), looked up once per junction per edge in `lanes()` with two cloned
   strings, are keyed by `(&str, &str)` and hold `&str`; the section and track maps (`sections`, `tracks`, index-only, never
   walked) are `HashMap`s. `Assigned` (the first assignment of an edge in a channel, built once per channel) is a hash map per
   channel, and the channel is told by its address (one `Channel` per (area, rank): the callers take the first of a pair).
   The channel lookup of `reserve_once` is a `HashMap` too. No map that is iterated was changed to a hash map.
5. **`widen_planned`** read the far ends of an area's content with four passes over its elements, each element through
   `Geometry::rect` (three string-keyed lookups): `content_ends` reads x and y in one pass per drawing (two passes in all), with
   the plan and the area's origin looked up once. What `rect` would refuse (missing plan or box, non-finite rectangle) is
   refused by `rect` itself, so the first error is the same.

Tests (in-file, run in debug, 38 in `abstract_realization`): `content_ends_equal_the_ends_by_single_rects` (1,500 random
geometries with missing plans and boxes, NaN and infinite values, dummies and boxes; values by bit pattern, errors by text, at
least 100 of each), `the_bends_by_edge_equal_the_map_by_edge_area_and_rank` (300 random sequences of bends with repeated keys
against the old map), `the_first_assignment_by_channel_address_equals_the_scan` (200 random channel sets with repeated edges
against a scan), the existing `Context` tests (`projections_match_direct_geometry...`, `failed_projections_replay...`,
`shared_coordination_preserves...`, which compare the routes, channels and counters of a session with and without the shared
context), `the_lane_sweep_finds_the_pairs...` (now with ranks) and the whole `abstract_realization` suite.

## Before and after (identical answer hash in every row)

Instructions retired (G = 10^9), two alternating runs per size, `/usr/bin/time -l`:

| view | boxes | routes | instructions base | instructions new | change | cycles G base / new (min) | user s base / new (min) | peak memory footprint MB base / new |
|---|---|---|---|---|---|---|---|---|
| synthetic:10000 | 258 | 1,206 | 4.559, 4.523 | 4.345, 4.325 | -4.7 % | 1.61 / 1.56 | 0.51 / 0.53 | 76, 76 / 91, 91 |
| synthetic:20000 | 516 | 3,222 | 23.23, 23.28 | 22.19, 22.24 | -4.5 % | 8.98 / 8.59 | 3.14 / 2.94 | 292, 340 / 264, 292 |
| synthetic:50000 | 1,296 | 10,069 | 183.89, 183.71 | 175.26, 175.35 | -4.7 % | 76.3 / 74.8 | 26.56 / 25.46 | 1,790, 1,671 / 1,861, 1,853 |
| synthetic:100000 | 2,592 | 21,902 | 459.18, 455.09 | 439.29, 442.20 | -3.7 % | 213.6 / 206.9 | 72.03 / 67.82 | 4,605, 4,663 / 4,303, 4,291 |

Reading: **-4 to -5 % of the instructions at every size**, a modest, flat gain, not a change of exponent. The string-keyed
sites that round 2 listed (`memcmp` 18 to 22 % of the samples) are only partly taken: the callers changed here (`realize_plan`,
`Context::domain`, `reserve_once`, `continuity::assign`, `assigned_in`) held about 1,560 of the 5,270 `memcmp` samples at 50k,
and the rest (`Geometry::rect` through `main_span`, the placement's `places`, the ordering) is not touched. No profile of the
new build was taken (the machine was too loaded to spare a second long sampling run). Times follow the instructions within the noise of the load (cycles of identical runs differ by
5 to 10 %). The peak memory footprint is **not** better or worse in a consistent way: at 10k the new build is 15 MB higher in
both pairs, at 50k 4 to 11 % higher, at 20k 10 to 14 % lower and at 100k 7 % lower; the vectors and hash maps of this round are
small next to the 4 GB of the 100k run, and the footprint of this machine moves with memory compression and the load, so the
difference is not attributed to the change. Not isolated.

## Fingerprints

Default file `fingerprints-20261207-default-0.14.0.jsonl` (15 views, threads 1 and 4, `--release` bench build with
`benchmark-timings`, `--reps 1`), `fingerprint_compare.py`:

- new build against the stored file: **identical 14 of 15**; `layerweave-code` is "input changed" in the base build too (the
  local dataset of this checkout was regenerated on 2026-12-09 and has 2,778 nodes and 8,235 edges, the stored file 2,679 and
  7,489; the earlier copy is gone), so that view is compared base against new only.
- base build against new build, same datasets: **identical 15 of 15** (layerweave-code included).
- Option files, base build against new build with `--import-options`: `{"loopSpace":false}`,
  `{"sharedBorderRanks":false,"alignStacked":false}`, `{"channelsByDemand":false}`: **identical 15 of 15 each**. The options
  were in force: against the default run the same base build gives geometry changed on 1, 4 and 12 of 15 views.
  `singlePassAuto: false` is not runnable (see round 1).

## Checks

`cargo fmt --all -- --check`, `cargo check --workspace --locked`, `cargo test --workspace --profile fast --locked` (1,953 tests,
0 failed; includes the property tests of #385 and #423), the new tests in debug (above), `node packages/node/build.mjs --profile fast --features query` (the script's final copy looks for
`target/fast`, so the module was built with `CARGO_TARGET_DIR` elsewhere and copied by hand), `node --test packages/node/*.test.mjs`
(34 passed, 6 skipped) and `node --test --test-concurrency=1 tests/e2e/*.test.mjs`: **25 of 25 passed** (native against WASM
included) after `pnpm install --frozen-lockfile --filter "arqlet-e2e..."` (pglite) and a WASM engine built with
`cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --features query` copied to
`packages/engine-client/arqlet-engine-query.wasm` (git-ignored). With the query-only WASM module the suite fails on resident
sessions, which that module does not have; that is the wrong engine for the suite, not a result.

## What remains

- **`Geometry::rect` / `main_span`** (memcmp 1,011 + 626 self samples of 29,391 at 50k, the largest single string-keyed site):
  #515 already hoists the plan and origin lookups in `main_span`. After it, `rect` itself (three map lookups per call) remains for
  `lanes`, `lane_domain` and `Context::domain` misses; an interned index of (area, element) to a rectangle would need a field in
  `Geometry` (seven struct literals) and was left until #515 is merged.
- **Full interning** of area and element ids once per `realize_plan` (dense `u32`, lookup tables) was not done: `Trial`,
  `Channel`, `Failure`, `Summary` and the public `Realization` carry the names as `String` and are compared and printed by name
  in the diagnostics; changing them is a wide change of public (provisional) types. This round keeps those types and replaces the
  keys inside the functions.
- **`places` in `place`** (`Memo::plan`, `align_lanes`, `align_banded`, 13.8 % at 50k, 546 memcmp samples): not touched. Its key
  (`Key::matches`) compares whole maps of `Id` on every call, and `Key::new` clones them on a miss.
- `shift_element` in `widen_planned` (three lookups per shifted element), the `trials: BTreeMap<String, Trial>` lookups per
  channel assignment and `Failure` strings are untouched.
- Crossing-driven ordering, the optional boundary-edge aggregation of #315 and the exact #310 scenario: unchanged from round 2.
