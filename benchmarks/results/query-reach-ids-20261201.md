# Query: breadth-first end nodes for returned ids, partial answers at the step limit (#351)

Driver: `crates/query/tests/reach_ids_bench.rs` (`cargo test --release -p arqlet-query --test reach_ids_bench -- --ignored --nocapture`).

- Graph: seeded pseudo-random multigraph (seed 7, LCG in u64, targets skewed so some nodes have a high degree), string ids `n<i>`, 4 edges per node on average: 200 000 nodes / 800 000 edges and 1 000 000 nodes / 4 000 000 edges.
- Queries (plans built by hand as the front end lowers them), default limits (20 000 000 steps, 2 000 000 rows): `MATCH (a {id: $start})-[*1..6]<dir>(b)` followed by `RETURN DISTINCT id(b) AS i ORDER BY i` (ids), `WITH id(b) AS i ORDER BY i RETURN collect(DISTINCT i)` (collect), `RETURN count(DISTINCT id(b))` (count). Starts: the two nodes of highest degree in the direction (`out`, `in`, `both`). One run per cell.
- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0), release build, **loaded**: load average 6.5 to 12 while the runs went (other builds on the machine), so wall clock is noisy. Before: origin/main `7d676f8` with the same driver (without the partial-answer part); after: this branch (`reach-351`, on top of `7d676f8`).

## Before and after (wall clock, one run each)

| nodes | dir | start (degree) | query | before | after |
|---|---|---|---|---|---|
| 200k | in | n0 (1759) | ids | row limit error after 5.2 M steps (257 ms), no rows | 193 657 ids in 214 ms |
| 200k | in | n0 (1759) | collect | row limit error (244 ms) | 193 657 ids in 183 ms |
| 200k | in | n0 (1759) | count | 193 657 in 102 ms | 193 657 in 90 ms |
| 200k | both | n0 (1760) | ids | work budget error after 20 M steps (1913 ms) | 198 993 ids in 321 ms |
| 200k | both | n0 (1760) | collect | work budget error (1638 ms) | 198 993 ids in 304 ms |
| 200k | both | n0 (1760) | count | 198 993 in 443 ms | 198 993 in 207 ms |
| 200k | both | n1 (755) | ids | work budget error (1557 ms) | 198 992 ids in 315 ms |
| 200k | in | n1 (750) | ids | 181 083 ids in 453 ms | 181 083 ids in 188 ms |
| 200k | out | n171829 (15) | ids | 15 592 ids in 15 ms | 15 592 ids in 13 ms |
| 1M | in | n0 (3895) | ids | row limit error after 11.4 M steps (1398 ms) | 926 314 ids in 1343 ms |
| 1M | in | n1 (1630) | ids | row limit error after 5.5 M steps (326 ms) | 801 145 ids in 1029 ms |
| 1M | both | n0 (3898) | ids | work budget error (945 ms) | 995 191 ids in 2295 ms |
| 1M | both | n1 (1635) | ids | work budget error (912 ms) | 995 180 ids in 2265 ms |
| 1M | out | n239509 (18) | ids | 24 672 ids in 46 ms | 24 672 ids in 21 ms |
| 1M | in/both | n0, n1 | count | 801 145 to 995 191 in 0.4 to 1.5 s | the same, 0.4 to 1.4 s (that path is unchanged) |

The `collect` form at 1M nodes with 800 000 or more ids stops with the value limit (a list over 16 MiB) before and after; the ids query does not collect. Where the old plan finished (low out-degree starts, 6 hops), the rows are the same ones and the times are within the noise. The answers of every cell that finished before are equal to the ones after (the rows of the id query are compared in the tests, on random multigraphs, not by this driver).

## Partial answers (`execute_partial`, the path observed so the walk runs; default limits)

| nodes | dir | start | before | after |
|---|---|---|---|---|
| 200k | in | n0 | row limit error | 192 503 rows, truncated, 2.6 s |
| 200k | both | n0 | work budget error | 192 784 rows, truncated, 3.3 s |
| 1M | in | n0 | row limit error | 772 946 rows, truncated, 4.1 s |
| 1M | both | n0 | row limit error | 709 355 rows, truncated, 3.1 s |

A walk's partial rows are those of its first paths (depth first, not the nearest end nodes); the breadth-first step's are the nearest end nodes first. Without the opt-in the answer is the error, as before.

## Not measured

PostgreSQL recursive CTE as reference, unbounded `*`, WASM timings, other degrees, `min` above 1. One run per cell on a loaded machine: use the ratios (before error against after answer) rather than the single times.
