# Overview: hierarchy index per revision and derived data in the lens set (#513, provisional)

Driver: `crates/runtime/examples/overview_floor.rs` (`overview_floor MODE NODES 2000 2`; modes `set` and `lens`). Raw lines:
`overview-index-20261210.jsonl` (a `run` line per process with the load before it, wall time, peak resident set and instructions retired
from `/usr/bin/time -l`; then one line per phase or request with its marks).

Machine: Apple M3, 8 cores, 16 GB, macOS (arm64), Rust `fast` profile (target/fast, no LTO), one thread. Data: the synthetic lens graph of
`overview_floor` (three container levels, 1.5 edges per node, fixed seed; 40,000, 200,000 and 1,000,000 nodes), `nodeBudget: 2000`,
`communities: 0`. Builds: "index" is the code of commit `3d76e71c` of this branch (the driver writes it into the `build` field of every `run` line; the results commit
`a2ec9142` after it changes no code, and the review fixes after that, which check a loaded set more strictly, share the cached results by handle and
widen the keys to 128 bits, were **not** measured again); "base" is `origin/main` at `d2750834` (before the index, with the result
cache of #519), built from a separate worktree with the same profile.

**The machine was not idle.** Load average before the runs (1, 5, 15 minutes): 22 to 24, 31 to 39, 50 to 58 for every run (other agents were
building and testing; one run of the 1M lens, "index", took 63 s wall for 41 s of CPU). All runs are single runs, no repeats: wall times
differ by 20 % or more from run to run and only differences far above that mean anything. **Instructions retired** do not depend on the
load, but count the whole process (graph build, source import, the requests listed), so they are a size check, not a phase cost.
Not measured: WASM (no WASM timing was taken), carry and expand (only focus), and a quiet machine.

## 1. Focus, with and without the index (`lens` mode, ms; the source's first picture, then `focus` twice)

| | 40k base | 40k index | 200k base | 200k index | 1M base | 1M index |
|---|---|---|---|---|---|---|
| first picture (cold: both build the hierarchy) | 310 | 322 | 2,263 | 1,240 | 7,408 | 7,942 |
| identical request again (result cache) | 38 | 40 | 247 | 185 | 884 | 1,274 |
| focus #1 | 211 | 129 | 1,409 | 649 | 8,046 | 4,469 |
| focus #2 | 213 | 129 | 1,232 | 654 | 6,479 | 5,231 |
| of which hierarchy, focus #1 / #2 | 112 / 113 | 27 / 26 | 824 / 745 | 147 / 151 | 5,177 / 3,893 | 1,389 / 1,715 |
| instructions retired (whole process) | 14.8 G | 12.6 G | 69.1 G | 57.5 G | 356.9 G | 296.9 G |
| peak resident set, MB | 370 | 351 | 1,725 | 1,791 | 5,874 | 5,452 |

Two figures are not better with the index. The identical request again is slower at 1M (884 against 1,274 ms; 40k 38 against 40, and 200k 247
against 185 goes the other way, so with single runs under load this is within the noise of the machine, but it was not shown to be equal): a result-cache hit
copies the stored answer, and the cache now sits behind a lock shared by the views. The peak resident set at 200k is higher (1,725 against 1,791 MB, 4 %) as the
index (38.6 MB at 200k in section 2) stays in memory beside the graph; at 40k and 1M it was lower in these runs, which is again load and allocator
noise, not a gain to claim.

The cold first picture is not faster with the index: it builds the same hierarchy once, and the wall differences between base and index
(200k: 2.3 against 1.2 s, 1M: 7.4 against 7.9 s) are load, as the retired instructions (about 15 to 17 % fewer for the whole process,
which holds the focus requests) show. A focus no longer builds the hierarchy from the graph: the hierarchy share of a focus drops from 112 to
27 ms (40k), 824 and 745 to 147 and 151 ms (200k) and 5.2 and 3.9 s to 1.4 and 1.7 s (1M); the rest of the request (layout phase, arrays) is
as before. The focus total is 40 % lower at 40k, 47 to 54 % lower at 200k and 19 to 44 % lower at 1M (single runs under load).

## 2. The lens set with and without derived data (`set` mode, ms)

A: the source opened from the graph (no index), its first picture (cold: builds the index), `focus` twice, a second view of the same lens,
`exportLenses` without and with `derived`. B: a source opened from the plain set, first picture, `focus` twice. C: the same from the set with
`derived` (taken whole: engine version, digest, shape and checksum checked, no reason to discard).

| | 40k | 200k | 1M |
|---|---|---|---|
| A: openSource from the graph | 261 | 1,332 | 14,565 |
| A: first picture (cold) | 312 | 885 | 8,595 |
| A: focus #1 / #2 (index warm) | 125 / 123 | 526 / 562 | 6,826 / 4,507 |
| A: second view, first picture (shares index and result) | 44 | 201 | 1,877 |
| A: export set without derived (bytes) | 251 (15.1 MB) | 1,208 (76.4 MB) | 6,858 (391.6 MB) |
| A: export set with derived (bytes) | 260 (19.2 MB) | 1,392 (94.9 MB) | 8,539 (477.4 MB) |
| B: openSource from the plain set | 430 | 2,411 | 18,418 |
| B: first picture | 293 | 982 | 10,145 |
| B: focus #1 / #2 | 119 / 119 | 573 / 575 | 5,095 / 5,071 |
| C: openSource from the set with derived | 463 | 2,756 | 19,962 |
| C: first picture | 44 | 324 | 1,302 |
| C: focus #1 / #2 | 75 / 76 | 564 / 560 | 2,409 / 2,089 |
| index in memory (`sharedDerived.hierarchyIndex`), MB | 6.7 | 38.6 | 183.7 |
| result cache in memory, MB | 5.6 | 30.5 | 121.1 |
| instructions retired (whole process, all of A, B, C) | 45.2 G | 217.0 G | 1,146 G |
| peak resident set, MB | 519 | 2,720 | 5,890 |

Reading: the derived data adds 4.1, 18.5 and 85.8 MB (27 %, 24 % and 22 %) to the set and 8 to 14 % to the time of `openSource` (no more than
the load's noise at these sizes), and takes the first picture from 293, 982 and 10,145 ms to 44, 324 and 1,302 ms (a result of the set is
served without the layout phase and the hierarchy). The first focus after loading falls from 5.1 to 2.4 s at 1M and from 119 to 75 ms at
40k; at 200k it does not change (573 against 564 ms: it is a result-cache hit, but the hierarchy is still clustered from the places, 208 to 212 ms
here against 129 to 132 ms in B, which is load). Exporting with derived costs 4 to 25 % more time than without.

## What this does not show

- No WASM timing and no quiet-machine run; single runs under load 22 to 58.
- Carry and expand were not measured (focus only); a first picture of a revision that changed the graph (structural patches) is not
  incremental: new derived data is rebuilt lazily.
- The default outputs are unchanged: fingerprints against `fingerprints-20261207-default-0.14.0.jsonl`, 14 of 15 identical (threads 1 and 4);
  `layerweave-code` could not be compared (its local dataset has drifted to 2778 nodes and 8235 edges against 2679 and 7489 and could not be restored:
  `0bcfd56` is not in this repository's history, and no copy with the old size exists locally).
