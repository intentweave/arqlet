# Query: breadth-first plan without ORDER BY (#405), partial answers after the expansion (#406)

Driver: `crates/query/tests/reach_ids_bench.rs`, two ignored tests:

```sh
cargo test --release -p arqlet-query --test reach_ids_bench -- --ignored --nocapture unsorted_and_late_budgets
cargo test --release -p arqlet-query --test reach_ids_bench -- --ignored --nocapture budget_between
```

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0), release build, **loaded**: load average 9 to 27 during the runs (other builds on the machine), so wall clock is noisy; use the row counts and error/answer, not the times.
- Before: origin/main `0f47a58` (`crates/query/src/exec.rs` of that revision, same driver). After: branch `query-405-406` on top of it.
- Graph: seeded pseudo-random multigraph (seed 7, LCG in `u64`, skewed targets), 200 000 nodes / 800 000 edges, ids `n<i>`. Default limits (20 000 000 steps, 2 000 000 rows) unless a budget is named. Plans built by hand as the front end lowers them.

## #405: `MATCH (a {id: 'n0'})-[*1..6]<dir>(b) RETURN DISTINCT id(b)`, with and without `ORDER BY id(b)`

| dir | spelling | before | after |
|---|---|---|---|
| in | ORDER BY | 193 657 rows, 228 ms | 193 657 rows, 509 ms (load) |
| in | no ORDER BY | row limit error after 5 034 539 steps (279 ms) | 193 657 rows, 324 ms |
| both | ORDER BY | 198 993 rows, 337 ms | 198 993 rows, 321 ms |
| both | no ORDER BY | work budget error after 20 000 001 steps (993 ms) | 198 993 rows, 240 ms |

The unsorted rows are the same set as the sorted ones (tests compare them with the walk on random multigraphs). Their order is the breadth-first one; it is not the walk's order.

## #406: `execute_partial` where the sort after the walk runs out of budget

Walk (the list of edges is read, so no breadth-first step), `RETURN DISTINCT id(b) ORDER BY id(b)`, start `n38` (rank 40 by in-degree), `*1..5`, in. `execute` answers from about S = 303 726 steps (bisection, 2 %). `execute_partial` at fractions of S:

| budget | before | after |
|---|---|---|
| 30 % of S | 39 475 rows, truncated | 39 475 rows, truncated |
| 35 % to 95 % of S | work budget error | 45 000 rows, complete: `truncated=false`, `exceededBudget=true` |
| 100 % of S | 45 000 rows, complete | 45 000 rows, complete |

The budget was run again after the answer fields changed (same machine, load average 3 to 9). Before, the budgets 35 % to 95 % failed with the step-limit error where 30 % had answered (a larger budget gave less). After, the rows grow with the budget. Here the expansion ends below 35 % of S and the sort and projection that follow need the rest.

`execute_partial` at 1M to 20M steps for the same kind of walk on the 200k graph with the top-degree start (in and both): the rows are the same before and after (in: 164 253, 184 776, then 192 503 from 4M; both: 154 601, 179 623, 192 418, then 192 784 from 6M); the times in the raw output differ with the load of the machine (before 0.3 to 1.6 s, after 0.3 to 4.3 s, load average 9 to 27) and are not a measurement of the cost of the new path. That cost is the copy of the expansion's rows held for a retry and, only when the rest runs out of budget, a bisection over the prefix (about log2 of the rows probes, each a run of the rest of the query).

## Not measured

Idle-machine times, WASM, 1M nodes, other degrees, the cost of the bisection on a large expansion.
