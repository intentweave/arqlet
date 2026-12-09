# Query: the first path of a `LIMIT 1`, and the edges of a reach set through a path variable (#313)

Driver: the tests `limit_one_in_both_directions_stops_at_the_first_path_where_the_walk_runs_out_of_budget` and
`the_plain_spelling_of_the_edges_of_a_reach_set_is_as_cheap_as_unwind_r` in `crates/query-cypher/tests/first_path.rs`
(`cargo test --profile fast -p arqlet-query-cypher --test first_path -- --nocapture`). The step counts are the primary
evidence: they are deterministic and counted by `execute_counted`, the same on every machine. Wall clock times were not
recorded as a result (see the load below); a run of the whole file takes 13 s in the `fast` profile and 46 s in debug, most
of it the walks that run to their budget.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0.0). **Loaded**: load average 22 to 30 (other builds and agents on the
  shared machine) while the runs went. Build: `fast` profile. Revision: origin/main `7c00e6c` plus this branch (`query-traversal-313`).
- Limits: the defaults (20 000 000 steps, 2 000 000 rows). "Before" is the same pattern on the path walk, forced here by a
  condition that reads the list of edges (`WHERE size(r) >= 0`), which is also what the plan was before this change.
- Graphs (synthetic, seed 7, LCG in `u64`; no real data):
  - `funnel(5000)`: `n0` with 4 edges into a random blob of 5 000 nodes (8 out-edges each) and, as its last edge, a chain of
    6 edges to the target; 5 007 nodes, 40 011 edges. A depth-first walk from `n0` goes into the blob's subtrees first.
  - `random(30000, 6)`: 30 000 nodes, 6 random out-edges each (180 000 edges).

## `LIMIT 1` on a path in both directions

`MATCH p = (a {id: 'n0'})-[*1..8]-(b {id: 'n5006'}) RETURN p LIMIT 1` on `funnel(5000)`:

| plan | steps | answer |
|---|---|---|
| path walk (before) | 20 000 001 (budget) | limit error, no row |
| first path of a breadth-first search (after) | 85 050 | the 6-edge path |
| `shortestPath` on the same ends (reference) | 90 058 | length 6 |

The search costs about what `shortestPath` does (it also tests no second end node and reads off no other paths), 235 times fewer
steps than the budget the walk used up.

## Edges of a reach set in the plain spelling

`MATCH p = (a {id: 'n0'})-[*1..8]-(b) UNWIND relationships(p) AS e RETURN count(DISTINCT e) AS n` on `random(30000, 6)`:

| plan | steps | answer |
|---|---|---|
| path walk (before) | 20 000 001 (budget) | limit error |
| breadth-first reach of the edges (after, plain spelling) | 749 994 | the count |
| `UNWIND r AS e` spelling (#404), for reference | 749 994 | the same count |

The plain spelling and `UNWIND r` give the same count and the same steps (the projection of the path is not built).

## Where the answers are compared

On 600 random small graphs per property (cycles, self-loops, parallel edges, types, labels, directions, `min` 0 to 2, bounded
and unbounded): the row of `LIMIT 1` is one of the walk's rows, comes from the first start node the walk's first row comes
from, and has the fewest edges among the walk's paths from that start to nodes other than the start; the edges of the plain
spelling equal the walk's and `UNWIND r`'s (ids, counts, ordered pages). Oracle cases `path-37` to `path-39`.

## Not measured

Wall clock (load too high to say anything beyond the ratios above), WASM timings, other graph shapes, `LIMIT k` above 1.
