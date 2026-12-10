# Storage adapter against PostgreSQL and Apache AGE: first measurements for ADR 0042 section 9, 2026-12-10

**Indicative; a local floor, not a prediction.** Every timing is the client-side wall time of a round trip from a Node client over the loopback socket to a container in a local VM (a local VM bridge, not the customer's network and not the customer's hardware). The figures are a floor for latency. The machine was shared: the 1-minute load average was 4.4 to 5.5 during the 100,000-node run and 5.5 to 26.8 (median 24) during the 1,000,000-node run, because other builds ran on the host (per-line values: `loadavg` in the jsonl). **The 1M figures are inflated by that load**, in the cases that touch much data (filters, large blocks, the big commits) probably by a factor of 2 to 6; an earlier development run of the same driver at a load of 3 to 7 gave visibly lower 1M numbers, but it was not kept as a file, so no such figure is cited here. The 100k run is the better series. A rerun on an idle machine was planned and not possible in the time (the load stayed above 20).

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 27.2.0); Node v24.21.0; Rust 1.99.0 (native module, release).
- Revision: base `a599c65f` (main); the driver files of this change were uncommitted when the measurement ran, so the lines say `treeClean: false` (the files this commit adds).
- VM: Colima (vz, aarch64), 4 CPUs, 8 GB (docker info: 8,308,289,536 bytes, Ubuntu 24.04.4).
- Image: `apache/age@sha256:cd6e62c12924b0e04f69f5f23326c94a55ac13e77a66c7594da1c4f4328a397d`; PostgreSQL 18.6 (Debian, aarch64), Apache AGE 1.8.0.
- PostgreSQL settings (image defaults, none changed): `shared_buffers` 128MB, `synchronous_commit` on, `fsync` on, `full_page_writes` on, `wal_level` replica, `max_wal_size` 1GB, `work_mem` 4MB, `effective_cache_size` 4GB, `jit` on, `max_parallel_workers_per_gather` 2. The commit timings are therefore durable commits (fsync on a VM disk).
- Client: `pg` (node-postgres) 8.23.1, MIT, installed under `target/age-eval` (git-ignored; not in any `package.json`).
- Arqlet: `node packages/node/build.mjs --profile release --features query`, engine 0.15.0, `@arqlet/node`, bounded import (`limit: 400`).
- Data: the graph of `benchmarks/eval/oracle-stores/lib.mjs` (seed 7; N nodes, 1.5 N edges, 4 node kinds, 3 edge kinds, flat, self-loops and parallel edges occur). `since` of edge i: `floor(next() * 1000)` from mulberry32 seed 13, so one value matches about 0.1 % of the edges. Seed nodes: mulberry32 seed 5 (24 seeds). Change plans: mulberry32 seed 11. Generated in memory; no dataset stored; no private data.
- Driver: `benchmarks/eval/storage-age/run.mjs`, run by `run.sh` (container started and removed by the script), summary by `summarize.py`. Raw lines: `storage-age-20261210.jsonl`.

## Licences

| Component | Version | Licence |
|---|---|---|
| PostgreSQL | 18.6 | PostgreSQL License |
| Apache AGE | 1.8.0 | Apache-2.0 |
| `pg` (node-postgres) | 8.23.1 | MIT (package metadata) |
| Docker image `apache/age` | digest above | contains the two above and Debian packages |

The licence texts were not read for publication clauses beyond the package metadata and the project statements above; nothing here is legal advice. No third-party code is copied into the repository; `pg` and the image are used at run time only.

## Setup notes and deviations

