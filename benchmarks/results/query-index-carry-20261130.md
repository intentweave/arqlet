# Query index carried over a patch (#314, first part)

Indicative: the machine was not idle (load average about 3 at the start, other builds possible). Hardware: Apple M3 (macOS,
Darwin 25.0.0), release build (`cargo test --release`, thin LTO), revision: branch csr-314 on ef04cfd (before commit), driver
`crates/runtime/tests/query_store_bench.rs`, test `query_patch_bench`, seed 318 (graph of `query_store_bench`, no properties,
2.2 edges per node, 10 kinds), `QS_SIZES=200000,1000000 QS_RUNS=5` (the 50 000 row: `QS_RUNS=3`). p50 in ms.

A patch of k adds k nodes with one edge each and changes the kind of k nodes. "rebuild": the index is dropped before the patch
(what a patch did before this change); "carry": it is kept and carried over. The patch itself (stage, validation, layout of
the changed view) is the same work in both and dominates; only the first query after it differs.

| nodes | k | rebuild: patch + first query | carry: patch + first query |
|---|---|---|---|
| 50 000 | 1 | 66.8 + 8.05 | 68.8 + 0.08 |
| 50 000 | 100 | 68.3 + 8.04 | 69.2 + 0.08 |
| 50 000 | 1000 | 73.7 + 8.53 | 77.8 + 0.08 |
| 200 000 | 1 | 273.4 + 51.6 | 272.2 + 0.14 |
| 200 000 | 100 | 276.9 + 49.6 | 276.2 + 0.13 |
| 200 000 | 1000 | 274.6 + 50.7 | 285.1 + 0.14 |
| 1 000 000 | 1 | 1511.6 + 448.3 | 1553.3 + 0.35 |
| 1 000 000 | 100 | 1558.8 + 449.5 | 1527.5 + 0.45 |
| 1 000 000 | 1000 | 1499.1 + 444.9 | 1550.7 + 0.75 |

The first query after a patch goes from 8 / 50 / 448 ms (50k / 200k / 1M) to under 1 ms; the patch operation (1.5 s at 1M) is
now the cost, not the index. Differences of a few percent in the patch column are noise or the carry itself (up to about 10 ms at
k = 1000, not separated from the noise here).

Index memory (heap estimate difference at the first query): 130.6 bytes per node at 50k, 130.5 at 200k, 169.1 at 1M (the 1M
graph has more distinct hash slots per node; includes the id tables, label lists and both CSRs). Not measured: the same figure
at origin/main (the old layout used a `Vec<Vec<u32>>` per direction, 24 bytes per node each, and a 16-byte edge tuple).

Walks, after the patches (same session): anchored `*1..3` 0.08 ms (200k) and 0.25 ms (1M); undirected `*1..6` reachability 1.92 ms
and 0.62 ms (different start nodes' reach, so not comparable between sizes); anchored 1 hop 0.07 / 0.27 ms. No before figure: the executor's per-run adjacency is unchanged (it
is already proportional to the nodes a query touches at these sizes) and the CSR changes only how the store fills it.
