# Store baseline: read-through and write-through at 100k and 1M nodes (#452 step 3), 2026-12-08

**Indicative, not a clean series; no store comparison here is quiet-machine data.** The machine was shared and loaded: the 1-minute load average was 55 to 88 when the wait started (macOS system processes, not these runs; the 30-minute wait limit passed without it falling below 4), 17 at the start of the 100k series and 5 to 35 during the 1M series (per-line values are in the jsonl, `loadavg`). The machine also slept for about 6 hours during the 1M series (gap in the run log between GraphQLite and Relate), which inflates the wall time of whatever ran then. Timings are medians of single series on one machine; they rank orders of magnitude, not single percentages.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0); Node v24.21.0, Rust 1.99.0.
- Revision of the drivers: 9fda531 on branch `oracle-stores-452` (the meta lines say `treeClean: false`: only `benchmarks/eval/oracle-stores/summarize.py`, which the drivers do not use, was uncommitted).
- Arqlet: `node packages/node/build.mjs --profile release --features query` (release, thin LTO), engine 0.14.1, `@arqlet/node` native module, one session, view limit 400.
- Data: `benchmarks/eval/oracle-stores/lib.mjs`: N nodes (4 kinds, label `Node i`) and 1.5 N edges (3 kinds), endpoints uniform at random from mulberry32 seed 7; flat (no containment); seed nodes by mulberry32 seed 5; write plan by mulberry32 seed 11. Generated in memory by the driver; no dataset is stored. Mean degree 3, so k-hop contexts are small (k=2: about 10 nodes, k=5: 180 to 340).
- Driver: `benchmarks/eval/oracle-stores/run.mjs` (one process per store and size, `run-store.sh`; a memory process and a full process; 900 s limit per process), summary by `summarize.py`. Raw lines: `oracle-stores-20261208.jsonl`.
- Control: a process holding nothing after generating the graph (`store none`): 107.6 MB at 100k, 441.6 MB at 1M, resident, after garbage collection. "RSS minus control" is the store's share, but V8 does not return all pages, so the column is an estimate (a few tens of MB either way; one value is negative).

## Stores

| Store | Version | Licence | Source | Run |
|---|---|---|---|---|
| Arqlet model store + query layer (A) | 0.14.1 | MIT OR Apache-2.0 | this repository | yes |
| LadybugDB | `@ladybugdb/core` 0.23.1 | MIT (package LICENSE) | npm | yes |
| DuckDB (no index) | 2.0.1 (`@duckdb/node-api` 2.0.1-r.1) | MIT | npm | yes (plain SQL; primary keys only) |
| DuckDB + DuckPGQ (no index) | community extension `duckpgq`, build 7e300af593, `SET active_grammar_extensions` | MIT (repository LICENSE, DuckDB Foundation text, and the community-extension description, read 2026-12-09) | `INSTALL duckpgq FROM community` into `target/oracle-ext` | yes (SQL/PGQ `GRAPH_TABLE`) |
| Grafeo | `@grafeo-db/js` 0.6.2 (native binding) | Apache-2.0 (npm metadata and repository LICENSE, read 2026-12-09) | npm | yes |
| GraphQLite | pip `graphqlite` 0.12.0, extension binary loaded into `node:sqlite` (SQLite 3.53.4) | MIT (package metadata and repository LICENSE, read 2026-12-09) | pip, venv under `target/` | yes |
| Relate | crate `relate` 1.6.0, Rust 1.99 release, separate crate `relate-driver` behind a pipe | Apache-2.0 (crate LICENSE) | crates.io | yes |
| SQLite (relational floor) | 3.53.4 via `node:sqlite` of Node 24 | public domain | bundled | yes |
| Kuzu | | | | not evaluated, as agreed |

The licence texts of LadybugDB, DuckDB, Relate, DuckPGQ, GraphQLite and Grafeo (the last three read from their repositories on 2026-12-09, after the first fetch failed) contain no mention of benchmarks and no clause restricting publication. The npm, pip and extension packages of Grafeo, GraphQLite and DuckPGQ ship no licence file of their own; the repository files were read instead.

Deviations and caveats of the setup:

