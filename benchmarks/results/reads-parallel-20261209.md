# Small reads beside a slow read on one native session (#491), 2026-12-09

Provisional and indicative: the machine was shared and loaded. Not a claim for other hardware or graphs.

- Machine: Apple M3, 8 cores, macOS (Darwin 25.0.0). Load average (1 min) during the runs: 7 to 16 (above 4: indicative only). Before and after were not run at the same load.
- Build: `node packages/node/build.mjs --profile fast --features query`. Before: base revision 56a7da4 (plus only the `exclusiveReads()` counter of the adapter). After: base plus the change of branch `reads-parallel-491` (commit 2ccc905).
- Driver: `benchmarks/eval/reads-parallel.mjs` (summary: `reads-parallel-summary.mjs`), 3 runs per row, medians. Graph: 200 000 nodes, 300 000 edges (mulberry32, seed 7), imported with `limit: 400`. The slow read is `MATCH (a {id: 'n119'})-[:calls*1..40]->(b) RETURN DISTINCT b.id` (117 149 reached, 1.3 MB answer); `reachCount` is the same reach as a count. A fresh session per run.
- `cold`: sent right after the import, no read structure built. `warm`: after one small read of each kind.
- Scenario `slow-then-fast`: the id list, then a count, a `details` and `reachCount`, sent at once. `mix16`: 16 reads at once (id list, reach count, count, then `details`, `neighbourhood` (3 hops), `find` and a degree query).
- `exclusive_reads` was 0 in every run, before and after.

## Where reads serialised

1. Not the exclusive fallback: `exclusive_reads` stays 0 (since #408 the builds run in `prepare_read` and the read itself shared).
2. The write lock of `prepare_read`. In a cold session (after an import, or after a patch that drops the tree), the first read of a kind asked for the session's write lock for the builds. `std::sync::RwLock` lets the writer wait for every running read, and the readers that arrive meanwhile queue behind the waiting writer. So a count that arrived beside a running id list waited for the id list (up to the whole slow read), and in `mix16` the cheap reads finished together at about the time of the slow read. Evidence: cold small reads ~100 ms before (the build is ~42 ms alone), equal to the time at which the slow read ends in the pool-16 runs of the first investigation (168 ms; those rows were not kept).
3. The libuv pool (4 threads by default): with 3 large reads of 16 in flight, the small ones queue behind them (warm `mix16`: median 8 ms with 4 threads, 0.8 ms with 16).
4. JSON encoding is not under the lock for shared reads (it runs in `run_shared`, with the session held shared, since #408), so it is not a cause. The `ViewData` build already sits behind its own mutex.

## Change

`QueryCache` now takes what a cold read needs without the write lock: `SharedSessionStore::run` first calls `EngineSession::prepare_read_shared`, which builds the index, tree, structure, count of ignored content and row maps off to the side (on a scratch cache, serialized by a mutex of its own) and sets them once into `OnceLock`s of the cache (`lazy`, `lazy_tree`, `lazy_structure`, `lazy_ignored`, `lazy_rows`); the shared read paths see them (`kept_ref`), and the next `&mut` use moves them into `kept` (`settle`). The write-lock `prepare_read` stays for what this does not cover (a stale kept index, a property index a query builds for itself). Answers are byte-identical (same builds, run through the same code on a scratch cache).

## Numbers (ms, medians of 3 runs; "small" = every read except the two reach reads)

| scenario | state | pool | | slow id list | reach count | small, median | small, slowest |
|---|---|---|---|---|---|---|---|
| slow-then-fast | cold | 4 | before | 171.7 | 225.6 | 101.6 | 101.6 |
| slow-then-fast | cold | 4 | after | 184.8 | 117.0 | 45.0 | 45.0 |
| mix16 | cold | 4 | before | 228.3 | 102.6 | 103.1 | 111.0 |
| mix16 | cold | 4 | after | 183.4 | 115.4 | 52.7 | 59.2 |
| mix16 | cold | 16 | before | 182.3 | 115.1 | 44.0 | 54.3 |
| mix16 | cold | 16 | after | 182.8 | 113.9 | 44.4 | 54.7 |
| slow-then-fast | warm | 4 | before / after | 135.7 / 136.6 | 69.7 / 70.4 | 0.1 / 0.1 | 0.1 / 0.1 |
| mix16 | warm | 4 | before / after | 138.2 / 139.2 | 70.0 / 71.7 | 8.2 / 8.0 | 14.8 / 14.6 |
| mix16 | warm | 16 | after | 139.2 | 71.9 | 0.8 | 11.1 |

Reading: cold small reads now wait for the one build they need (about 42 ms, the cost of the index on 200 000 nodes) and no longer for the slow read or for each other's write lock. The remaining 45 ms is the build itself, which every cold reader waits for; it is not removed, only no longer exclusive. In steady state nothing changed (warm rows equal within noise); with the default pool of 4, 16 mixed reads still queue on the pool (8 ms against 0.8 ms with 16 threads).

Raw lines are not stored (the driver prints them: `node benchmarks/eval/reads-parallel.mjs --state cold|warm [--scenario slow|mix]`).

## Left for ADR 0041

- The cold build still blocks the readers that need the same structure (they wait on the builder's mutex); readers of a published revision `Arc` would find it built by the writer before publication.
- A property index that a query builds for itself and a stale kept index still take the write lock (`exclusive_reads` then counts).
- A writer still waits for all running reads (a long id list delays the next patch), and new readers queue behind a waiting writer; the revision design removes both.
- The pool size remains the host's setting (documented in `packages/node/README.md`).
