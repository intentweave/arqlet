# Query: variable-length step, breadth first against the path walk (#300, first part)

Driver: `crates/query/tests/traversal_bench.rs` (`cargo test --release -p arqlet-query --test traversal_bench -- --ignored --nocapture`).

- Graph: 20 000 nodes, 120 000 edges (6 per node on average), seeded pseudo-random multigraph (seed 7, LCG in u64), start node 0, one run per cell.
- Query: `MATCH (a {id: 0})-[*1..H]->(b) RETURN count(DISTINCT b)`, as a plan; "path observed" adds a filter that reads the list of edges, which keeps the walk.
- Machine: Apple Silicon Mac (macOS, Darwin 25.0.0), release build, **heavily loaded** (load average about 5 to 10, another compile running): wall clock, single run, noisy. Base for "before": origin/main `ef4daa9` with the same driver (its walk calls `edges_of` per step); "after": this branch.

| hops | before (walk) | after, path observed (walk on the adjacency) | after, `count(DISTINCT b)` (breadth first) | end nodes |
|---|---|---|---|---|
| 3 | 0.2 ms | 0.2 ms | 0.3 ms | 192 |
| 4 | 0.5 ms | 0.5 ms | 0.5 ms | 1114 |
| 5 | 1.8 ms | 2.0 ms | 1.5 ms | 5644 |
| 6 | 10.3 ms | 10.5 ms | 4.5 ms | 16304 |
| 7 | 62.1 ms | 59.2 ms | 7.1 ms | 19847 |
| 8 | 374.3 ms | 371.0 ms | 7.5 ms | 19952 |

Reading: the walk grows with the number of paths (about x6 per hop here); the breadth-first step with the nodes and edges reached. The adjacency alone does not change the walk's time measurably at this size (the in-memory `Random` store hands out slices cheaply anyway); a store that builds its `Vec` per call gains more. Not measured: 100k and 1M nodes, high-degree starts, unbounded `*`, PostgreSQL recursive CTE as reference (the issue asks for these).