- **Schemas.** R: `nodes(id, kind, label, parent)`, `edges(id, kind, src, dst, since int)`, primary keys, indexes on `src` and `dst`. G: an AGE graph with one label per kind, node properties `id` and `label`, edge properties `id` and `since` (integer), btree indexes on the `id` property of every label, and on `start_id` and `end_id` of the edge labels (AGE creates none of these). No GIN index. Both databases also hold `revision(n)`, `changes(revision, seq, op, kind, id, ekind, src, dst, label, since)` and `requests(request_id primary key, revision)` (ADR 0042 section 8.3). No foreign keys.
- **Load.** `COPY` from generated files into the tables; G straight into the label tables with graphids computed by the driver. The CSV loader functions of AGE 1.8 were tried first on a small graph: they need numeric ids for the edge mapping, keep every property as a string (so `since` would not be an integer) and read below `/tmp/age` only. Load time is recorded below; it is not a gate.
- **loadScope** is the k-hop neighbourhood (undirected) of one seed; members, the edges between members, open ends (edges with exactly one member end), stubs (id, kind, label of the outside end) and boundary counts per member, direction and kind. One `REPEATABLE READ READ ONLY` transaction with the revision read. R: one multi-statement round trip, recursive SQL. G: two round trips (members by `-[*1..k]-`, then the adjacency statements with the member list). Directed patterns only for the adjacency: an EXPLAIN on a 100k test graph showed that AGE plans an undirected one-hop pattern as a join over all vertices and edges with an OR filter (estimated cost near 2e9). R and G returned the same counts for all 24 seeds at every k (table "agreement").
- **loadBlocks** in G is one Cypher query (`UNION ALL` of the out and in patterns), in R one SQL query; one row per (edge, id of the set at one end). A first version of the R query joined the far end through a CTE of the ids; PostgreSQL then estimated 1000 ids and read all nodes through a hash join. It was replaced by `= ANY(array)` before the series below.
- **commit** is three round trips in one transaction: `BEGIN`, the conditional revision update and the request row; the data; `COMMIT`. The time includes the JSON serialisation of the change, not the generation of the plan. R sends the change as one JSON parameter to one statement with data-modifying CTEs that also writes the change rows. G runs one Cypher statement per element (`MATCH ... WHERE id = ... CREATE / SET / DELETE`), plus one insert of the change rows (cascade rows of `DETACH DELETE` are not written in G). "Elements" counts the plan's adds, sets and removals; removing a node removes its edges in the store, so "change rows" can exceed it. Plans for 1, 100 and 10,000 elements draw their candidates from the part (below), the plan for 100,000 from the whole graph, so some picks fail and elements are slightly under the nominal size.
- **Part and diff.** The part is the first 15,000 edges and their endpoints (about 26,000 to 30,000 nodes), imported as a bounded session (limit 400). The same change is applied to it in memory, and the engine's `diff` (`apply: false`: derives the patch; `apply: true`: derives and applies), and the `patch` operation with the same change, are timed on fresh sessions (median of 5 and 3). The engine has no `since` on edges in the graph JSON, so the change of `since` is a change of `weight` (`since + 1`) there. "Reload of the part" is the read of the part's nodes and edges by id from R (two queries) that a diff path would need. The feed read is one query of the change table after the held revision; it is read right after the commit, so it returns exactly that commit's rows. Feed rows are not converted to a patch here.
- **Filter.** `since = 500` and `since > 998` (one value, 0.10 % and 0.09 to 0.10 %). R with and without `CREATE INDEX ... (since)`; G as Cypher, with and without a btree expression index on `since` per edge label (the `{since: 500}` map form is a containment test and does not use it); Arqlet's query layer on the same graph with the `since` payload set for every edge (`op: payload`), which has no edge-property seek and scans. "Plan uses it" comes from EXPLAIN.

## Not measured

