# Faster shortest paths (#429): one-sided against bidirectional

Measured 2026-12-09. Raw lines: `shortest-paths-20261209.jsonl` (one per measurement).

- **Machine:** Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0), rustc 1.99.0. **The machine was heavily loaded** by other jobs while this ran (load averages 24.6, 32.2, 37.3 at the start), so the times are noisy and mostly useful as ratios; **the steps are the executor's deterministic work counter and do not depend on the load**.
- **Build:** `--profile fast` (optimisation level of release, no LTO), test binary `crates/query-cypher/tests/shortest_bench.rs`, run with
  `ARQLET_BENCH_OUT=... cargo test --profile fast -p arqlet-query-cypher --test shortest_bench -- --ignored --nocapture`.
- **Revision:** branch `shortest-paths-429` on top of `172874b` (the head of #510). The tables below were measured with the working tree of commit `38dc632` (the changes of #429, not yet committed at the time). The review fixes of commit `0949ce2` (final code commit) do not change the steps: the whole sweep was run again on `0949ce2` and every step count of the tables is identical. The times are those of the first run; the chain rows are from the run on `0949ce2` (load averages 131 / 72 / 126 for the chain rows, 35 / 43 / 68 for the repeated sweep, whose times are in no table).
- **Graph:** seeded multigraph (splitmix64, seed 42), 3 out-edges per node to uniformly random targets (so self-loops and parallel edges occur), all edges one type, ids `n<i>`; an in-memory adjacency store with an id index. An expander: the distance between two nodes is about 8 to 11 edges undirected at these sizes.
- **Queries:** `MATCH p = shortestPath((a {id: 'n<a>'})-[*]-(b {id: 'n<b>'})) RETURN length(p)`, and `allShortestPaths`, undirected and `->`, 10 pairs per size (seed 7), unbounded `*`. Times are the sum over the 10 pairs, one run each (no warm-up, no repeats).
- **One-sided** is `one_sided_shortest_reference(true)`: the search of before (one search from the start per pair that stops at the level of the end, no groups). Work budget raised to 400M steps so it finishes. Same answers (row counts asserted equal).

## Point to point, 10 pairs

| nodes | direction | function | paths | steps one-sided | steps bidirectional | ratio | ms one-sided | ms bidirectional |
|---|---|---|---|---|---|---|---|---|
| 10 000 | both | shortestPath | 10 | 104 414 | 3 305 | 32x | 10.95 | 0.90 |
| 10 000 | both | allShortestPaths | 37 | 252 568 | 6 535 | 39x | 29.39 | 1.18 |
| 10 000 | out | shortestPath | 9 | 87 900 | 2 573 | 34x | 9.94 | 0.69 |
| 10 000 | out | allShortestPaths | 19 | 116 957 | 3 844 | 30x | 13.81 | 0.74 |
| 100 000 | both | shortestPath | 10 | 1 662 218 | 11 832 | 140x | 449.06 | 16.07 |
| 100 000 | both | allShortestPaths | 38 | 3 066 538 | 21 121 | 145x | 827.42 | 4.54 |
| 100 000 | out | shortestPath | 9 | 1 411 215 | 9 503 | 149x | 514.04 | 5.52 |
| 100 000 | out | allShortestPaths | 23 | 1 919 798 | 15 223 | 126x | 612.03 | 8.67 |
| 1 000 000 | both | shortestPath | 10 | 8 276 085 | 23 155 | 357x | 1446.69 | 12.90 |
| 1 000 000 | both | allShortestPaths | 22 | 15 333 473 | 37 559 | 408x | 3568.41 | 12.25 |
| 1 000 000 | out | shortestPath | 9 | 10 967 515 | 22 112 | 496x | 2376.57 | 19.39 |
| 1 000 000 | out | allShortestPaths | 25 | 13 891 990 | 32 941 | 421x | 3647.64 | 21.94 |

(`out`: one of the ten pairs has no path.) Steps include the two id seeks and the paths read off. The gain grows with the graph, as `b^d` against `2 b^(d/2)` says. On a grid, where the number of nodes within `d` grows with `d^2` and not with `b^d`, the gain is about 2 (`bidirectional.rs`: 100 x 100 grid, two nodes 40 columns apart: 6 144 steps against 12 192; corner to corner it is 1x, both searches cover the whole grid).

## Rows that share a start or an end (200 rows)

`UNWIND [200 ids] AS x MATCH (a {id: x}) MATCH (b {id: 'n<hub>'}) MATCH p = shortestPath((a)-[*]-(b))` (a batch of starts of one end), and `MATCH (a {id: 'n<hub>'}) UNWIND [200 ids] AS y MATCH (b {id: y}) MATCH p = shortestPath(...)` (one start, many ends). The one-sided column is the search per pair of before (not grouped); the other column is bidirectional per row, switching to one search for the group once the rows have cost twice the number of edges. Both columns include the new id seek per row (`MATCH (a {id: x})`); before it, each of the 200 rows also read every node (10 000 / 100 000 / 1 000 000 steps).

| nodes | shape | rows | steps one-sided | steps now | ms one-sided | ms now |
|---|---|---|---|---|---|---|
| 10 000 | 200 starts, one end | 200 | 1 690 008 | 61 082 | 175.8 | 7.4 |
| 10 000 | one start, 200 ends | 200 | 2 027 960 | 60 535 | 397.4 | 14.3 |
| 100 000 | 200 starts, one end | 200 | 16 408 791 | 187 368 | 2489.7 | 57.3 |
| 100 000 | one start, 200 ends | 200 | 22 728 524 | 187 263 | 1792.1 | 26.7 |
| 1 000 000 | 200 starts, one end | 200 | 202 430 731 | 518 475 | 38 062 | 185.7 |
| 1 000 000 | one start, 200 ends | 200 | 201 927 625 | 517 941 | 50 378 | 105.4 |

Here the per-row bidirectional searches cost less than twice the number of edges of the graph for 200 rows, so the group switch did not trigger at 100k and 1M (it did at 10k); the gain is the bidirectional search plus the id seek. The switch is covered by `bidirectional.rs` (400 ends of one start on 20 000 nodes: 208 219 steps, 7 431 219 one-sided per pair).

## The end given in `WHERE`

`MATCH p = shortestPath((a {id: 'n<a>'})-[*]-(b)) WHERE b.id = 'n<b>'` now pins `b`. The "before" column is the same query with `WHERE b.id IN ['n<b>']`, which the lowering does not turn into a seek: it is the plan the `=` spelling had (one search over everything the start reaches, the path built for every node, then the filter).

| nodes | steps before (free end, filter) | steps now | ms before | ms now |
|---|---|---|---|---|
| 10 000 | 409 614 | 486 | 28.34 | 0.27 |
| 100 000 | 4 835 361 | 941 | 195.56 | 0.24 |
| 1 000 000 | 56 693 541 | 2 276 | 7144.34 | 1.22 |

## Worst case: a path graph

A chain `n0 -> n1 -> ... -> n(N-1)`, from the first node to the last, `*..N` (an unbounded `*` would hit the hop limit of 64). Every search has to cover the whole way; meeting in the middle gains nothing, and costs nothing in steps (2 to 3 more). Steps only (times are within the noise of the load).

| nodes | direction | function | steps one-sided | steps bidirectional |
|---|---|---|---|---|
| 10 000 | both | shortestPath | 60 000 | 60 001 |
| 10 000 | both | allShortestPaths | 60 000 | 60 001 |
| 10 000 | out | shortestPath | 50 002 | 50 004 |
| 10 000 | out | allShortestPaths | 50 002 | 50 004 |
| 100 000 | both | shortestPath | 600 000 | 600 001 |
| 100 000 | both | allShortestPaths | 600 000 | 600 001 |
| 100 000 | out | shortestPath | 500 002 | 500 004 |
| 100 000 | out | allShortestPaths | 500 002 | 500 004 |

## Not measured

Direction-optimizing search, a distance index, graphs that are not expanders other than the 100 x 100 grid, the real Arqlet graphs, the browser (WASM) and any host other than this machine. One run per pair and heavy machine load: do not quote the times to more than their order of magnitude.
