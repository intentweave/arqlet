# Query: the open findings of #411, batch 4 (and #424)

Driver: `crates/query-cypher/tests/findings_bench.rs` (not a CI test):
`cargo test --profile fast -p arqlet-query-cypher --test findings_bench -- --ignored --nocapture`
(`ARQLET_BENCH_ONLY=<text>` runs the lines whose name contains the text). The step counts are the evidence: the executor's
deterministic work counter (`execute_counted`), the same on every machine and platform. No wall-clock times are recorded: the
machine was heavily loaded (load average 130 to 150 while the runs went; Apple M3, 8 cores, macOS, `fast` profile).

- Revision: origin/main `a7af829` (before) and branch `query-findings-411b` (after).
- Graphs (synthetic, no real data): the cliff graph of the coverage tests (`MemStore::components`: components of 20 nodes, 2
  out-edges per node, types K and L, labels A and B, `w` = i mod 3) at 1 000 and 10 000 nodes; a seeded random graph (splitmix64 in
  `u64`, 3 out-edges per node, 100 000 nodes) for the first path.
- Limits: 5 000 000 steps for the cliff graphs (`budget` means it ran out; a walk over every path of a graph of 1 000 nodes
  already does), the default row limit raised to 2 000 000.
- "Before" for the `LIMIT` lines at 1 000 nodes is from the nightly coverage run of this machine before the change (15304 and
  119400 steps), the other "before" lines are from the same driver at `a7af829`.

## #424: a budget that runs out inside `EXISTS`

No step counts: an `overBudget: "answer"` run that ran out of budget inside an `EXISTS` was a limit error, so a budget of 118
steps failed where a budget of 5 answered a cut (the shrunk counterexample of the property test `exists_budget_is_not_monotone`).
Now the exhaustion is a cut like any other: the step that evaluates the `EXISTS` keeps the rows it found before, or a filter
after the first expansion keeps the longest prefix of the rows that fits (bisection, `tail_partial`; each probe starts as a run of
its own). Tests: the unit test `a_budget_that_runs_out_inside_an_exists_cuts_the_step_that_evaluates_it` (167 of 167 budgets from
9 to 299 answer, none an error, the count never falls as the budget grows), `exists_budget_is_not_monotone` (both budgets answer),
and the property `query_larger_budget_never_gives_fewer_rows` without its `EXISTS` exception.

## `OPTIONAL MATCH` then `UNWIND` of its list of edges

`MATCH (a:A) OPTIONAL MATCH p = (a)-[r:K|L*0..]->(b) UNWIND relationships(p) AS e RETURN DISTINCT e.id AS v ORDER BY v DESC SKIP 1 LIMIT 1`
(and `OPTIONAL MATCH (a)-[r:K|L*1..]->(b) UNWIND r AS e RETURN DISTINCT e.id`):

| query | nodes | before (path walk) | after (breadth-first reach of the edges) |
|---|---|---|---|
| `relationships(p)`, `*0..` | 1 000 | budget | 26 765 steps |
| `relationships(p)`, `*0..` | 10 000 | budget | 273 397 steps |
| `UNWIND r`, `*1..` | 1 000 | budget | 26 764 steps |
| `UNWIND r`, `*1..` | 10 000 | budget | 273 396 steps |

For reference `MATCH (a)-[r*0..]->(b) UNWIND r AS e RETURN DISTINCT e.id` costs 37 476 and 384 732 steps. The lowering writes the
`OPTIONAL MATCH` as the plain `MATCH` when the `UNWIND` right after it reads a list the pattern binds (a start that reaches
nothing has a null list, and `UNWIND null` gives no row, so the rows are the same). Oracle cases `path-40`, `path-41`, `path-45`.

## `LIMIT` that costs more than no `LIMIT`

A first-k run (`Run::rows_from`) runs the operations before a `LIMIT` with a cap on what each scan and expansion hands on and
grows the cap by four until the prefix holds enough rows or nothing was cut. A `LIMIT` that cannot be satisfied (`DISTINCT` and a
filter leave too few rows) ran every attempt and then the whole query. Now, once eight times the cap reaches the nodes of the
first scan, the run is the whole one.

| query (1 000 nodes) | no `LIMIT` | `LIMIT` before | `LIMIT` after |
|---|---|---|---|
| g188 `(a:A)<-[r:K*0..2]-(b:B) ... RETURN DISTINCT size(r) AS v` (LIMIT 3) | 7 670 | 15 304 | 8 085 |
| g299 `(a)-[r*2..3]->(b) WHERE NOT EXISTS { MATCH (b)<--() } RETURN DISTINCT b.id AS v` (LIMIT 1) | 59 660 | 119 400 | 119 400 (keeps the cap, see below) |

| query (10 000 nodes) | no `LIMIT` | `LIMIT` after |
|---|---|---|
| g188 | 77 783 | 109 068 |
| g299 | 600 142 | 849 227 (keeps the cap) |