- Item 6 (JSON against a columnar block): skipped; it is not cheap (it needs a columnar encoding that does not exist yet).
- The customer's hardware, network, graph size and rights filtering; concurrent readers under load; logical decoding or `LISTEN/NOTIFY` for `subscribe`; degrees as maintained columns (boundary counts here are computed by the query).
- Commit sizes above 100,000 elements; G commits above 100 elements (not attempted: 100 elements already take 0.1 to 0.5 s).
- Memory use of the server process (only the driver's resident size is recorded).

## Tables

### 100,000 nodes

Load (ms; sizes in MB)

| schema | copy nodes | copy edges | indexes | vacuum analyze | total | database MB | tables MB | indexes MB |
|---|---|---|---|---|---|---|---|---|
| R | 260 | 356 | 356 | 201 | 1,173 | 37.1 | 15.0 | 14.6 |
| G | 454 | 659 | 472 | 1,086 | 2,671 | 56.4 | 23.9 | 23.8 |

1. loadScope (24 seeds, one transaction, median and p90 of the second pass; first pass in brackets; round trips)

| k | schema | trips | median ms | p90 ms | max ms | first pass median / p90 | rows median | members | open ends |
|---|---|---|---|---|---|---|---|---|---|
| 1 | R | 1 | 0.74 | 0.81 | 0.87 | 0.80 / 0.92 | 24 | 3 | 5.5 |
| 1 | G | 2 | 2.42 | 2.86 | 2.97 | 2.72 / 3.25 | 24 | 3 | 5.5 |
| 2 | R | 1 | 0.83 | 1.10 | 1.19 | 0.89 / 1.28 | 65 | 9.5 | 16.5 |
| 2 | G | 2 | 3.38 | 15.18 | 15.73 | 3.62 / 15.68 | 65 | 9.5 | 16.5 |
| 3 | R | 1 | 1.30 | 2.29 | 2.70 | 1.44 / 2.54 | 187 | 26 | 48.5 |
| 3 | G | 2 | 15.80 | 21.74 | 27.32 | 17.13 / 24.89 | 187 | 26 | 48.5 |

agreement R vs G (seeds with differing counts): k=1: 0/24, k=2: 0/24, k=3: 0/24

2. loadBlocks (7 sets per size, second pass)

| ids | schema | median ms | p90 ms | first pass median ms | rows |
|---|---|---|---|---|---|
| 10 | R | 0.54 | 0.64 | 0.64 | 29 |
| 10 | G | 3.57 | 3.75 | 3.59 | 29 |
| 100 | R | 2.83 | 2.97 | 2.90 | 303 |
| 100 | G | 7.15 | 7.37 | 7.35 | 303 |
| 1000 | R | 19.37 | 20.18 | 18.93 | 3,027 |
| 1000 | G | 56.17 | 75.22 | 44.85 | 3,027 |

3. commit (one transaction; ms = client wall time of the three round trips, including the JSON of the change)

| schema | size | elements | change rows | result | total ms | begin + revision ms | data ms | commit ms | change KB | WAL KB |
|---|---|---|---|---|---|---|---|---|---|---|
| R | 1 | 1 | 1 | ok | 3.66 | 0.83 | 1.92 | 0.91 | 0 | 1 |
| R | 100 | 100 | 135 | ok | 3.25 | 0.34 | 2.35 | 0.54 | 5 | 58 |
| R | 10000 | 9948 | 13,182 | ok | 90.28 | 0.77 | 83.19 | 5.34 | 480 | 5,042 |
| R | 100000 | 98550 | 122,401 | ok | 922.99 | 0.41 | 902.13 | 6.50 | 4,925 | 49,856 |
| G | 1 | 1 | 1 | ok | 1.57 | 0.47 | 0.54 | 0.48 | 0 | 1 |
| G | 100 | 100 | 100 | ok | 107.88 | 0.38 | 106.70 | 0.71 | 19 | 63 |

Repeats of the small commits (20 each)

| schema | size | ok | median ms | p90 ms | max ms | data median ms | WAL KB median | WAL KB p90 |
|---|---|---|---|---|---|---|---|---|
| R | 1 | 20 | 1.23 | 1.55 | 1.84 | 0.67 | 1 | 1 |
| R | 100 | 20 | 2.60 | 2.88 | 3.12 | 1.92 | 49 | 55 |
| G | 1 | 20 | 0.88 | 1.16 | 1.32 | 0.29 | 1 | 1 |
| G | 100 | 20 | 176.23 | 271.63 | 283.45 | 160.48 | 63 | 69 |

Conflict (wrong expected revision, 7 runs) and a failure after the data statement

| schema | case | result | ms | nothing left behind |
|---|---|---|---|---|
| R | wrong revision | conflict | 2.14 | True |
| G | wrong revision | conflict | 2.36 | True |
| R | duplicate request id after the data statement | duplicate key value violates unique constraint "re | 30.71 | True |
| G | duplicate request id after the data statement | duplicate key value violates unique constraint "re | 238.51 | True |

Concurrency (R): long commit {'ok': True, 'ms': 159.217}; second writer with the same expected revision: {'ok': False, 'reason': 'conflict', 'waitedMs': 137.57}; reads during the long commit (ms): [3.341, 1.212, 1.384, 1.472, 1.13]

4. storeChangesSince (feed read after the commit) against diff of a part (engine)

| change elements | feed rows | feed first ms | feed median ms | feed KB (JSON) | diff (derive) ms | diff (apply) ms | patch apply ms | reload of the part ms (R) | part nodes / edges |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 1 | 0.41 | 0.25 | 0 | 17.07 | 36.26 | 19.74 | 80.98 | 25,935 / 15,000 |
| 100 | 135 | 1.29 | 0.52 | 18 | 17.53 | 47.81 | 29.99 | 75.64 | 25,936 / 15,000 |
| 10000 | 13182 | 14.11 | 13.52 | 1,813 | 23.44 | 72.43 | 50.50 | 84.76 | 25,946 / 15,016 |

Feed on G (1 and 100): 1: 0.32 ms (1 rows), 100: 0.39 ms (100 rows)

5. Edge-property filter (since = 500 and since > 998; median of 7 after one first run)

Matches: eq 149, range 129 of 150,000 edges (0.099 % and 0.086 %).

| store | case | index built | plan uses it | count | first ms | median ms | p90 ms |
|---|---|---|---|---|---|---|---|
| R | eq | no | no | 149 | 5.13 | 4.51 | 4.86 |
| G | eq | no | no | 149 | 17.00 | 16.01 | 16.38 |
| R | range | no | no | 129 | 4.48 | 4.41 | 4.52 |
| G | range | no | no | 129 | 24.60 | 20.16 | 28.73 |
| G | eqmap | no | no | 149 | 13.66 | 12.74 | 13.33 |
| R | eq | yes | yes | 149 | 0.76 | 0.26 | 0.30 |
| G | eq | yes | yes | 149 | 5.85 | 3.35 | 4 |
| R | range | yes | yes | 129 | 0.33 | 0.23 | 0.27 |
| G | range | yes | yes | 129 | 3.37 | 3.02 | 3.56 |
| G | eqmap | yes | no | 149 | 8.52 | 8.65 | 9.55 |
| Arqlet query | eq | no (scan) | no | 149 | 123.07 | 24.38 | 27.09 |
| Arqlet query | eqwhere | no (scan) | no | 149 | 44.55 | 34.61 | 43.56 |
| Arqlet query | range | no (scan) | no | 129 | 39.80 | 48.06 | 86.43 |

Index builds: R 151 ms, G 1,401 ms
Arqlet: import of the graph 1,075 ms, payload (since of every edge) 386 ms.
Driver process: resident 895.3 MB at the end, peak 895.3 MB.

### 1,000,000 nodes

Load (ms; sizes in MB)

| schema | copy nodes | copy edges | indexes | vacuum analyze | total | database MB | tables MB | indexes MB |
|---|---|---|---|---|---|---|---|---|
| R | 5,126 | 9,555 | 3,397 | 334 | 18,412 | 315.4 | 155.5 | 152.3 |
| G | 2,891 | 13,676 | 7,278 | 7,011 | 30,857 | 499.5 | 237.6 | 253.2 |

1. loadScope (24 seeds, one transaction, median and p90 of the second pass; first pass in brackets; round trips)

| k | schema | trips | median ms | p90 ms | max ms | first pass median / p90 | rows median | members | open ends |
|---|---|---|---|---|---|---|---|---|---|
| 1 | R | 1 | 2.75 | 3.41 | 3.56 | 3.76 / 4.79 | 32 | 4 | 8.5 |
| 1 | G | 2 | 10.34 | 12.61 | 31.50 | 11.10 / 13.06 | 32 | 4 | 8.5 |
| 2 | R | 1 | 3.52 | 4.37 | 4.97 | 6.31 / 9.96 | 96 | 12.5 | 24 |
| 2 | G | 2 | 12.52 | 50.88 | 98.85 | 17.23 / 51.12 | 96 | 12.5 | 24 |
| 3 | R | 1 | 4.26 | 6.08 | 8.06 | 7.46 / 12.59 | 274 | 37.5 | 72.5 |
| 3 | G | 2 | 67.93 | 123.22 | 177.66 | 60.78 / 81.75 | 274 | 37.5 | 72.5 |

agreement R vs G (seeds with differing counts): k=1: 0/24, k=2: 0/24, k=3: 0/24

2. loadBlocks (7 sets per size, second pass)

| ids | schema | median ms | p90 ms | first pass median ms | rows |
|---|---|---|---|---|---|
| 10 | R | 2.06 | 7.49 | 4.56 | 30 |
| 10 | G | 12.02 | 13.43 | 11.68 | 30 |
| 100 | R | 18.20 | 82.79 | 20.01 | 311 |
| 100 | G | 40.30 | 46.59 | 55.70 | 311 |
| 1000 | R | 103.37 | 158.61 | 115.69 | 3,017 |
| 1000 | G | 290.96 | 341.57 | 254.76 | 3,017 |

3. commit (one transaction; ms = client wall time of the three round trips, including the JSON of the change)

| schema | size | elements | change rows | result | total ms | begin + revision ms | data ms | commit ms | change KB | WAL KB |
|---|---|---|---|---|---|---|---|---|---|---|
| R | 1 | 1 | 1 | ok | 14.75 | 6.11 | 6.45 | 2.19 | 0 | 31 |
| R | 100 | 100 | 121 | ok | 19.69 | 1.74 | 13.39 | 4.51 | 5 | 1,456 |
| R | 10000 | 9949 | 13,241 | ok | 613.08 | 1.18 | 580.37 | 28.22 | 489 | 88,957 |
| R | 100000 | 99864 | 124,681 | ok | 3,951.23 | 1.58 | 3,879.23 | 37 | 5,095 | 369,090 |
| G | 1 | 1 | 1 | ok | 7.14 | 2.36 | 2.71 | 1.84 | 0 | 15 |
| G | 100 | 100 | 100 | ok | 753.96 | 1.23 | 750.01 | 2.52 | 19 | 1,696 |

Repeats of the small commits (20 each)

| schema | size | ok | median ms | p90 ms | max ms | data median ms | WAL KB median | WAL KB p90 |
|---|---|---|---|---|---|---|---|---|
| R | 1 | 20 | 5.69 | 7.35 | 15.07 | 2.83 | 1 | 1 |
| R | 100 | 20 | 12.65 | 15.53 | 19.40 | 8.67 | 165 | 222 |
| G | 1 | 20 | 3.99 | 6.14 | 9.23 | 1.28 | 1 | 9 |
| G | 100 | 20 | 514.52 | 630.50 | 645.14 | 510.40 | 2,131 | 2,358 |

Conflict (wrong expected revision, 7 runs) and a failure after the data statement

| schema | case | result | ms | nothing left behind |
|---|---|---|---|---|
| R | wrong revision | conflict | 2.29 | True |
| G | wrong revision | conflict | 2.43 | True |
| R | duplicate request id after the data statement | duplicate key value violates unique constraint "re | 94.01 | True |
| G | duplicate request id after the data statement | duplicate key value violates unique constraint "re | 624.62 | True |

Concurrency (R): long commit {'ok': True, 'ms': 285.487}; second writer with the same expected revision: {'ok': False, 'reason': 'conflict', 'waitedMs': 260.234}; reads during the long commit (ms): [4.861, 1.308, 1.214, 1.364, 1.421]

4. storeChangesSince (feed read after the commit) against diff of a part (engine)

| change elements | feed rows | feed first ms | feed median ms | feed KB (JSON) | diff (derive) ms | diff (apply) ms | patch apply ms | reload of the part ms (R) | part nodes / edges |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 1 | 2.25 | 1.03 | 0 | 29.81 | 49.87 | 24.30 | 507.44 | 29,554 / 15,000 |
| 100 | 121 | 2.31 | 1.57 | 16 | 28.05 | 63.42 | 41.22 | 423.09 | 29,555 / 15,000 |
| 10000 | 13241 | 34.50 | 34.98 | 1,840 | 37.72 | 97.70 | 69.65 | 283.00 | 29,565 / 15,018 |

Feed on G (1 and 100): 1: 1.36 ms (1 rows), 100: 1.72 ms (100 rows)

5. Edge-property filter (since = 500 and since > 998; median of 7 after one first run)

Matches: eq 1,581, range 1,487 of 1,500,000 edges (0.105 % and 0.099 %).

| store | case | index built | plan uses it | count | first ms | median ms | p90 ms |
|---|---|---|---|---|---|---|---|
| R | eq | no | no | 1,581 | 61.31 | 131.91 | 358.34 |
| G | eq | no | no | 1,581 | 830.43 | 744.59 | 814.24 |
| R | range | no | no | 1,487 | 128.76 | 121.89 | 148.12 |
| G | range | no | no | 1,487 | 977.88 | 877.93 | 1,044.77 |
| G | eqmap | no | no | 1,581 | 236.95 | 184.30 | 249.47 |
| R | eq | yes | yes | 1,581 | 2.39 | 1.22 | 1.48 |
| G | eq | yes | yes | 1,581 | 24.83 | 21.79 | 27.92 |
| R | range | yes | yes | 1,487 | 1.39 | 1.16 | 1.46 |
| G | range | yes | yes | 1,487 | 35.68 | 19.97 | 23.47 |
| G | eqmap | yes | no | 1,581 | 96.19 | 142.88 | 167.83 |
| Arqlet query | eq | no (scan) | no | 1,581 | 2,700.34 | 490.30 | 613.31 |
| Arqlet query | eqwhere | no (scan) | no | 1,581 | 727.55 | 657.71 | 1,008.83 |
| Arqlet query | range | no (scan) | no | 1,487 | 1,085.44 | 1,132.67 | 1,342.81 |

Index builds: R 996 ms, G 4,840 ms
Arqlet: import of the graph 20,397 ms, payload (since of every edge) 4,062 ms.
Driver process: resident 1273.1 MB at the end, peak 2002.7 MB.


## Caveats

- Local VM bridge, one client, one connection per role, warm caches (the data fits in memory: 37 to 56 MB at 100k, 315 to 500 MB at 1M against a 128 MB `shared_buffers` and 8 GB VM). Cold-cache and customer-network figures will be higher.
- Medians of single series; the first pass of each scope and blocks series is listed beside the second. Commit sizes 100 and 10,000 and 100,000 were measured once (the series changes the data); sizes 1 and 100 were also repeated 20 times. The first commit in a fresh database is slower (cold start: 9 ms at 100k, 15 ms at 1M against a median of about 1 to 6 ms).
- WAL volume depends on checkpoint timing (full-page images after a checkpoint): 100 elements wrote 49 to 58 KB at 100k and 165 KB median (up to 1.5 MB in the first run) at 1M.
- The 1M series ran at load 5 to 27 (see above); its scope, blocks, commit and filter figures overstate what the same setup does on an idle machine.
- G and R are not equal in effort: G's scope is two round trips and uses variable-length Cypher; R's is one statement. Their answers have equal counts, not equal bytes.
- The comparison of the feed with `diff` is between a store read and an engine operation on a part of fixed size (about 15,000 edges), not between two ways of reaching the same session state; the feed's read is followed by a patch application, the diff path by a reload of the part (both are in the table, the conversion of feed rows to a patch is not).
- The 100,000-element R change ran with a 1 GB `max_wal_size`: it wrote 50 MB (100k) and 369 MB (1M) of WAL in one transaction without failing; other values of `max_wal_size` and replication were not tried.

## What this says for ADR 0042

Each statement is limited to this file (local, one client, single series).

- **The contract's reads are cheap on a local store.** `loadScope` for a 1 to 3 hop context (3 to 40 members, 24 to 270 rows) took 0.7 to 1.3 ms median in R at 100k (2.8 to 4.3 ms in the loaded 1M run); in G 2.4 to 15.8 ms at 100k (10 to 68 ms in the loaded 1M run). A block of 1,000 ids' adjacency took 19 ms (R) and 56 ms (G) at 100k. The 1M figures are 3 to 5 times higher, which this file cannot separate into the effect of N and the effect of the load. Round-trip latency to the customer's database will dominate these figures; the number of round trips per demand (1 for R, 2 for G here, plus transaction control) is the part the adapter design decides.
- **The conditional revision update works as sketched.** A wrong expected revision gave a conflict (row count 0) and left nothing behind (counts of nodes, edges, changes, requests and the revision unchanged, in R and G). A unique violation on the request id after the data statement rolled the whole change back. With two writers, the second waited for the first (a 10,000-element commit holding the revision row for about 160 ms at 100k), then conflicted; reads were not blocked. The revision row serialises all writers for the length of the transaction: a 100,000-element change held it for about 0.9 s at 100k and about 4 s in the loaded 1M run, so `maxChangeBytes` should be set for the writer's tolerance, not for the database's. Nothing failed or degraded up to 100,000 elements (5 MB of JSON, 50 to 370 MB of WAL).
- **R writes are cheap, AGE writes are not.** A 100-element change took 2 to 3 ms in R and 100 to 180 ms in G at 100k (0.5 s at 1M under load), because AGE has one Cypher statement per element. If AGE is the store, the adapter either accepts that (small interactive changes) or writes the data tables directly for bulk changes. Per-element Cypher is not a candidate for the batch writer of ADR 0041.
- **`storeChangesSince` costs what the change costs, `diff` what the part costs.** The feed read was 0.25 to 0.5 ms for 1 and 100 elements and 13 to 14 ms for about 13,000 change rows (1.8 MB of JSON) at 100k; at the loaded 1M 1.0 to 35 ms. The engine's `diff` of a 15,000-edge part took 17 to 23 ms (derive) and 36 to 72 ms (derive and apply) at 100k, whatever the change size; applying the same change as a patch took 20 to 50 ms. The reload of the part from R took 75 to 85 ms at 100k (280 to 510 ms in the loaded 1M run). For these parts the feed read is about 35 to 70 times cheaper than deriving the change (90 to 145 times against derive and apply) for 1 and 100 elements; at 10,000 elements it is only about 2 times cheaper (13.5 against 23 ms). This supports `storeChangesSince` as the first step of section 5 and `diff` as the fallback, but the comparison does not include converting feed rows into a patch.
- **Edge-property filters need an index in the store and an edge-property seek in the query layer (#539).** Medians from the filter tables (eq and range; `eqmap` is G's map form `{since: X}`, which never used the index). At 100k (150,000 edges): R 4.4 to 4.5 ms without an index and 0.23 to 0.26 ms with one; G 16 to 20 ms without (12.7 ms for `eqmap`) and 3.0 to 3.4 ms with a btree expression index (8.7 ms for `eqmap`); Arqlet's query layer scanned in 24 to 48 ms. In the loaded 1M run (1.5 million edges): R 122 to 132 ms without and 1.2 ms with; G 745 to 878 ms without (184 ms for `eqmap`) and 20 to 22 ms with (143 ms for `eqmap`); Arqlet 490 ms to 1.1 s. The Arqlet scan is the baseline for #539. A pushdown of edge-property predicates to the store is worth far more than a faster scan in the engine.
- **R against G.** R is faster in every read and about 70 times faster in 100-element writes (at 100k), at about 65 % of G's size on disk. AGE's advantage is the Cypher text and a graph-shaped model, not speed: its undirected patterns and variable-length paths needed care (directed patterns, explicit indexes on `id`, `start_id`, `end_id`), its CSV loader was unusable for typed properties, and its planner does not use an index for the map form. If the customer already runs AGE, the adapter works; if not, plain tables (R) are the cheaper store for this contract.
- **Not answered here:** the size of a `change` at which one transaction becomes a problem at the customer's scale (only that 100,000 elements, 5 MB, was fine here), cold-cache and network latency, boundary counts as a maintained column, and the JSON-against-columnar question.
