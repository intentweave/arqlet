# Factor-ten spike: growth of the import by phase, elk-rs reference, constant factors (2026-12-03)

Measurement spike for "layout at least 10x faster for large layered views". No production code changed; only the driver
`crates/runtime/examples/border_contract.rs` (new mode `import`, env `BC_DUMP`, `BC_DUMP_ONLY`, `BC_WAIT_MS`) and
`benchmarks/experiments/factor10-elkrs.mjs`. Rows: [`factor10-spike-20261203.jsonl`](./factor10-spike-20261203.jsonl).

## Setup

- Machine: Apple M3, 8 logical CPUs, 16 GB, macOS (Darwin 25.0.0); Rust 1.99.0, Node 24.21.0.
- Revision: `e8a487e` (origin/main, branch `factor10-spike`) plus the driver changes above.
- Build: `cargo build -j 4 --release -p arqlet-runtime --example border_contract --features benchmark-timings` (release, thin
  LTO, native, default `LayoutOptions` = single pass; the `benchmark-timings` feature only adds clock reads).
- Graph: synthetic package > dir(5) > file(5) > symbol(8), 231 nodes per package, 1.5 edges per leaf (70 % inside a file,
  15 % inside a package, 15 % across), seed fixed in the driver. Requested N 1500/3000/6000/12000/24000 gives
  1386/2772/5775/11781/23793 nodes (whole packages); the fits use the real node counts. 48000 was not run: peak RSS grows
  as N^1.28 (84 MB, 169 MB, 379 MB, 1.04 GB, 3.27 GB; one process each, `/usr/bin/time -l`), so 48k would need about 10 GB
  on a 16 GB machine shared with other agents, and the time would be about 3.5 min if the exponent holds. Not measured.
- Load: the machine was shared (another agent builds and tests the query layer). 1-minute load average between 3.0 and 6.2
  during the runs. Run-to-run noise was large (12k: 11.8 s, 15.8 s; 6k: 3.5 s, 4.5 s). Every import value is the minimum
  over 2 to 3 runs per size, taken per field, so the phases of one row may come from different runs.
- Commands:
  `target/release/examples/border_contract import synthetic N 1` (prints one JSON line; `layoutMs` is `compute_counted`
  wall time on a full import, `serializeMs` the snapshot JSON, serialized after the layout);
  profile: `BC_WAIT_MS=2500 ... import synthetic N 1 &` and `sample PID SECONDS -mayDie` (macOS `sample`, 1 ms interval),
  aggregated by a throw-away script (inclusive samples per function, recursion counted once).

## 1. Growth by phase (import, release, minimum of runs, ms)

The counters exist for placement, routing and the abstract-completion sub-phases. Layering, ordering and the model lookups
have no counter; they are inside `placement` and in the remainder (`layoutMs - placement - routing`), and are split by the
profile below. `k` is the log-log fit of t = c N^k over the five sizes, `k(6k-24k)` over the last three.

| phase | 1386 | 2772 | 5775 | 11781 | 23793 | k | k 6k-24k | share 12k | share 24k |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| layout total | 384 | 1069 | 3470 | 11815 | 48702 | 1.69 | 1.87 | 100 % | 100 % |
| placement (with ordering, layering) | 139 | 375 | 1169 | 4344 | 17961 | 1.71 | 1.93 | 37 % | 37 % |
| routing total | 198 | 473 | 1438 | 4280 | 15943 | 1.54 | 1.70 | 36 % | 33 % |
| - abstract plan | 20 | 46 | 138 | 478 | 2498 | 1.68 | 2.05 | 4 % | 5 % |
| - growth | 44 | 96 | 245 | 631 | 1967 | 1.33 | 1.47 | 5 % | 4 % |
| - construction (joint, chains, continuity) | 106 | 251 | 779 | 2168 | 7608 | 1.50 | 1.61 | 18 % | 16 % |
| - finalization | 17 | 46 | 156 | 534 | 2010 | 1.68 | 1.80 | 5 % | 4 % |
| - port resolution | 13 | 36 | 123 | 488 | 2685 | 1.85 | 2.18 | 4 % | 6 % |
| - track conflict check | 6 | 24 | 101 | 416 | 1757 | 1.98 | 2.02 | 4 % | 4 % |
| remainder (not counted) | 47 | 221 | 863 | 3192 | 14799 | 1.98 | 2.01 | 27 % | 30 % |
| serialization (snapshot JSON) | 4 | 7 | 14 | 31 | 70 | 1.01 | 1.14 | 0.3 % | 0.1 % |

Not measured separately: second routing round (`fallbackMs`, `trackRepairMs`, `corridorGapMs`, `separationMs` are 0 in this
form: no delegated routes), labels (not a phase of this path). Snapshot size grows linearly (2.9 MB to 60.9 MB).
Output quality, for the record: crossings 11k, 30k, 126k, 464k, 1.9M; bends 5.4k, 11k, 24k, 49k, 99k; line-node hits 0
except 5 at 24k. Crossings grow with k about 2.0 (the synthetic cross-package edges); bends are linear.

Every counted phase has k > 1.2; the total is 1.7 and steepens to 1.9 above 6k. Nothing is linear except serialization.