A `LIMIT` that is satisfied early stops early as before: `LIMIT 5` of a walk with a filter 216 steps against 45 432 (1 000 nodes)
and 458 670 (10 000 nodes); `LIMIT 3` of `DISTINCT b.id` over `*1..3` 38 steps against 30 922 and 312 211. The family
`limit-is-a-prefix` of the coverage test now allows a quarter more steps than the query without `LIMIT` (plus 200). It is not zero: the attempts that stop at the cap are paid before the whole run. Its nightly allow line stays, for
the plans that keep the cap (g299 with `EXISTS`); g188 is within the bound again in the nightly tier. At 10 000 nodes g188 keeps
the cap in this driver (the count with the largest in-degree does not fit an eighth of its budget): 109 068 against 77 783.

The switch to the whole run is conditional, and where it does not apply the run keeps the cap (so it costs what it did before this
change, up to twice the query without `LIMIT`). `Run::whole_run_fits` says yes only when the operations before the `LIMIT` are the
first scan, expansions, node checks, `RETURN`/`WITH` projections, `DISTINCT` and `WHERE` without `EXISTS`, and the count (rows times
the largest degree of any node in the direction the expansion follows, which a hub cannot exceed; a variable-length step by the sum of its powers) is within an eighth of
the budget. Cartesian products (a second `MATCH` scan), `UNWIND` and `EXISTS` filters keep the cap: the count does not include
their work, and an uncapped `MATCH (a) MATCH (b) RETURN a.id, b.id LIMIT 1000` on 3 000 nodes builds 9M rows and runs into the row
limit. That is why the g299 line above (`NOT EXISTS`) is not improved, and the coverage test checks it against twice the query
without `LIMIT`. `crates/query-cypher/tests/limit_cost.rs` (`a_limit_over_work_the_estimate_does_not_count_keeps_the_cap`) pins
steps and rows of `origin/main` for these shapes on a ring and a star of 3 000 nodes (a hub of degree 2 999 beside an average
degree of 2); steps are equal to those of `origin/main`:

| query (3 000 nodes) | rows | steps |
|---|---|---|
| ring: `MATCH (a) MATCH (b) ... LIMIT 1000` | 1 000 | 6 000 |
| ring: `MATCH (a) MATCH (b) ... LIMIT 3000` | 3 000 | 15 000 |
| ring: `MATCH (a) UNWIND [500 items] AS x ... LIMIT 1000` | 1 000 | 2 002 000 |
| ring: `WHERE EXISTS { MATCH (b)-[]->()-[]->() } ... LIMIT 1000` | 1 000 | 14 000 |
| star: `(a)-[r]->(b)-[q]->(c) ... LIMIT 1000` | 1 000 | 8 000 |
| star: `(a)-[*1..3]->(b) ... LIMIT 1000` | 1 000 | 8 001 |

The maximum degree is read from the store once, at the moment the cap would switch (a read of each node's edges, not counted as steps).

## `LIMIT 1` first path from both ends

`MATCH p = (a {id: 'n7'})-[*]->(b {id: 'n99999'}) RETURN length(p) AS l LIMIT 1` on the random graph of 100 000 nodes:

| plan | steps |
|---|---|
| one-sided first path (before) | 78 751 |
| from both ends (after) | 1 051 |
| `shortestPath` on the same ends (reference) | 1 052 |

The end is the node the row binds, or the one node that `{id: ...}` names (one lookup). The test
`limit_one_between_two_named_nodes_is_searched_from_both_ends` runs three pairs in three directions and two spellings on 20 000
nodes: the same length as `shortestPath`, the same ends, and at least four times fewer steps than `one_sided_shortest_reference`.

## `WHERE` folding

`NOT`, `OR` and `XOR` of boolean constants are folded like `AND` (only when every operand is a literal after folding, so a term that
could be null or raise an error is never dropped). `crates/query-cypher/tests/folding.rs` runs 18 spellings of true and false in
eight positions (`MATCH`, `OPTIONAL MATCH`, `WITH`, under `AND`, `OR`, `XOR`, `NOT`) against the opaque `size([1]) = 1` on twelve
graphs (1 728 comparisons), and checks that a folded condition keeps the fast plan. Oracle cases `path-43`, `path-44`.

## Not fixed, and why

| finding | state | steps (1 000 / 10 000 nodes) |
|---|---|---|
| `min >= 2` without a depth bound | kept on the walk; the budget error now says what to do | budget / budget |
| `UNWIND r` after a filter on the end node | kept on the walk | budget / budget |

`min >= 2`: the end nodes of a trail of at least two edges that repeats no edge are, for the nodes at a distance of two or more, the
nodes a breadth-first search reaches (a shortest path is a trail). For a node one edge away and for the start itself the answer
depends on a second trail that avoids the first edge: one search per first edge of the start, so the cost is the degree of the
start times a search, per start. That is a different algorithm with its own semantics to verify (direction, types, properties,
`distinct_from`, closed trails), not a fix; the walk stays, and its budget error names the way out.

`UNWIND r` after an end filter: an edge belongs to the answer when some trail through it ends at a node that fits. Reaching its
far end is not enough: a walk that has to use an edge twice (back through a bridge) is no trail, so the set of edges is no
function of the nodes reached, and an exact answer is a search over trails. Not built.