- LadybugDB's prebuilt module links `@rpath/libssl.3.dylib`, absent for arm64 here. The arm64 slices of the python.org framework's OpenSSL 3 (`libssl.3.dylib`, `libcrypto.3.dylib`) were copied to `target/oracle-libs` and found by `DYLD_FALLBACK_LIBRARY_PATH`. No system package was installed.
- GraphQLite: this machine's Python cannot load SQLite extensions, so the pip package is used only for its binary, loaded by `node:sqlite`. Bulk load writes into the extension's tables directly, as the package's own bulk path does (`graph/bulk.py`); queries and writes are Cypher through `SELECT cypher(...)`.
- Relate runs in a child process; every call includes a pipe round trip (median recorded in the load line as `pipeRoundTripMedianMs`). Its property index is label-scoped, so the shared case texts get the label `N` on anchor patterns for Relate only (identical answers, checked by hash).
- Plain DuckDB SQL needs an adjacency table (one recursive reference only); it is built at load and counted in load time and disk size.
- Durability differs and is not equalised: SQLite and GraphQLite WAL with `synchronous=NORMAL`; DuckDB and Ladybug persistent files; Grafeo and Relate in-memory without durability; Arqlet in-memory. Commit times are therefore not comparable as durable commit times.
- The cases use one node table or label `N` and one edge type `E` with `kind` as a property (identical for all Cypher stores). The `examples/cypher/` conformance cases were **not run** on the external stores: in those cases the kind is a label and the edge kind a type, which this layout does not model (Ladybug would need a table per kind). Instead the nine scale cases were cross-checked: every case that ran gave the same result hash as Arqlet at both sizes (no `!` below).
- Edges of `deleteEdge` writes are located by their endpoints in the external stores (the host knows them from the context), by id alone in Arqlet.
- **A's write numbers measure an engine gap, not the store.** A's session is a bounded import (`limit: 400`). Bounded snapshots are excluded from the in-place patch path: `patch/fast.rs` `detachable()` returns false when `full_graph` is set, and `edit_inner` sends them to `patch_deferred`, then `stage_bounded`, which is O(source). In addition `change` and `queryWrite apply:true` keep `self.snapshot.clone()` as the rollback copy, which breaks the `strong_count` condition of `detachable`, so they miss the in-place path in unbounded sessions too (read from the code, not measured). The 5 to 16 ms of #474 came from the `patch` op on an unbounded snapshot. A's write time is linear in the source (about 12 times from 100k to 1M: addNode 59 to 694 ms) and is not the engine's best path. A (`queryWrite apply:true`, scene returned for the bounded 400-node view of the whole graph) and C (a context session of the 2-hop context of seed 0, about 10 nodes) update different pictures, so the two are not a like-for-like comparison. A C-style variant for Arqlet (a small context session as the primary) was not measured.
- **Cold start of A.** A's load (`import`, first view) excludes the build of the query index, which lands in the first query: 316 ms for the first `point` at 1M (16 ms at 100k; `firstMs` of the case lines). The other stores build their indexes inside load. Add about 0.3 s to A's 7.4 s for the same footing.
- **DuckDB and DuckPGQ have no index** beyond the primary keys (ART indexes on `edges(source)` and `edges(target)` were not tried); every table and bullet says "no index". All query medians are warm (one first run, then the median of seven). Arqlet pays napi and JSON per query (the `query` op, answer parsed), the other stores run in-process (Relate over a pipe).
- **Load paths.** Grafeo: batch API (`batchCreateNodesWithProps`, `batchCreateEdges`, 50,000 per call). Relate: no bulk API found; Cypher `UNWIND` with list parameters in batches of 10,000, the edge step matching both ends by the `N(id)` index per row, which is presumably why its load takes 775 s at 1M (not investigated). LadybugDB and DuckDB: `COPY` from CSV (CSV write time included). SQLite and GraphQLite: prepared inserts in one transaction. Arqlet: the `import` op.
- Setup A has no operation that lays out a k-hop subset inside the full-graph session (ADR 0032 is not built). Its expand therefore reads the context by Cypher inside the engine and hands it to a context session like the other stores; the store part of A is the in-engine query.
- Expand parts: store = the store query (rows to a node and edge list); hand-over = sort, copy, `JSON.stringify` of the import request; layout = `session.text` (parse, import, layout, scene) plus parsing the answer; each expand opens a fresh session.
- At 100k the context of seed 0 had too few edges for the plan: `deleteEdge` ran 8 times and `addNode` 12 times (two deletions fell back to adds); at 1M each type ran 10 times.
- Not completed: GraphQLite at 1M hit the 900 s limit in the full run (no k=5 expand, no writes); Relate at 1M: `agg-degree-top` failed (the engine's 256 MB single-value limit); Relate's 1M load took 775 s in the full run (the memory run's 1,971,769 ms overlapped the machine's sleep and is not a measurement; recorded, moved on).

## Setup to reproduce

- `npm install` in `benchmarks/eval/oracle-stores/` (exact pins in `package.json`, lock file committed).
- GraphQLite: `python3 -m venv target/oracle-venv && target/oracle-venv/bin/pip install graphqlite==0.12.0`; `store-graphqlite.mjs` loads `target/oracle-venv/lib/python3.13/site-packages/graphqlite/graphqlite.dylib` (Python 3.13 venv path).
- DuckPGQ: `INSTALL duckpgq FROM community` with `SET extension_directory` to `target/oracle-ext` (build 7e300af593 for DuckDB v2.0.1); installed once by a probe, `store-duckpgq.mjs` only loads it.
- LadybugDB: the arm64 OpenSSL 3 libraries (`libssl.3.dylib`, `libcrypto.3.dylib`) from the python.org Python 3.13 framework (`/Library/Frameworks/Python.framework/Versions/3.13/lib/`) copied to `target/oracle-libs`; `run-store.sh` sets `DYLD_FALLBACK_LIBRARY_PATH` to it.
- Relate: `CARGO_TARGET_DIR=target/relate-driver cargo build --release` in `benchmarks/eval/oracle-stores/relate-driver/`.
- Arqlet: `node packages/node/build.mjs --profile release --features query`.
- Run: `sh benchmarks/eval/oracle-stores/run-store.sh STORE NODES OUTPREFIX 900` per store and size, serially; `python3 benchmarks/eval/oracle-stores/summarize.py results.jsonl`.

## Tables


### 100,000 nodes

Cold start and memory (memory run: load, then collect garbage, then read the resident size)

| store | load ms | disk MB | process RSS MB | RSS minus control MB | store child RSS MB | Arqlet heap MB |
|---|---|---|---|---|---|---|
| arqlet | 454 | - | 238 | 131 | - | 30.80 |
| sqlite | 329 | 16.38 | 129 | 21.00 | - | - |
| ladybug | 480 | 15.55 | 326 | 219 | - | - |
| grafeo | 493 | - | 312 | 204 | - | - |
| duckdb (no index) | 354 | 18.01 | 256 | 149 | - | - |
| duckpgq (no index) | 332 | 13.26 | 264 | 157 | - | - |
| graphqlite | 1,715 | 46.83 | 143 | 35.10 | - | - |
| relate | 2,655 | - | 136 | 28.70 | 406 | - |

Query latency, median ms (7 runs after one first run; seeded cases rotate over 7 seed nodes). `!` = result hash differs from Arqlet, `x` = not run or failed

| case | arqlet | sqlite | ladybug | grafeo | duckdb (no index) | duckpgq (no index) | graphqlite | relate |
|---|---|---|---|---|---|---|---|---|
| point | 0.057 | 0.006 | 0.148 | 0.056 | 0.342 | 0.363 | 0.078 | 0.053 |
| hop1 | 0.080 | 0.016 | 0.491 | 0.054 | 8.492 | 3.506 | 0.074 | 0.044 |
| hop2 | 0.077 | 0.026 | 0.780 | 0.055 | 8.432 | 32.897 | 0.163 | 0.076 |
| hop3 | 0.083 | 0.068 | 0.875 | 0.062 | 8.443 | 33.426 | 0.278 | 0.107 |
| typed2 | 0.075 | 0.003 | 0.597 | 0.059 | 3.379 | 3.900 | 8.829 | 0.047 |
| scan-filter | 10.293 | 3.646 | 2.900 | 1.524 | 1.275 | 1.339 | 43.363 | 46.777 |
| agg-node-kind | 0.040 | 15.574 | 1.227 | 5.956 | 0.460 | 0.509 | 50.280 | 3.882 |
| agg-edge-kind | 45.337 | 24.688 | 2.264 | 20.902 | 0.625 | 0.671 | 407 | 167 |
| agg-degree-top | 44.849 | 10.713 | 7.580 | 21.518 | 4.354 | 4.398 | 258 | 48.194 |

Read-through expand, median ms over 5 seeds: store / hand-over / Arqlet layout / total (context size nodes/edges)

| store | k=1 | k=2 | k=3 | k=5 |
|---|---|---|---|---|
| arqlet | 0.23 / 0.006 / 0.18 / **0.41** (4/3) | 0.27 / 0.006 / 0.43 / **0.70** (9/8) | 0.40 / 0.011 / 1.03 / **1.44** (24/23) | 3.94 / 0.080 / 11.28 / **15.30** (183/184) |
| sqlite | 0.05 / 0.006 / 0.23 / **0.29** (4/3) | 0.10 / 0.006 / 0.45 / **0.56** (9/8) | 0.23 / 0.010 / 1.11 / **1.35** (24/23) | 1.60 / 0.065 / 11.79 / **13.45** (183/184) |
| ladybug | 5.39 / 0.007 / 0.24 / **5.63** (4/3) | 5.53 / 0.006 / 0.46 / **6.00** (9/8) | 6.08 / 0.012 / 1.09 / **7.18** (24/23) | 10.85 / 0.084 / 11.87 / **22.81** (183/184) |
| grafeo | 0.18 / 0.008 / 0.21 / **0.39** (4/3) | 0.17 / 0.006 / 0.46 / **0.64** (9/8) | 0.24 / 0.011 / 1.15 / **1.41** (24/23) | 0.83 / 0.085 / 11.60 / **12.51** (183/184) |
| duckdb (no index) | 13.82 / 0.013 / 0.44 / **14.28** (4/3) | 15.40 / 0.019 / 0.73 / **16.14** (9/8) | 16.59 / 0.017 / 1.45 / **18.06** (24/23) | 29.49 / 0.065 / 12.41 / **41.96** (183/184) |
| duckpgq (no index) | 8.31 / 0.008 / 0.28 / **8.61** (4/3) | 38.83 / 0.019 / 0.68 / **39.56** (9/8) | 40.68 / 0.020 / 1.44 / **42.14** (24/23) | 53.19 / 0.080 / 12.42 / **65.68** (183/184) |
| graphqlite | 438 / 0.014 / 0.47 / **439** (4/3) | 572 / 0.017 / 0.78 / **573** (9/8) | 956 / 0.016 / 1.47 / **957** (24/23) | 5,262 / 0.117 / 17.92 / **5,272** (183/184) |
| relate | 0.19 / 0.006 / 0.21 / **0.39** (4/3) | 0.24 / 0.005 / 0.45 / **0.70** (9/8) | 0.36 / 0.010 / 1.16 / **1.53** (24/23) | 2.80 / 0.082 / 11.80 / **14.68** (183/184) |

Write-through, median ms per write (10 to 20 writes per type). B/C: store commit + describe (queryWrite apply:false) + apply (change, scene) = total. A: in-engine write on the whole-graph session (bounded 400-node view returned)

| store | write | commit | describe | apply | total |
|---|---|---|---|---|---|
| arqlet | addNode | in engine 58.66 | | | 58.66 |
| arqlet | addEdge | in engine 81.38 | | | 81.38 |
| arqlet | setProp | in engine 6.86 | | | 6.86 |
| arqlet | deleteEdge | in engine 160 | | | 160 |
| sqlite | addNode | 0.017 | 0.044 | 0.405 | 0.467 |
| sqlite | addEdge | 0.058 | 0.061 | 0.412 | 0.539 |
| sqlite | setProp | 0.013 | 0.044 | 0.093 | 0.152 |
| sqlite | deleteEdge | 0.031 | 0.060 | 0.369 | 0.459 |
| ladybug | addNode | 4.298 | 0.069 | 0.633 | 4.868 |
| ladybug | addEdge | 4.632 | 0.090 | 0.616 | 5.220 |
| ladybug | setProp | 4.395 | 0.064 | 0.135 | 4.576 |
| ladybug | deleteEdge | 5.789 | 0.073 | 0.535 | 6.391 |
| grafeo | addNode | 0.034 | 0.048 | 0.421 | 0.498 |
| grafeo | addEdge | 0.047 | 0.065 | 0.422 | 0.541 |
| grafeo | setProp | 0.043 | 0.046 | 0.098 | 0.188 |
| grafeo | deleteEdge | 0.061 | 0.053 | 0.360 | 0.484 |
| duckdb (no index) | addNode | 0.246 | 0.047 | 0.442 | 0.739 |
| duckdb (no index) | addEdge | 0.244 | 0.067 | 0.476 | 0.792 |
| duckdb (no index) | setProp | 0.273 | 0.050 | 0.101 | 0.421 |
| duckdb (no index) | deleteEdge | 0.322 | 0.057 | 0.416 | 0.795 |
| duckpgq (no index) | addNode | 0.247 | 0.049 | 0.444 | 0.748 |
| duckpgq (no index) | addEdge | 0.247 | 0.069 | 0.483 | 0.803 |
| duckpgq (no index) | setProp | 0.260 | 0.051 | 0.101 | 0.416 |
| duckpgq (no index) | deleteEdge | 0.335 | 0.056 | 0.404 | 0.806 |
| graphqlite | addNode | 0.084 | 0.052 | 0.489 | 0.628 |
| graphqlite | addEdge | 0.170 | 0.074 | 0.513 | 0.746 |
| graphqlite | setProp | 0.081 | 0.051 | 0.106 | 0.241 |
| graphqlite | deleteEdge | 0.291 | 0.060 | 0.463 | 0.816 |
| relate | addNode | 0.061 | 0.049 | 0.404 | 0.507 |
| relate | addEdge | 0.109 | 0.067 | 0.409 | 0.592 |
| relate | setProp | 0.082 | 0.044 | 0.095 | 0.222 |
| relate | deleteEdge | 0.106 | 0.054 | 0.369 | 0.528 |

1-minute load during these lines: min 5.8, max 30.0

### 1,000,000 nodes

Cold start and memory (memory run: load, then collect garbage, then read the resident size)

| store | load ms | disk MB | process RSS MB | RSS minus control MB | store child RSS MB | Arqlet heap MB |
|---|---|---|---|---|---|---|
| arqlet | 7,406 | - | 1,546 | 1,105 | - | 310 |
| sqlite | 3,533 | 177 | 487 | 45.20 | - | - |
| ladybug | 1,833 | 136 | 1,606 | 1,165 | - | - |
| grafeo | 5,879 | - | 1,385 | 944 | - | - |
| duckdb (no index) | 2,006 | 162 | 1,325 | 883 | - | - |
| duckpgq (no index) | 1,973 | 125 | 1,323 | 882 | - | - |
| graphqlite | 24,270 | 486 | 490 | 48.20 | - | - |
| relate | 1,971,769 | - | 344 | -97.30 | 3,280 | - |

Query latency, median ms (7 runs after one first run; seeded cases rotate over 7 seed nodes). `!` = result hash differs from Arqlet, `x` = not run or failed

| case | arqlet | sqlite | ladybug | grafeo | duckdb (no index) | duckpgq (no index) | graphqlite | relate |
|---|---|---|---|---|---|---|---|---|
| point | 0.057 | 0.008 | 0.152 | 0.060 | 0.373 | 0.409 | 0.080 | 0.071 |
| hop1 | 0.262 | 0.020 | 0.457 | 0.063 | 41.140 | 13.815 | 0.082 | 0.057 |
| hop2 | 0.270 | 0.035 | 0.781 | 0.065 | 41.001 | 247 | 0.169 | 0.089 |
| hop3 | 0.267 | 0.083 | 0.838 | 0.077 | 40.829 | 244 | 0.304 | 0.146 |
| typed2 | 0.255 | 0.003 | 0.626 | 0.080 | 5.844 | 6.246 | 0.105 | 0.043 |
| scan-filter | 104 | 38.896 | 6.207 | 16.480 | 2.575 | 2.568 | 455 | 433 |
| agg-node-kind | 0.041 | 172 | 4.833 | 61.723 | 0.775 | 0.824 | 529 | 12.225 |
| agg-edge-kind | 689 | 304 | 23.412 | 364 | 1.156 | 1.231 | 6,369 | 1,798 |
| agg-degree-top | 486 | 108 | 45.678 | 275 | 16.034 | 16.076 | 4,071 | x |

Read-through expand, median ms over 5 seeds: store / hand-over / Arqlet layout / total (context size nodes/edges)

| store | k=1 | k=2 | k=3 | k=5 |
|---|---|---|---|---|
| arqlet | 0.67 / 0.012 / 0.23 / **0.92** (3/2) | 0.69 / 0.009 / 0.47 / **1.17** (11/10) | 0.95 / 0.018 / 1.65 / **2.66** (37/36) | 12.81 / 0.167 / 28.11 / **41.08** (337/336) |
| sqlite | 0.07 / 0.009 / 0.20 / **0.28** (3/2) | 0.13 / 0.007 / 0.49 / **0.62** (11/10) | 0.36 / 0.015 / 1.90 / **2.34** (37/36) | 3.36 / 0.113 / 27.97 / **31.44** (337/336) |
| ladybug | 13.28 / 0.012 / 0.28 / **13.54** (3/2) | 14.96 / 0.015 / 0.65 / **15.62** (11/10) | 18.21 / 0.025 / 2.12 / **20.35** (37/36) | 31.46 / 0.200 / 28.75 / **60.41** (337/336) |
| grafeo | 0.21 / 0.010 / 0.24 / **0.46** (3/2) | 0.21 / 0.011 / 0.50 / **0.72** (11/10) | 0.34 / 0.018 / 1.76 / **2.12** (37/36) | 1.67 / 0.163 / 28.31 / **30.14** (337/336) |
| duckdb (no index) | 52.49 / 0.016 / 0.45 / **52.93** (3/2) | 55.71 / 0.021 / 0.76 / **56.46** (11/10) | 58.44 / 0.033 / 2.18 / **60.66** (37/36) | 81.89 / 0.152 / 28.73 / **111** (337/336) |
| duckpgq (no index) | 21.00 / 0.016 / 0.44 / **21.45** (3/2) | 258 / 0.019 / 0.74 / **259** (11/10) | 262 / 0.032 / 2.24 / **264** (37/36) | 285 / 0.153 / 28.88 / **314** (337/336) |
| graphqlite | 4,194 / 0.018 / 0.51 / **4,194** (3/2) | 6,533 / 0.016 / 0.78 / **6,534** (11/10) | 12,728 / 0.025 / 2.38 / **12,730** (37/36) | x |
| relate | 0.25 / 0.009 / 0.26 / **0.52** (3/2) | 0.32 / 0.008 / 0.52 / **0.85** (11/10) | 0.64 / 0.018 / 1.75 / **2.68** (37/36) | 7.31 / 0.278 / 26.51 / **34.10** (337/336) |

Write-through, median ms per write (10 to 20 writes per type). B/C: store commit + describe (queryWrite apply:false) + apply (change, scene) = total. A: in-engine write on the whole-graph session (bounded 400-node view returned)

| store | write | commit | describe | apply | total |
|---|---|---|---|---|---|
| arqlet | addNode | in engine 694 | | | 694 |
| arqlet | addEdge | in engine 943 | | | 943 |
| arqlet | setProp | in engine 53.20 | | | 53.20 |
| arqlet | deleteEdge | in engine 2,032 | | | 2,032 |
| sqlite | addNode | 0.013 | 0.047 | 0.541 | 0.598 |
| sqlite | addEdge | 0.055 | 0.067 | 0.563 | 0.686 |
| sqlite | setProp | 0.011 | 0.046 | 0.121 | 0.180 |
| sqlite | deleteEdge | 0.022 | 0.054 | 0.527 | 0.612 |
| ladybug | addNode | 4.368 | 0.065 | 0.735 | 5.049 |
| ladybug | addEdge | 4.585 | 0.083 | 0.809 | 5.381 |
| ladybug | setProp | 4.477 | 0.059 | 0.159 | 4.733 |
| ladybug | deleteEdge | 11.303 | 0.079 | 0.789 | 12.164 |
| grafeo | addNode | 0.036 | 0.050 | 0.566 | 0.644 |
| grafeo | addEdge | 0.045 | 0.069 | 0.576 | 0.710 |
| grafeo | setProp | 0.036 | 0.050 | 0.127 | 0.211 |
| grafeo | deleteEdge | 0.060 | 0.053 | 0.533 | 0.664 |
| duckdb (no index) | addNode | 0.248 | 0.050 | 0.670 | 0.964 |
| duckdb (no index) | addEdge | 0.237 | 0.074 | 0.701 | 1.019 |
| duckdb (no index) | setProp | 0.242 | 0.054 | 0.131 | 0.427 |
| duckdb (no index) | deleteEdge | 0.368 | 0.055 | 0.629 | 1.067 |
| duckpgq (no index) | addNode | 0.255 | 0.052 | 0.646 | 0.946 |
| duckpgq (no index) | addEdge | 0.240 | 0.076 | 0.688 | 1.011 |
| duckpgq (no index) | setProp | 0.254 | 0.051 | 0.131 | 0.435 |
| duckpgq (no index) | deleteEdge | 0.351 | 0.063 | 0.627 | 1.033 |
| graphqlite | addNode | x | x | x | x |
| graphqlite | addEdge | x | x | x | x |
| graphqlite | setProp | x | x | x | x |
| graphqlite | deleteEdge | x | x | x | x |
| relate | addNode | 0.074 | 0.048 | 0.540 | 0.658 |
| relate | addEdge | 0.117 | 0.070 | 0.566 | 0.751 |
| relate | setProp | 0.092 | 0.048 | 0.123 | 0.270 |
| relate | deleteEdge | 0.111 | 0.056 | 0.537 | 0.701 |

Failures and timeouts

- graphqlite (full): timeout  900

1-minute load during these lines: min 1.5, max 35.3

## Reading of the numbers (factual; the build-or-combine decision stays open, an ADR is a separate step)

Medians, 1M nodes unless stated, loaded machine (indicative).

- **Where Arqlet's own store is competitive.** Anchored point and traversal reads (point, 1 to 3 hops, typed two-hop) take 0.06 to 0.27 ms in Arqlet, in the same range as Grafeo (0.06 to 0.08), Relate (0.04 to 0.15), GraphQLite (0.08 to 0.3 at 1M; its typed two-hop is 8.8 ms at 100k and 0.1 ms at 1M) and SQLite (0.003 to 0.08), and 2 to 4 times faster than LadybugDB (0.15 to 0.84 ms). SQLite with an index and Grafeo are 4 to 10 times faster than Arqlet on the 1M hop cases (0.02 to 0.08 against 0.26 ms). DuckDB and DuckPGQ (no index) are slow on the hop cases (DuckDB 41 ms, DuckPGQ 14 to 247 ms); their point lookups (0.37 to 0.41 ms) and typed two-hop (5.8 to 6.2 ms) are not. A count by node kind is a kept index in Arqlet (0.04 ms), the fastest of all.
- **Where Arqlet's store is worse, by a lot.** Scans and full-graph aggregations: `scan-filter` 104 ms against 2.6 ms (DuckDB, 40 times), 6.2 (Ladybug), 16 (Grafeo), 39 (SQLite); `agg-edge-kind` 689 ms against 1.2 ms (DuckDB, about 600 times), 23 (Ladybug), 304 (SQLite), 364 (Grafeo); `agg-degree-top` 486 ms against 16 (DuckDB), 46 (Ladybug), 108 (SQLite), 275 (Grafeo). That is the expected pure-database result: a columnar engine wins scans and aggregations. (100k shows the same ratios.)
- **Load and memory at 1M.** Load: Ladybug 1.8 s, DuckDB 2.0 s, SQLite 3.5 s, Grafeo 5.9 s, Arqlet 7.4 s (import plus the first 400-node view; plus 0.3 s of query-index build that lands in its first query), GraphQLite 24 s, Relate 775 s (UNWIND batches; not a recommended way to load, no bulk path was found). Process resident size after load, garbage collected (control 442 MB): Arqlet 1.55 GB (the engine's own heap count is 310 MB; the rest is allocator and request residue of the native module in this process), LadybugDB 1.61 GB, Grafeo 1.39 GB, DuckDB 1.32 GB, SQLite 0.49 GB, GraphQLite 0.49 GB, Relate 3.28 GB (child process). On disk: SQLite 177 MB, DuckDB 162 MB, Ladybug 136 MB, DuckPGQ 125 MB, GraphQLite 486 MB. The double holding for B and C is the Arqlet context session: 0.1 MB for a 10-node context (`write-context` lines), so it is negligible next to the store; the cost of B and C is the store's own memory (0.5 to 3.3 GB at 1M) beside nothing else, while A holds the whole graph in the engine (heap 310 MB at 1M).
- **Read-through expand (k = 2, total store + hand-over + layout).** 100k: Arqlet 0.70 ms, SQLite 0.56, Grafeo 0.64, Relate 0.70, Ladybug 6.0, DuckDB 16, DuckPGQ 40, GraphQLite 573. 1M: Arqlet 1.17, SQLite 0.62, Grafeo 0.72, Relate 0.85, Ladybug 15.6, DuckDB 56, DuckPGQ 259, GraphQLite 6,534. The hand-over (copy and stringify) is 0.006 to 0.02 ms for contexts up to 40 nodes and 0.1 to 0.3 ms at 340 nodes; it is not a cost. The Arqlet layout part is the same for every store (0.2 to 0.5 ms at k=1 to 2, 28 ms at k=5, 340 nodes). For the fast stores (Arqlet, SQLite, Grafeo, Relate) the layout dominates the expand from k=3 on; for LadybugDB, DuckDB, DuckPGQ and GraphQLite the store part dominates at every k.
- **Write to the updated picture.** Arqlet in-engine (A) at 1M: add node 694 ms, add edge 943 ms, set property 53 ms, delete edge 2,032 ms (100k: 59, 81, 7, 160 ms). These numbers measure the engine gap described in the setup caveats (a bounded session misses the in-place path, and `change` and `queryWrite apply:true` keep a rollback copy that misses it in unbounded sessions too; O(source), linear: about 12 times from 100k to 1M), not the store and not the engine's best path (ADR 0039 prerequisites 1 and 5). C (store commit + Arqlet `queryWrite apply: false` + `change` on the context session): store commit 0.01 to 0.4 ms for SQLite, Grafeo, DuckDB, GraphQLite and Relate (not durable for Grafeo and Relate), 4.4 to 11 ms for Ladybug; Arqlet describe 0.05 to 0.07 ms and apply 0.1 to 0.8 ms; total per write at 1M 0.18 to 1.1 ms, or 4.7 to 12.2 ms with Ladybug. The Arqlet share of C does not depend on the store or the graph size (it works on the context); the picture it updates is the context, not the whole-graph 400-node view of A. The two are different pictures and not a like-for-like comparison; whether a C-style variant for Arqlet (a small context session as the primary) would avoid the gap was not measured.
- **Separation asked for.** Pure store cost (cases, load, commit) favours a columnar or indexed store for scans and aggregations (DuckDB, Ladybug), and SQLite, Grafeo and Relate for anchored reads; Arqlet is in the middle for anchored reads and last for scans and aggregations. The write-to-picture path is dominated by the Arqlet part (describe + apply, about 0.6 ms on a small context, independent of the store) in every case except LadybugDB (commit 4 to 11 ms) and for A at scale (0.05 to 2 s, the engine gap above).
- **Failures and gaps.** GraphQLite timed out at 1M (expand k=5 and writes missing); its anchored expand costs 4 to 13 s at 1M because of the var-length plus IN-list queries. Relate's `agg-degree-top` hit the engine's 256 MB value limit at 1M. DuckPGQ 2.0 needs `SET active_grammar_extensions`; its quantified path patterns cost 13 to 250 ms. `examples/cypher/` conformance cases not run on external stores (see above). Kuzu not evaluated. DuckPGQ, GraphQLite and Grafeo licence texts not read from their repositories.
- **Not claimed.** One machine, one graph family (flat, sparse, random, mean degree 3, no containment, no properties beyond kind and label), indicative load. No claim about denser graphs, hierarchies, other machines, or durable commit cost.
