# Lens latency against the SQLite store of the end-to-end example (#837 criterion 1, ADR 0049 section 7), 2026-12-19

**Provisional, measured on a heavily loaded machine** (1-minute load 14 to 38 while the runs went; other agents were building and testing). Wall times carry
that load; the CPU time of the store calls and the instruction counts of the WASM runs are the figures to read. Not a performance claim beyond this machine and graph.

What is measured: the phases of `benchmarks/results/lens-latency-20261213.md` (`openScope` with `layout: "defer"`, `firstScene`, `expandScope` at one stub,
`evictScope`), with the demand rounds answered by the SQL adapter of `examples/e2e-store` (a SQLite file, `node:sqlite`) instead of the Rust in-memory host of
`scopes_memory`. The driver is `examples/e2e-store/lens-latency.mjs` (one process, one case; a wrapper records `/usr/bin/time -l`).

## Setup

- **Machine:** Apple M3, 8 cores, macOS 27.2.1, rustc 1.99.0, Node 24.21.0. **Revision:** `5f8875f3d9fc346d8d646f6a192dc9ce06688539` plus the change of this branch (the driver, `store.mjs` options, `writes.mjs`).
- **Build:** engine `@arqlet/node` native, `cargo build -p arqlet-node --release --locked` (thin LTO), called through `packages/node`; and the WASM module `cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked`. No `nice` in the kept runs.
- **Graph:** `benchmarks/datasets/code-10000.json` (10,000 nodes, 15,205 edges; sha-256 `2fe8e1c65fd4a909c26f1bd3bb486a87847191b6781b9b89836c84830afd233b`, `python3 benchmarks/overview/generate.py --nodes 10000 --seed 1`), loaded into the store (one transaction; 89 to 550 ms, in the raw lines). Seed: the graph's own; the driver draws nothing (the cases are picked by a fixed rule from the graph: largest tree of at most 3,000 members, one of a sixth of that, the first node by id with degree 3 to 6 and 30 to 3,000 members within 2 hops).
- **Options:** the engine's defaults; `layout: "defer"`, `scene: false` for open and expansion, `maxDemand: 1000000`; `--db file` (a SQLite file in WAL mode, `target/`, removed after) unless stated; n = 7 repetitions (native), 5 and 3 (WASM), a fresh session per repetition on the same store.
- **Hosts:** `store` = this adapter; `reference` = the engine's `referenceBlocks` over the whole graph, sent with every round (the harness's own comparison; its host time is mostly the serialization of the 10,000-node graph per round, so read its engine ms, never its host ms as an in-memory host). The in-memory host figure for comparison is `lens-latency-20261213.md` (Rust, synthetic 176,000-node graph, 21 rounds, 39.5 ms for the 3,000-member subtree); it is another graph and driver, so not a like-for-like.
- **Revision pinned:** every request carries the store's revision (25,206); the adapter reads each call under one transaction.

## Results (native engine, medians, `store-lens-latency-20261219-native.jsonl`)

Engine ms is the call's time minus the adapter's time. Host CPU ms is `process.cpuUsage` over the adapter calls of the phase; host wall ms is the same calls' wall time.

| case (members) | rounds | openScope engine ms | open host wall / CPU ms | firstScene ms | first lens ms (open + scene) | expandScope engine ms | expand host CPU ms | load (1 / 5 / 15 min) at start |
|---|--:|--:|--:|--:|--:|--:|--:|--|
| neighbourhood, 2 hops (40) | 3 | 6.4 | 3.8 / 3.8 | 5.7 | 15.8 | 5.1 | 1.4 | 23 / 14 / 14 |
| subtree small (401) | 2 | 12.4 | 12.6 / 12.4 | 72.7 | 103.6 | 11.8 | 2.4 | 23 / 15 / 14 |
| subtree (2,373) | 6 | 160.7 | 63.4 / 64.8 | 800.2 | 1035 | 35.7 | 2.3 | 26 / 15 / 14 |

The store file against a store in memory (`--db memory`), host CPU of the adapter calls only: 3.8 vs 4.0 ms, 12.4 vs 12.6 ms, 64.8 vs 64.4 ms. On this small, warm database the adapter's CPU time does not differ between the file and memory; the other phases (first lens 15.8 vs 15.8, 103.6 vs 120.2, 1035 vs 1215 ms) differ by amounts the load explains, so no statement is made about them. "First lens" is the median over the repetitions of each repetition's sum (open call including the host, plus the first scene), not the sum of the columns' medians, so the columns do not add up to it.