## 2. Where the time goes (profile at 12k, `sample`)

Inclusive samples in ms as a share of `compute_once` (11.08 s sampled; the run with the profiler attached took 11.1 s of
layout):

| function (inclusive unless noted) | 1.4k | 2.8k | 5.8k | 11.8k | 23.8k |
|---|---:|---:|---:|---:|---:|
| `compute_once` (ms) | 335 | 861 | 2425 | 11083 | 32082 |
| `Graph::area_mode` (model lookup of an area's direction and strategy) | 18 | 105 | 440 | 2644 | 8774 |
| `_platform_memcmp` (all callers, string keys and ids) | 80 | 237 | 655 | 2339 | 6694 |
| `Graph::strategy_constraint` + `container_constraint`, self | 9 | 46 | 204 | 1147 | 3669 |
| `place` | 80 | 219 | 727 | 4535 | 12562 |
| `hierarchical_sweep_margin` (ordering) | 39 | 107 | 189 | 745 | 1538 |
| `joint::assign` | 46 | 107 | 272 | 1242 | 2874 |
| `chains::assign` | 30 | 71 | 171 | 728 | 1511 |
| `PortContext::new` | 5 | 33 | 138 | 441 | 2412 |
| abstract plan `Session::plan` | 19 | 42 | 111 | 616 | 1895 |
| malloc/free, self | 30 | 72 | 161 | 528 | 1282 |

(The 24k profile run lasted 70 s of sampling and shows 32 s in `compute_once`; the sampler's wall coverage at that size is
uncertain, so compare shares, not milliseconds, with section 1. The other columns agree with section 1 within the load
noise.)

Findings:

1. The largest single item is a quadratic lookup in the model, not an algorithmic phase. `Graph::nearest`
   (`crates/model/src/lib.rs`, behind `container_constraint`, `strategy_constraint` and `area_mode`) walks up the ancestors
   and finds each parent by a linear scan of `self.nodes` with a string comparison. `area_mode` is 16 % (1.4k), 24 % (12k)
   and 27 % (24k) of the layout, with its own exponent of about 2.2; with its `memcmp` it is the "remainder" row above
   (27 % to 30 %) and the largest part of the 21 % of all time spent in `memcmp`. Estimate: an index by id would remove
   most of 24 % to 27 %, a speedup of 1.3x to 1.4x at 12k to 24k, and flatten the exponent of the remainder. This is
   the cheapest lever, not a factor ten.
2. After it, time is spread over many phases, each at k 1.3 to 2.0. No single phase dominates beyond 20 %.
3. Allocation (malloc/free self time) is about 5 % at 12k; clones of `BTreeMap<String, _>` and `Vec<BTreeSet<String>>` show
   at 1 % to 2 % each in the profile. String keys are the dominant constant: `memcmp` 21 % plus its call overhead and
   hashing (`SipHasher` 1 %). These shares are estimates from one sampled run each.
4. The plans are cloned (`Vec` of `Vec` from iterators, `spec_from_iter_nested` 7.7 % inclusive, `Map<Iter>` adapters), but
   the callers could not be separated further with `sample` alone. Estimate only: 5 % to 10 %.

Rough ceiling for constant-factor work on the present algorithms: remove `area_mode` (about 25 %), strings to indexes
(another 10 % to 20 %), allocation and clones (5 % to 10 %): about 2x, not 10x. The exponent stays above 1.3 in the
phases, so the gap to 10x widens with N.

## 3. Reference: elk-rs on the same graphs

elk-rs `@openedges/elk-layout` 0.12.1 (pinned commit `eb586b6`, benchmarks/eval/package.json), layered, ORTHOGONAL,
`INCLUDE_CHILDREN`, through the shared adapter (leaf 180x54, direction lr), the same dumped synthetic graphs
(`BC_DUMP`), `layout()` time only, one run each (load 4 to 6). Crossings were not counted (not cheap at 0.5M to 2M);
bends are counted from the sections. Arqlet is the minimum from section 1.

| nodes | edges | elk-rs ms | bends | Arqlet ms | bends | ratio |
|---:|---:|---:|---:|---:|---:|---:|
| 1386 | 1664 | 207 | 5618 | 384 | 5392 | 1.9 |
| 2772 | 3300 | 439 | 11124 | 1069 | 11078 | 2.4 |
| 5775 | 6863 | 1273 | 23420 | 3470 | 23726 | 2.7 |
| 11781 | 13957 | 3501 | 47134 | 11815 | 48750 | 3.4 |
| 23793 | 28149 | 12426 | 95406 | 48702 | 98938 | 3.9 |

elk-rs exponent over the range: about 1.4 (Arqlet 1.7). elk-rs is 3.4x faster at 12k and 3.9x at 24k, with similar bends
(it does not draw our port and border contract, so the outputs differ in other ways; area and crossings not compared here).
A factor ten over Arqlet is therefore about 2.5x to 3x beyond what elk-rs does on this form; elk-rs itself has the same
super-linear growth.

## Limits

One synthetic form, one seed, shared machine, minimum of 2 to 3 runs, one profile run per size. No 48k run. The phase
counters do not separate layering and ordering from placement; the split comes from the profile only. All profile shares
are estimates. No claim about hardware other than this machine.