The same cases with the `reference` host (engine ms only, same runs): open 7.3, 13.9, 129.4 ms; scene 5.9, 205.7, 809.7 ms.

Spread of the engine's open time per repetition (min to max, ms; first repetition included): neighbourhood 4.0 to 59.4 (store file), 6.3 to 40.2 (memory), 5.1 to 11.8 (reference); small subtree 11.7 to 23.6, 14.3 to 41.9, 11.3 to 19.5; subtree 112 to 225, 140 to 185, 126 to 133. The medians of the three hosts are within these spreads and, under this load, I do not claim they are equal or different.

## Results (WASM engine, `store-lens-latency-20261219-wasm.jsonl`)

| case (members) | open engine ms | open host CPU ms | firstScene ms | first lens ms | instructions retired, whole process | same, `reference` host |
|---|--:|--:|--:|--:|--:|--:|
| neighbourhood (40), n = 5 | 15.0 | 6.9 | 40.5 | 51.4 | 10.83 G | 32.24 G |
| subtree small (401), n = 5 | 35.0 | 12.6 | 233.0 | 265.3 | 26.88 G | 44.14 G |
| subtree (2,373), n = 3 | 340.8 | 94.5 | 934.5 | 1453 | 44.58 G | 65.12 G |

Instructions retired (`/usr/bin/time -l`) cover the whole process: start of Node, the engine, parsing the graph (10,000 nodes) and loading the store, then the repetitions. The WASM counts are stable (two runs of the same case: 10,841,237,735 and 10,841,258,678). The fixed part of a process with no repetition is 4.13 G (WASM, subtree case; the native engine: 3.33 G, three runs 3.329 to 3.363 G). The store runs therefore executed about 6.7 G (neighbourhood, 5 reps), 22.8 G (small subtree, 5 reps) and 40.5 G (subtree, 3 reps) instructions in the repetitions, about 1.3, 4.6 and 13.5 G per repetition.

## What this says, and what it does not

- On this graph the store's part of the first lens is small: the adapter's CPU time is 3.8 ms for the 40-member neighbourhood (3 rounds), 12.4 ms for 401 members (2 rounds) and 64.8 ms for 2,373 members (6 rounds), against 15.8, 103.6 and 1,035 ms for the first lens. The layout (`firstScene`) is 36, 70 and 77 percent of it. The expansion's host CPU is 1.4 to 2.4 ms.
- The engine's open time is given with its spread above; the load's noise is larger than any difference between hosts that these runs could show.
- Not measured: a store whose pages are not cached (a cold file, a store on the network or a server database), scale (this graph has 10,000 nodes; the 176,000-node synthetic graph of the in-memory baseline was not loaded into SQLite), concurrent readers, the payload and the query paths against the store, and rendering. The numbers are for the SQLite adapter as the example has it (indexed SQL, `EXPLAIN QUERY PLAN` checked in `adapter.test.mjs`), not for a production store.

## Problems of the measurement, stated

- A first sweep (`store-lens-latency-20261219-native-niced.jsonl`: run under `nice`, 5 repetitions, load 14 to 20) shows the adapter's host wall time at 94 to 97 ms for the 3-round neighbourhood, against 3.8 ms in the kept run, and whole-process instruction counts of 18.2 G (neighbourhood) against 4.7 G in the kept run. I did not find the cause (the likely candidates are the lower priority under that load and busy-waiting in the native engine's threads; neither was tested). That sweep is kept as raw lines and is not used above. Native instruction counts are therefore not stable on this machine under load; the WASM counts are, and the CPU time of the adapter calls was added after that sweep.
- The 21 demand rounds of the 3,000-member case in `lens-latency-20261213.md` are 6 here: the cases are different (2,373 members of a code graph), and I did not check how the in-memory driver's open differs from `openScopeWith`.
- Wall times of the engine phases carry the machine's load (1-minute load 23 to 38 in the runs above); use ratios and CPU times, not single milliseconds.

Commands (from the repository root, with `benchmarks/datasets` linked to the datasets):

```
node packages/node/build.mjs                       # the native module
ARQLET_ENGINE=native node examples/e2e-store/lens-latency.mjs benchmarks/datasets/code-10000.json CASE --reps 7 --host store --db file
```

with CASE one of `neighbourhood`, `subtree-small`, `subtree`; `--host reference` for the comparison host, `--db memory` for a store in memory; wrap in `/usr/bin/time -l` for the instruction count.
