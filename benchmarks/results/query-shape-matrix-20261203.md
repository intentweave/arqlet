# Query shape matrix (#411, step 2)

Every supported shape of a traversal and 39 other shapes, over four synthetic graph shapes at two sizes, through the operation
`query` of a resident session. Per cell: the plan (the text of `explain`, step 1 of the epic), the steps of the run
(deterministic: the primary measure), the rows, the time (indicative only) and the error if a limit stopped the query. Nothing
here is a performance claim: the steps are exact, the times are of a shared machine.

- **Machine:** Apple M3, 8 cores, 16 GiB, macOS (Darwin 25.0.0). Shared with a layout measurement and other work: load average
  between 5 and 11 during the runs, so every time below is indicative and none is used for a conclusion.
- **Revision:** `0d230ec` (main) plus the change of this commit (`explain`, `execute_counted`, the matrix test).
- **Build:** `cargo test --profile fast` (the optimisation level of `release`, no LTO), built with `-j 2`; the test binary was run
  directly.
- **Command:** `QM_OUT=benchmarks/results/query-shape-matrix-20261203.jsonl QM_SIZES=10000,200000 <test binary> query_shape_matrix --ignored --nocapture`
  (source: `crates/runtime/tests/query_shape_matrix.rs`; the table below is made by `python3 benchmarks/query_shape_matrix_summary.py
  benchmarks/results/query-shape-matrix-20261203.jsonl`). Default limits: 20 000 000 steps, 2 000 000 rows, 64 hops.
- **Graphs** (seed 411, splitmix64, integer arithmetic only, so every platform builds the same graph): `tree` (branching 3, parent
  to child), `sparse` (2 random edges per node), `hub` (8 hubs; every other node points to a hub and a random node, each hub points
  back to its leaves; the hubs form a ring), `chain` (one path through every node). 10 000 and 200 000 nodes (edges: tree n-1,
  sparse 2n, hub about 3n, chain n-1). Kinds `k0`..`k3`, payload `score` 0..9 and `tag` on every node, `w` 0..3 on every edge. The
  start node is `n0` (root, head, hub 0, a random-graph node) and, for the incoming direction on tree, sparse and chain, the last
  node.
- **Cells:** 243 per graph (204 traversals: direction out, in, both, times depth `1 hop`, `*1..3`, `*1..6`, `*`, `*2..3`, `*2..6`,
  `*0..3`, times ten things returned; 39 other shapes), 1944 in all. The jsonl has the full plan text of every cell.
- Reading the tables: `code steps`. `bfs` breadth-first reach, `walk` path walk, `one` one hop, `id` / `pidx` / `range` / `sw` /
  `lbl` / `scan` the seek of the first scan, `oidx` ordered index page, `cnt` label counts, `topk` top-k heap; `ERR-hop`, `ERR-steps`,
  `ERR-rows` the hop limit, the work budget or the row limit stopped the query (the steps are those counted until then; the work
  budget is 20 000 000, so `20M` means it ran into it). The plan does not depend on the data, so the same shape has the same code on
  every graph.

## What the matrix shows

1. The breadth-first plan holds where it applies: on every graph and size, `*1..n`, `*0..n` and `*` with `count(DISTINCT b)` or
   `DISTINCT id` (with or without `ORDER BY`, `LIMIT`) cost steps linear in the nodes and edges reached (hub 200 000, `out *1..3
   DISTINCT id ORDER BY`: 0.85M steps for 146 566 rows; `both * DISTINCT id ORDER BY`: 2.2M steps for 200 000 rows). The same
   questions with `min` 2 are on the path walk and run into the 20M step limit on the dense hub (below).
2. Of the 204 traversal cells per graph, 132 are on the path walk (the plan is the same on every graph); on the hub they end in
   the step limit (115 cells at 200 000 nodes, 48 at 10 000) or the row limit (28 at 10 000); on `sparse`, `hub` and `chain` the unbounded
   `*` with a path result ends in the hop limit (18 cells each); on `tree` 200 000 two cells end in the row limit (edge ids of an
   unbounded reach set).
3. Block B: everything that has an index is served by it in the plan (`id seek` 3 steps; `pidx`, `range`, `sw`, `oidx`, `cnt`), but
   the steps of those forms are those of the scan they replace (see gap G7).

## Gaps

Each gap names the cells, then the issue or a new candidate. No issue was created.

| # | Gap | Cells | Issue |
|---|---|---|---|
| G1 | **`min >= 2` on the walk although the same question with `min` 1 is breadth first.** `*2..3`, `*2..6` with `count(DISTINCT b)`, `DISTINCT id [ORDER BY]` stay on the edge-unique walk (reason `min >= 2`); hub 200 000: `out *1..3 DISTINCT id ORDER BY` 0.85M steps, `out *2..3 DISTINCT id ORDER BY` stops at 20M steps; `out *1..3 count(DISTINCT b)` 0.55M, `*2..3` 20M. Needs a sound reachability argument for edge uniqueness (or a bounded fallback). | all `*2..` cells with a DISTINCT or count(DISTINCT) result, in every direction (24 per graph) | #313 |
| G2 | **Group by a property of the end node.** `RETURN b.kind AS k, count(DISTINCT b)` is `non-id projection / aggregation not grouped by nothing the step binds` and walks every path; a fast plan is semantically possible (reach set, then group by the key of each end node). Hub 200 000: step limit at `out *1..3`, bfs gives the reach set in 0.55M steps. | `count by kind` x depth x direction | new candidate N1 |
| G3 | **`RETURN DISTINCT b.score`** (a property of the end node, no id): walk, with the reason `non-id projection`; the comment in `reach_only` names the reason (`1` and `1.0` group together, so which one a DISTINCT keeps depends on the order). Possible with an ORDER BY over the property or for a string/int key that cannot mix. Hub 200 000: step limit. | `DISTINCT b.score` x depth x direction | new candidate N2 (same family as N1) |
| G4 | **Edge ids of a reach set** (`UNWIND r AS e RETURN DISTINCT id(e)`): walk; tree 200 000 `*` hits the row limit (600 000 paths of up to 11 edges), hub 200 000 the step limit at `*1..3`. | `edge ids of the reach set` | #404 |
| G5 | **`LIMIT` without `ORDER BY` does not stop early.** `RETURN b.id LIMIT 10` over a walk: reason `an operation after the step is not a filter, projection or aggregation`, hub 200 000 `out *1..3 b.id LIMIT 10` runs to the 20M step limit for 10 rows. Unanchored: `MATCH (n) RETURN n.id LIMIT 10` scans all nodes (2N steps, 16 ms at 200 000) for 10 rows. A first-k pushdown (stop the pipeline when nothing after the limit needs more rows) is valid whenever no `ORDER BY` or aggregation intervenes. | `b.id LIMIT 10` (every graph), block B `limit without order` | new candidate N3 |
| G6 | **A fast plan that still hits the step limit: `EXISTS` with a variable-length step over many starts.** `MATCH (a:k0) WHERE EXISTS { (a)-[*1..3]->(:k1 {score: 9}) }` is `bfs` per candidate; hub 200 000 runs into 20M steps (50 000 starts, each reaching a large part of the graph), hub 10 000 needs 8.7M. One multi-source search from the targets (reversed) would be linear. | block B `EXISTS variable length` on the hub | #313 (rest: `EXISTS`), new candidate N4 for the shared search |
| G7 | **Steps are not the work for the index forms.** `range seek`, `equality seek`, `STARTS WITH seek`, `IN seek`, `ordered page`, `label counts` and `label index scan` charge the steps of the scan they replace (about 2N to 3N: `ordered page` 600 000 steps at 200 000 nodes, 0.2 ms), so a budget below the node count refuses a query the index serves in microseconds, and a work property test on steps cannot say "constant times what it touches" for them. Only the id seek counts what it does (3 steps). | block B, all seek and index rows | new candidate N5 (the id seek, #390, did it; the others follow) |
| G8 | **`count` over all edges scans.** `MATCH ()-[r]->() RETURN count(*)` and `count(DISTINCT b)` over every edge cost nodes plus edges steps (1.4M at hub 200 000, 46 ms) where the store knows `edge_count`. Minor. | block B `count all edges`, `count DISTINCT targets` | new candidate N6 |
| G9 | **Inconsistent spellings (same question, different plan).** (a) `count(DISTINCT b)` and `DISTINCT id(b)` answer past the hop limit (`*`, breadth first) where `count(b)`, `b.id` and `RETURN r` raise `ERR-hop` on cyclic or long graphs (sparse, chain at both sizes): the hop-limit semantics question of #313. (b) `min` 1 against `min` 2 differs by orders of magnitude (G1). (c) `DISTINCT id(b)` is breadth first, `DISTINCT b.score` is not (G3). (d) the walk counts steps for the paths it enumerates (`count(b)`), the breadth-first plan for nodes and edges it touches: one query cannot be moved between the two without changing its step count. | see G1, G3, `*` cells | #313 (hop-limit semantics); G1, G3 as above |
| G10 | **Unsupported where the matrix could not run a cell:** `shortestPath` / `allShortestPaths` and path variables (`MATCH p = ...`) are refused by the guard, so there is no cell for them; the path is the list of edges `r`. `trace` and the reads (#407, #408) are operations beside `query` and not part of this matrix. | - | #313 / #300 item 2 (`shortestPath`); #407, #408 are outside the query operation (a matrix of the reads would be its own file) |

Not gaps (the walk is the specified plan): `count(b)` and `RETURN r` over a variable-length step count and return paths, so every
edge-unique path is enumerated; on the hub that is the step limit by nature, and the plan text says why (`the aggregation is not
count(DISTINCT x)`, `a projection reads the list of edges`).

New candidates, in the order of their effect on the matrix (not filed): **N1** reach plan for group keys that are functions of the
end node; **N2** reach plan for `DISTINCT` of end-node properties; **N3** first-k pushdown for `LIMIT` without `ORDER BY`; **N4**
shared multi-source search for `EXISTS` with a variable-length step; **N5** charge the index forms what they do (steps = work);
**N6** edge counts from the store. G1 (#313) and G4 (#404) are the two existing issues that remove the most cells from the walk.

## Batch 1 of #411 step 4: before and after (#416, #413, #417)

The same matrix (same command, graphs, seed and cells, `query-shape-matrix-20261203-batch1.jsonl`) rerun after the three changes
(G7, G5, G8 above): the index forms charge what they read (#416), a `LIMIT` without `ORDER BY` stops early (#413), the count of
all edges comes from the store (#417). The "before" is the jsonl of the table above. Same machine (Apple M3, 8 cores, shared:
load average 6 at the start of the run, so the times in the jsonl are indicative only); build `cargo test --profile fast -j 4`,
`QM_SIZES=10000,200000`. The steps are exact and deterministic; they are the measure.

- **Rows:** identical in all 1 944 cells that answer both before and after (0 differ). No cell uses more steps than before.
- **Errors:** 301 cells ended in a limit before, 217 after: 84 cells that ran into the step or row limit now answer (all `LIMIT`
  over a walk: `out`, `in`, `both`, depth `*1..3` to `*`, `b.id LIMIT 10` and the path list with `LIMIT 3`). The unbounded `*` with
  a `LIMIT` and no `ORDER BY` no longer ends in the hop limit. Every cell with a `LIMIT` that still ends in a limit has an `ORDER BY`
  (a sort needs all rows).
- 342 cells changed in steps or outcome. Steps at hub 200 000 (the largest graph), before then after:

| shape | before | after | what changed |
|---|---|---|---|
| `limit without order` (`MATCH (n) RETURN n.id LIMIT 10`) | 400 000 | 40 | #413 |
| `out *1..3 b.id LIMIT 10` | 20 000 001 (step limit) | 62 | #413 |
| `out * path list LIMIT 3` | hop limit | 26 | #413 |
| `out 1 hop b.id LIMIT 10` | 50 002 | 42 | #413 |
| `count all edges` | 1 399 968 | 1 | #417 |
| `count all` / `count label` / `count by kind` (label counts) | 400 000 / 250 000 / 400 000 | 2 / 2 / 5 | #416 (lookup plus the counts read) |
| `ordered page` (`ORDER BY n.score LIMIT 10`) | 600 000 | 11 | #416 (lookup plus the page) |
| `equality seek (props)` / `(WHERE)` | 220 000 / 420 000 | 40 001 / 60 001 | #416 (candidates, plus the fused filter) |
| `range seek` | 440 058 | 120 175 | #416 |
| `STARTS WITH seek` | 449 934 | 149 803 | #416 |
| `IN seek` | 439 853 | 119 560 | #416 |
| `filter then sort limit` | 480 116 | 160 233 | #416 (the seek under the sort) |
| `join of two labels` / `join with node filter` | 362 506 / 510 060 | 212 507 / 360 061 | #416 (label index) |
| `EXISTS one hop` | 412 508 | 262 509 | #416 (label index of the candidates) |

What is left of G5, G7 and G8: the steps of a seek are now its candidates, so a seek whose candidates are a large share of the
nodes (`score = 3` on 20 000 of 200 000 nodes) still costs steps in proportion; that is the work. G6 (`EXISTS` with a
variable-length step) is unchanged. The first-k run grows its cap by four (first cap `max(8, 2 * (skip + limit))`), so a `LIMIT`
over a filter that rejects almost everything runs the pipeline again with the larger cap: at most about a third more steps than
the full run in the worst case, none of the work of the full run when the first rows come early.

## Batch 2 of #411 step 4: before and after (#313, #414, #404, #415)

The same matrix (same command, graphs, seed and cells, `query-shape-matrix-20261203-batch2.jsonl`) rerun after the four changes
(G1 `min >= 2`, G2 and G3 end-node properties, G4 edge ids, G6 `EXISTS` over many starts). The "before" is the jsonl of batch 1
(`query-shape-matrix-20261203-batch1.jsonl`). Same machine (Apple M3, 8 cores, shared: load average 5 at the start of the run, so the
times in the jsonl are indicative only); build `cargo test --profile fast -j 4`, `QM_SIZES=10000,200000`. The steps are exact and
deterministic; they are the measure.

- **Rows:** identical in all 1 944 cells that answer both before and after (0 differ).
- **Errors:** 217 cells ended in a limit before, 114 after: 103 cells that ran into the step, row or hop limit now answer, none the
  other way. What still ends in a limit: `count(b)` over a walk (the paths are the answer, or the hop limit of `*`: 42), `min >= 2` on the dense hub for every
  `DISTINCT` shape and for edge ids (every start is in a cycle, so the check hands the start node to the walk: 60 cells, and 12 for edge ids with `min >= 2`), and nothing else.
- **Plans changed in 792 cells** (432 `min >= 2`, 192 property shapes, 144 edge ids, 16 other, 8 `EXISTS`); the `EXPLAIN` text says
  which.
- **More steps in 108 cells, none more than 1.44 times:** the cells whose walk was already linear. `min >= 2` on tree, chain and
  sparse: 1.00 to 1.27 times (the layers cost about what the walk did, per start node); `min >= 2` on the hub: 1.00 to 1.01 times
  (the check fails after two layers and the walk answers, as before); the property shapes over `both` (`DISTINCT b.score`, count by
  kind) on tree, chain and sparse: 1.19 to 1.44 times (the breadth-first step over `both` also pays its closed-trail check, where the walk
  of a tree is one path per node). No cell of a graph where the walk was exponential costs more than before.
- **The `min >= 2` change does not help on these four graphs** where the walk was the problem (hub): every start is in a cycle, so
  the exact answer needs the edge-unique search. It helps where an acyclic region has many paths (unit test: 12 layers of two nodes,
  4 096 paths, linear steps against the walk's budget error) and is exact everywhere else by falling back. The other
  three changes are the ones that move the matrix.

Steps at hub 200 000 and tree 200 000 (the largest graphs), before then after:

| shape | before | after | what changed |
|---|---|---|---|
| hub `out *1..3 count by kind` (`b.kind, count(DISTINCT b)`) | step limit | 553 450 (4 rows) | #414 |
| hub `out *1..3 DISTINCT b.score` | step limit | 553 460 (10 rows) | #414 |
| hub `out *1..3 edge ids of the reach set` | step limit | 1 041 266 (260 316 rows) | #404 |
| hub `out *1..6 edge ids of the reach set` | step limit | 2 399 938 | #404 |
| tree `out * edge ids of the reach set` | row limit | 799 998 (199 999 rows) | #404 |
| tree `out *1..3 edge ids of the reach set` | 323 | 158 | #404 (39 rows both) |
| hub 10 000 `out *1..3 edge ids of the reach set` | row limit | 47 106 (11 776 rows) | #404 |
| hub `EXISTS variable length` | step limit | 1 639 794 (1 row) | #415 |
| hub 10 000 `EXISTS variable length` | 8 701 257 | 81 958 | #415 (a switch after the first starts, one search) |
| hub `out *2..3 count(DISTINCT b)` / `DISTINCT id ORDER BY` | step limit | step limit | #313: every start in a cycle, the walk answers |
| tree 200 000 `out *2..6 count(DISTINCT b)` | 3 272 | 3 272 | #313: equal (the check and the layers cost what the walk did) |

What is left of G1 to G4 and G6: `min >= 2` where the walk was the problem (cyclic regions) needs an exact trail-existence argument for
the nodes at a distance below `min` (a cheap one is open; the check says no and the walk answers); edge ids with `min >= 2` or a
constrained end node; `count(b)` and `RETURN r` over a walk are the specified plan. `EXISTS` over many starts: a target start node and
`min >= 2` keep their own search per start node.

## Tables

### Outcomes per graph

| graph | cells | fast plan (no walk) | walk | errors (hop / steps / rows) |
|---|---|---|---|---|
| tree 10k | 243 | 111 | 132 | 0 / 0 / 0 |
| sparse 10k | 243 | 111 | 132 | 18 / 0 / 0 |
| hub 10k | 243 | 111 | 132 | 18 / 48 / 28 |
| chain 10k | 243 | 111 | 132 | 18 / 0 / 0 |
| tree 200k | 243 | 111 | 132 | 0 / 0 / 2 |
| sparse 200k | 243 | 111 | 132 | 18 / 0 / 0 |
| hub 200k | 243 | 111 | 132 | 18 / 115 / 0 |
| chain 200k | 243 | 111 | 132 | 18 / 0 / 0 |

### Block A: traversals


#### Direction out

| shape | tree 10k | sparse 10k | hub 10k | chain 10k | tree 200k | sparse 200k | hub 200k | chain 200k |
|---|---|---|---|---|---|---|---|---|
| 1 hop count(DISTINCT b) | one 8 | one 4 | one 2.5k | one 4 | one 8 | one 8 | one 50k | one 4 |
| 1 hop DISTINCT id ORDER BY | one 14 | one 6 | one 5.0k | one 6 | one 14 | one 14 | one 100k | one 6 |
| 1 hop DISTINCT id | one 11 | one 5 | one 3.8k | one 5 | one 11 | one 11 | one 75k | one 5 |
| 1 hop DISTINCT id ORDER BY LIMIT 10 | one 14 | one 6 | one 3.8k | one 6 | one 14 | one 14 | one 75k | one 6 |
| 1 hop count(b) | one 8 | one 4 | one 2.5k | one 4 | one 8 | one 8 | one 50k | one 4 |
| 1 hop b.id LIMIT 10 | one 8 | one 4 | one 2.5k | one 4 | one 8 | one 8 | one 50k | one 4 |
| 1 hop DISTINCT b.score | one 11 | one 5 | one 2.5k | one 5 | one 11 | one 10 | one 50k | one 5 |
| 1 hop count by kind | one 8 | one 4 | one 2.5k | one 4 | one 8 | one 8 | one 50k | one 4 |
| *1..3 count(DISTINCT b) | bfs 119 | bfs 41 | bfs 25k | bfs 11 | bfs 119 | bfs 62 | bfs 553k | bfs 11 |
| *1..3 DISTINCT id ORDER BY | bfs 197 | bfs 67 | bfs 38k | bfs 17 | bfs 197 | bfs 102 | bfs 847k | bfs 17 |
| *1..3 DISTINCT id | bfs 158 | bfs 54 | bfs 31k | bfs 14 | bfs 158 | bfs 82 | bfs 700k | bfs 14 |
| *1..3 DISTINCT id ORDER BY LIMIT 10 | bfs 168 | bfs 64 | bfs 31k | bfs 17 | bfs 168 | bfs 92 | bfs 700k | bfs 17 |
| *1..3 count(b) | walk 119 | walk 41 | walk 4.7M | walk 11 | walk 119 | walk 62 | walk ERR-steps 20M | walk 11 |
| *1..3 b.id LIMIT 10 | walk 119 | walk 41 | walk 4.7M | walk 11 | walk 119 | walk 62 | walk ERR-steps 20M | walk 11 |
| *1..3 DISTINCT b.score | walk 129 | walk 48 | walk 4.7M | walk 14 | walk 129 | walk 71 | walk ERR-steps 20M | walk 14 |
| *1..3 edge ids of the reach set | walk 323 | walk 107 | walk ERR-rows - | walk 23 | walk 323 | walk 160 | walk ERR-steps 20M | walk 23 |
| *1..3 path list LIMIT 3 | walk 119 | walk 41 | walk 4.7M | walk 11 | walk 119 | walk 62 | walk ERR-steps 20M | walk 11 |
| *1..3 count by kind | walk 119 | walk 41 | walk 4.7M | walk 11 | walk 119 | walk 62 | walk ERR-steps 20M | walk 11 |
| *1..6 count(DISTINCT b) | bfs 3.3k | bfs 525 | bfs 50k | bfs 20 | bfs 3.3k | bfs 606 | bfs 1000k | bfs 20 |
| *1..6 DISTINCT id ORDER BY | bfs 5.5k | bfs 873 | bfs 70k | bfs 32 | bfs 5.5k | bfs 1.0k | bfs 1.4M | bfs 32 |
| *1..6 DISTINCT id | bfs 4.4k | bfs 699 | bfs 60k | bfs 26 | bfs 4.4k | bfs 807 | bfs 1.2M | bfs 26 |
| *1..6 DISTINCT id ORDER BY LIMIT 10 | bfs 4.4k | bfs 709 | bfs 60k | bfs 32 | bfs 4.4k | bfs 817 | bfs 1.2M | bfs 32 |
| *1..6 count(b) | walk 3.3k | walk 527 | walk ERR-steps 20M | walk 20 | walk 3.3k | walk 608 | walk ERR-steps 20M | walk 20 |
| *1..6 b.id LIMIT 10 | walk 3.3k | walk 527 | walk ERR-steps 20M | walk 20 | walk 3.3k | walk 608 | walk ERR-steps 20M | walk 20 |
| *1..6 DISTINCT b.score | walk 3.3k | walk 537 | walk ERR-steps 20M | walk 26 | walk 3.3k | walk 618 | walk ERR-steps 20M | walk 26 |
| *1..6 edge ids of the reach set | walk 15k | walk 2.4k | walk ERR-steps 20M | walk 62 | walk 15k | walk 2.7k | walk ERR-steps 20M | walk 62 |
| *1..6 path list LIMIT 3 | walk 3.3k | walk 527 | walk ERR-steps 20M | walk 20 | walk 3.3k | walk 608 | walk ERR-steps 20M | walk 20 |
| *1..6 count by kind | walk 3.3k | walk 527 | walk ERR-steps 20M | walk 20 | walk 3.3k | walk 608 | walk ERR-steps 20M | walk 20 |
| * count(DISTINCT b) | bfs 30k | bfs 32k | bfs 50k | bfs 30k | bfs 600k | bfs 637k | bfs 1000k | bfs 600k |
| * DISTINCT id ORDER BY | bfs 50k | bfs 48k | bfs 70k | bfs 50k | bfs 1000k | bfs 956k | bfs 1.4M | bfs 1000k |
| * DISTINCT id | bfs 40k | bfs 40k | bfs 60k | bfs 40k | bfs 800k | bfs 796k | bfs 1.2M | bfs 800k |
| * DISTINCT id ORDER BY LIMIT 10 | bfs 40k | bfs 40k | bfs 60k | bfs 40k | bfs 800k | bfs 797k | bfs 1.2M | bfs 800k |
| * count(b) | walk 30k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 600k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * b.id LIMIT 10 | walk 30k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 600k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * DISTINCT b.score | walk 30k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 600k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * edge ids of the reach set | walk 180k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk ERR-rows - | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * path list LIMIT 3 | walk 30k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 600k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * count by kind | walk 30k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 600k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| *2..3 count(DISTINCT b) | walk 113 | walk 39 | walk 4.7M | walk 9 | walk 113 | walk 56 | walk ERR-steps 20M | walk 9 |
| *2..3 DISTINCT id ORDER BY | walk 185 | walk 63 | walk 4.7M | walk 13 | walk 185 | walk 90 | walk ERR-steps 20M | walk 13 |
| *2..3 DISTINCT id | walk 149 | walk 51 | walk 4.7M | walk 11 | walk 149 | walk 73 | walk ERR-steps 20M | walk 11 |
| *2..3 DISTINCT id ORDER BY LIMIT 10 | walk 159 | walk 61 | walk 4.7M | walk 13 | walk 159 | walk 83 | walk ERR-steps 20M | walk 13 |
| *2..3 count(b) | walk 113 | walk 39 | walk 4.7M | walk 9 | walk 113 | walk 56 | walk ERR-steps 20M | walk 9 |
| *2..3 b.id LIMIT 10 | walk 113 | walk 39 | walk 4.7M | walk 9 | walk 113 | walk 56 | walk ERR-steps 20M | walk 9 |
| *2..3 DISTINCT b.score | walk 122 | walk 46 | walk 4.7M | walk 11 | walk 122 | walk 64 | walk ERR-steps 20M | walk 11 |
| *2..3 edge ids of the reach set | walk 314 | walk 104 | walk ERR-rows - | walk 20 | walk 314 | walk 151 | walk ERR-steps 20M | walk 20 |
| *2..3 path list LIMIT 3 | walk 113 | walk 39 | walk 4.7M | walk 9 | walk 113 | walk 56 | walk ERR-steps 20M | walk 9 |
| *2..3 count by kind | walk 113 | walk 39 | walk 4.7M | walk 9 | walk 113 | walk 56 | walk ERR-steps 20M | walk 9 |
| *2..6 count(DISTINCT b) | walk 3.3k | walk 525 | walk ERR-steps 20M | walk 18 | walk 3.3k | walk 602 | walk ERR-steps 20M | walk 18 |
| *2..6 DISTINCT id ORDER BY | walk 5.5k | walk 871 | walk ERR-steps 20M | walk 28 | walk 5.5k | walk 998 | walk ERR-steps 20M | walk 28 |
| *2..6 DISTINCT id | walk 4.4k | walk 698 | walk ERR-steps 20M | walk 23 | walk 4.4k | walk 800 | walk ERR-steps 20M | walk 23 |
| *2..6 DISTINCT id ORDER BY LIMIT 10 | walk 4.4k | walk 708 | walk ERR-steps 20M | walk 28 | walk 4.4k | walk 810 | walk ERR-steps 20M | walk 28 |
| *2..6 count(b) | walk 3.3k | walk 525 | walk ERR-steps 20M | walk 18 | walk 3.3k | walk 602 | walk ERR-steps 20M | walk 18 |
| *2..6 b.id LIMIT 10 | walk 3.3k | walk 525 | walk ERR-steps 20M | walk 18 | walk 3.3k | walk 602 | walk ERR-steps 20M | walk 18 |
| *2..6 DISTINCT b.score | walk 3.3k | walk 535 | walk ERR-steps 20M | walk 23 | walk 3.3k | walk 612 | walk ERR-steps 20M | walk 23 |
| *2..6 edge ids of the reach set | walk 15k | walk 2.4k | walk ERR-steps 20M | walk 59 | walk 15k | walk 2.7k | walk ERR-steps 20M | walk 59 |
| *2..6 path list LIMIT 3 | walk 3.3k | walk 525 | walk ERR-steps 20M | walk 18 | walk 3.3k | walk 602 | walk ERR-steps 20M | walk 18 |
| *2..6 count by kind | walk 3.3k | walk 525 | walk ERR-steps 20M | walk 18 | walk 3.3k | walk 602 | walk ERR-steps 20M | walk 18 |
| *0..3 count(DISTINCT b) | bfs 121 | bfs 43 | bfs 25k | bfs 13 | bfs 121 | bfs 64 | bfs 553k | bfs 13 |
| *0..3 DISTINCT id ORDER BY | bfs 201 | bfs 71 | bfs 38k | bfs 21 | bfs 201 | bfs 106 | bfs 847k | bfs 21 |
| *0..3 DISTINCT id | bfs 161 | bfs 57 | bfs 31k | bfs 17 | bfs 161 | bfs 85 | bfs 700k | bfs 17 |
| *0..3 DISTINCT id ORDER BY LIMIT 10 | bfs 171 | bfs 67 | bfs 31k | bfs 21 | bfs 171 | bfs 95 | bfs 700k | bfs 21 |
| *0..3 count(b) | walk 121 | walk 43 | walk 4.7M | walk 13 | walk 121 | walk 64 | walk ERR-steps 20M | walk 13 |
| *0..3 b.id LIMIT 10 | walk 121 | walk 43 | walk 4.7M | walk 13 | walk 121 | walk 64 | walk ERR-steps 20M | walk 13 |
| *0..3 DISTINCT b.score | walk 131 | walk 50 | walk 4.7M | walk 16 | walk 131 | walk 73 | walk ERR-steps 20M | walk 16 |
| *0..3 edge ids of the reach set | walk 324 | walk 108 | walk ERR-rows - | walk 24 | walk 324 | walk 161 | walk ERR-steps 20M | walk 24 |
| *0..3 path list LIMIT 3 | walk 121 | walk 43 | walk 4.7M | walk 13 | walk 121 | walk 64 | walk ERR-steps 20M | walk 13 |
| *0..3 count by kind | walk 121 | walk 43 | walk 4.7M | walk 13 | walk 121 | walk 64 | walk ERR-steps 20M | walk 13 |

#### Direction in

| shape | tree 10k | sparse 10k | hub 10k | chain 10k | tree 200k | sparse 200k | hub 200k | chain 200k |
|---|---|---|---|---|---|---|---|---|
| 1 hop count(DISTINCT b) | one 4 | one 12 | one 2.5k | one 4 | one 4 | one 10 | one 50k | one 4 |
| 1 hop DISTINCT id ORDER BY | one 6 | one 22 | one 5.0k | one 6 | one 6 | one 18 | one 100k | one 6 |
| 1 hop DISTINCT id | one 5 | one 17 | one 3.8k | one 5 | one 5 | one 14 | one 75k | one 5 |
| 1 hop DISTINCT id ORDER BY LIMIT 10 | one 6 | one 22 | one 3.8k | one 6 | one 6 | one 18 | one 75k | one 6 |
| 1 hop count(b) | one 4 | one 12 | one 2.5k | one 4 | one 4 | one 10 | one 50k | one 4 |
| 1 hop b.id LIMIT 10 | one 4 | one 12 | one 2.5k | one 4 | one 4 | one 10 | one 50k | one 4 |
| 1 hop DISTINCT b.score | one 5 | one 17 | one 2.5k | one 5 | one 5 | one 14 | one 50k | one 5 |
| 1 hop count by kind | one 4 | one 12 | one 2.5k | one 4 | one 4 | one 10 | one 50k | one 4 |
| *1..3 count(DISTINCT b) | bfs 11 | bfs 113 | bfs 25k | bfs 11 | bfs 11 | bfs 134 | bfs 565k | bfs 11 |
| *1..3 DISTINCT id ORDER BY | bfs 17 | bfs 187 | bfs 39k | bfs 17 | bfs 17 | bfs 222 | bfs 867k | bfs 17 |
| *1..3 DISTINCT id | bfs 14 | bfs 150 | bfs 32k | bfs 14 | bfs 14 | bfs 178 | bfs 716k | bfs 14 |
| *1..3 DISTINCT id ORDER BY LIMIT 10 | bfs 17 | bfs 160 | bfs 32k | bfs 17 | bfs 17 | bfs 188 | bfs 716k | bfs 17 |
| *1..3 count(b) | walk 11 | walk 113 | walk 4.7M | walk 11 | walk 11 | walk 134 | walk ERR-steps 20M | walk 11 |
| *1..3 b.id LIMIT 10 | walk 11 | walk 113 | walk 4.7M | walk 11 | walk 11 | walk 134 | walk ERR-steps 20M | walk 11 |
| *1..3 DISTINCT b.score | walk 14 | walk 123 | walk 4.7M | walk 14 | walk 14 | walk 144 | walk ERR-steps 20M | walk 14 |
| *1..3 edge ids of the reach set | walk 23 | walk 297 | walk ERR-rows - | walk 23 | walk 23 | walk 360 | walk ERR-steps 20M | walk 23 |
| *1..3 path list LIMIT 3 | walk 11 | walk 113 | walk 4.7M | walk 11 | walk 11 | walk 134 | walk ERR-steps 20M | walk 11 |
| *1..3 count by kind | walk 11 | walk 113 | walk 4.7M | walk 11 | walk 11 | walk 134 | walk ERR-steps 20M | walk 11 |
| *1..6 count(DISTINCT b) | bfs 20 | bfs 900 | bfs 50k | bfs 20 | bfs 20 | bfs 1.4k | bfs 1000k | bfs 20 |
| *1..6 DISTINCT id ORDER BY | bfs 32 | bfs 1.5k | bfs 70k | bfs 32 | bfs 32 | bfs 2.4k | bfs 1.4M | bfs 32 |
| *1..6 DISTINCT id | bfs 26 | bfs 1.2k | bfs 60k | bfs 26 | bfs 26 | bfs 1.9k | bfs 1.2M | bfs 26 |
| *1..6 DISTINCT id ORDER BY LIMIT 10 | bfs 32 | bfs 1.2k | bfs 60k | bfs 32 | bfs 32 | bfs 1.9k | bfs 1.2M | bfs 32 |
| *1..6 count(b) | walk 20 | walk 944 | walk ERR-steps 20M | walk 20 | walk 20 | walk 1.4k | walk ERR-steps 20M | walk 20 |
| *1..6 b.id LIMIT 10 | walk 20 | walk 944 | walk ERR-steps 20M | walk 20 | walk 20 | walk 1.4k | walk ERR-steps 20M | walk 20 |
| *1..6 DISTINCT b.score | walk 25 | walk 954 | walk ERR-steps 20M | walk 23 | walk 24 | walk 1.5k | walk ERR-steps 20M | walk 26 |
| *1..6 edge ids of the reach set | walk 62 | walk 4.1k | walk ERR-steps 20M | walk 62 | walk 62 | walk 6.4k | walk ERR-steps 20M | walk 62 |
| *1..6 path list LIMIT 3 | walk 20 | walk 944 | walk ERR-steps 20M | walk 20 | walk 20 | walk 1.4k | walk ERR-steps 20M | walk 20 |
| *1..6 count by kind | walk 20 | walk 944 | walk ERR-steps 20M | walk 20 | walk 20 | walk 1.4k | walk ERR-steps 20M | walk 20 |
| * count(DISTINCT b) | bfs 29 | bfs 31k | bfs 50k | bfs 30k | bfs 35 | bfs 638k | bfs 1000k | bfs 600k |
| * DISTINCT id ORDER BY | bfs 47 | bfs 47k | bfs 70k | bfs 50k | bfs 57 | bfs 957k | bfs 1.4M | bfs 1000k |
| * DISTINCT id | bfs 38 | bfs 39k | bfs 60k | bfs 40k | bfs 46 | bfs 797k | bfs 1.2M | bfs 800k |
| * DISTINCT id ORDER BY LIMIT 10 | bfs 47 | bfs 39k | bfs 60k | bfs 40k | bfs 56 | bfs 797k | bfs 1.2M | bfs 800k |
| * count(b) | walk 29 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 35 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * b.id LIMIT 10 | walk 29 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 35 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * DISTINCT b.score | walk 35 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 41 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * edge ids of the reach set | walk 119 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 167 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * path list LIMIT 3 | walk 29 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 35 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * count by kind | walk 29 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 35 | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| *2..3 count(DISTINCT b) | walk 9 | walk 103 | walk 4.7M | walk 9 | walk 9 | walk 126 | walk ERR-steps 20M | walk 9 |
| *2..3 DISTINCT id ORDER BY | walk 13 | walk 167 | walk 4.7M | walk 13 | walk 13 | walk 206 | walk ERR-steps 20M | walk 13 |
| *2..3 DISTINCT id | walk 11 | walk 135 | walk 4.7M | walk 11 | walk 11 | walk 166 | walk ERR-steps 20M | walk 11 |
| *2..3 DISTINCT id ORDER BY LIMIT 10 | walk 13 | walk 145 | walk 4.7M | walk 13 | walk 13 | walk 176 | walk ERR-steps 20M | walk 13 |
| *2..3 count(b) | walk 9 | walk 103 | walk 4.7M | walk 9 | walk 9 | walk 126 | walk ERR-steps 20M | walk 9 |
| *2..3 b.id LIMIT 10 | walk 9 | walk 103 | walk 4.7M | walk 9 | walk 9 | walk 126 | walk ERR-steps 20M | walk 9 |
| *2..3 DISTINCT b.score | walk 11 | walk 113 | walk 4.7M | walk 11 | walk 11 | walk 136 | walk ERR-steps 20M | walk 11 |
| *2..3 edge ids of the reach set | walk 20 | walk 281 | walk ERR-rows - | walk 20 | walk 20 | walk 348 | walk ERR-steps 20M | walk 20 |
| *2..3 path list LIMIT 3 | walk 9 | walk 103 | walk 4.7M | walk 9 | walk 9 | walk 126 | walk ERR-steps 20M | walk 9 |
| *2..3 count by kind | walk 9 | walk 103 | walk 4.7M | walk 9 | walk 9 | walk 126 | walk ERR-steps 20M | walk 9 |
| *2..6 count(DISTINCT b) | walk 18 | walk 934 | walk ERR-steps 20M | walk 18 | walk 18 | walk 1.4k | walk ERR-steps 20M | walk 18 |
| *2..6 DISTINCT id ORDER BY | walk 28 | walk 1.5k | walk ERR-steps 20M | walk 28 | walk 28 | walk 2.4k | walk ERR-steps 20M | walk 28 |
| *2..6 DISTINCT id | walk 23 | walk 1.2k | walk ERR-steps 20M | walk 23 | walk 23 | walk 1.9k | walk ERR-steps 20M | walk 23 |
| *2..6 DISTINCT id ORDER BY LIMIT 10 | walk 28 | walk 1.2k | walk ERR-steps 20M | walk 28 | walk 28 | walk 1.9k | walk ERR-steps 20M | walk 28 |
| *2..6 count(b) | walk 18 | walk 934 | walk ERR-steps 20M | walk 18 | walk 18 | walk 1.4k | walk ERR-steps 20M | walk 18 |
| *2..6 b.id LIMIT 10 | walk 18 | walk 934 | walk ERR-steps 20M | walk 18 | walk 18 | walk 1.4k | walk ERR-steps 20M | walk 18 |
| *2..6 DISTINCT b.score | walk 22 | walk 944 | walk ERR-steps 20M | walk 21 | walk 21 | walk 1.4k | walk ERR-steps 20M | walk 23 |
| *2..6 edge ids of the reach set | walk 59 | walk 4.1k | walk ERR-steps 20M | walk 59 | walk 59 | walk 6.4k | walk ERR-steps 20M | walk 59 |
| *2..6 path list LIMIT 3 | walk 18 | walk 934 | walk ERR-steps 20M | walk 18 | walk 18 | walk 1.4k | walk ERR-steps 20M | walk 18 |
| *2..6 count by kind | walk 18 | walk 934 | walk ERR-steps 20M | walk 18 | walk 18 | walk 1.4k | walk ERR-steps 20M | walk 18 |
| *0..3 count(DISTINCT b) | bfs 13 | bfs 115 | bfs 25k | bfs 13 | bfs 13 | bfs 136 | bfs 565k | bfs 13 |
| *0..3 DISTINCT id ORDER BY | bfs 21 | bfs 191 | bfs 39k | bfs 21 | bfs 21 | bfs 226 | bfs 867k | bfs 21 |
| *0..3 DISTINCT id | bfs 17 | bfs 153 | bfs 32k | bfs 17 | bfs 17 | bfs 181 | bfs 716k | bfs 17 |
| *0..3 DISTINCT id ORDER BY LIMIT 10 | bfs 21 | bfs 163 | bfs 32k | bfs 21 | bfs 21 | bfs 191 | bfs 716k | bfs 21 |
| *0..3 count(b) | walk 13 | walk 115 | walk 4.7M | walk 13 | walk 13 | walk 136 | walk ERR-steps 20M | walk 13 |
| *0..3 b.id LIMIT 10 | walk 13 | walk 115 | walk 4.7M | walk 13 | walk 13 | walk 136 | walk ERR-steps 20M | walk 13 |
| *0..3 DISTINCT b.score | walk 17 | walk 125 | walk 4.7M | walk 17 | walk 16 | walk 146 | walk ERR-steps 20M | walk 16 |
| *0..3 edge ids of the reach set | walk 24 | walk 298 | walk ERR-rows - | walk 24 | walk 24 | walk 361 | walk ERR-steps 20M | walk 24 |
| *0..3 path list LIMIT 3 | walk 13 | walk 115 | walk 4.7M | walk 13 | walk 13 | walk 136 | walk ERR-steps 20M | walk 13 |
| *0..3 count by kind | walk 13 | walk 115 | walk 4.7M | walk 13 | walk 13 | walk 136 | walk ERR-steps 20M | walk 13 |

#### Direction both

| shape | tree 10k | sparse 10k | hub 10k | chain 10k | tree 200k | sparse 200k | hub 200k | chain 200k |
|---|---|---|---|---|---|---|---|---|
| 1 hop count(DISTINCT b) | one 8 | one 10 | one 5.0k | one 4 | one 8 | one 10 | one 100k | one 4 |
| 1 hop DISTINCT id ORDER BY | one 14 | one 18 | one 7.5k | one 6 | one 14 | one 18 | one 150k | one 6 |
| 1 hop DISTINCT id | one 11 | one 14 | one 6.3k | one 5 | one 11 | one 14 | one 125k | one 5 |
| 1 hop DISTINCT id ORDER BY LIMIT 10 | one 14 | one 18 | one 6.3k | one 6 | one 14 | one 18 | one 125k | one 6 |
| 1 hop count(b) | one 8 | one 10 | one 5.0k | one 4 | one 8 | one 10 | one 100k | one 4 |
| 1 hop b.id LIMIT 10 | one 8 | one 10 | one 5.0k | one 4 | one 8 | one 10 | one 100k | one 4 |
| 1 hop DISTINCT b.score | one 11 | one 14 | one 5.0k | one 5 | one 11 | one 13 | one 100k | one 5 |
| 1 hop count by kind | one 8 | one 10 | one 5.0k | one 4 | one 8 | one 10 | one 100k | one 4 |
| *1..3 count(DISTINCT b) | bfs 182 | bfs 382 | bfs 77k | bfs 18 | bfs 182 | bfs 402 | bfs 1.3M | bfs 18 |
| *1..3 DISTINCT id ORDER BY | bfs 260 | bfs 552 | bfs 96k | bfs 24 | bfs 260 | bfs 582 | bfs 1.7M | bfs 24 |
| *1..3 DISTINCT id | bfs 221 | bfs 467 | bfs 86k | bfs 21 | bfs 221 | bfs 492 | bfs 1.5M | bfs 21 |
| *1..3 DISTINCT id ORDER BY LIMIT 10 | bfs 231 | bfs 477 | bfs 86k | bfs 24 | bfs 231 | bfs 502 | bfs 1.5M | bfs 24 |
| *1..3 count(b) | walk 131 | walk 277 | walk ERR-rows - | walk 13 | walk 131 | walk 292 | walk ERR-steps 20M | walk 13 |
| *1..3 b.id LIMIT 10 | walk 131 | walk 277 | walk ERR-rows - | walk 13 | walk 131 | walk 292 | walk ERR-steps 20M | walk 13 |
| *1..3 DISTINCT b.score | walk 141 | walk 287 | walk ERR-rows - | walk 16 | walk 141 | walk 302 | walk ERR-steps 20M | walk 16 |
| *1..3 edge ids of the reach set | walk 335 | walk 739 | walk ERR-rows - | walk 25 | walk 335 | walk 784 | walk ERR-steps 20M | walk 25 |
| *1..3 path list LIMIT 3 | walk 131 | walk 277 | walk ERR-rows - | walk 13 | walk 131 | walk 292 | walk ERR-steps 20M | walk 13 |
| *1..3 count by kind | walk 131 | walk 277 | walk ERR-rows - | walk 13 | walk 131 | walk 292 | walk ERR-steps 20M | walk 13 |
| *1..6 count(DISTINCT b) | bfs 5.1k | bfs 20k | bfs 109k | bfs 36 | bfs 5.1k | bfs 28k | bfs 1.8M | bfs 36 |
| *1..6 DISTINCT id ORDER BY | bfs 7.3k | bfs 28k | bfs 129k | bfs 48 | bfs 7.3k | bfs 40k | bfs 2.2M | bfs 48 |
| *1..6 DISTINCT id | bfs 6.2k | bfs 24k | bfs 119k | bfs 42 | bfs 6.2k | bfs 34k | bfs 2.0M | bfs 42 |
| *1..6 DISTINCT id ORDER BY LIMIT 10 | bfs 6.2k | bfs 24k | bfs 119k | bfs 48 | bfs 6.2k | bfs 34k | bfs 2.0M | bfs 48 |
| *1..6 count(b) | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 25 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 25 |
| *1..6 b.id LIMIT 10 | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 25 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 25 |
| *1..6 DISTINCT b.score | walk 3.7k | walk 17k | walk ERR-steps 20M | walk 31 | walk 3.7k | walk 20k | walk ERR-steps 20M | walk 31 |
| *1..6 edge ids of the reach set | walk 16k | walk 75k | walk ERR-steps 20M | walk 67 | walk 16k | walk 91k | walk ERR-steps 20M | walk 67 |
| *1..6 path list LIMIT 3 | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 25 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 25 |
| *1..6 count by kind | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 25 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 25 |
| * count(DISTINCT b) | bfs 40k | bfs 89k | bfs 109k | bfs 40k | bfs 800k | bfs 1.7M | bfs 1.8M | bfs 800k |
| * DISTINCT id ORDER BY | bfs 60k | bfs 109k | bfs 129k | bfs 60k | bfs 1.2M | bfs 2.1M | bfs 2.2M | bfs 1.2M |
| * DISTINCT id | bfs 50k | bfs 99k | bfs 119k | bfs 50k | bfs 1000k | bfs 1.9M | bfs 2.0M | bfs 1000k |
| * DISTINCT id ORDER BY LIMIT 10 | bfs 50k | bfs 99k | bfs 119k | bfs 50k | bfs 1.0M | bfs 1.9M | bfs 2.0M | bfs 1.0M |
| * count(b) | walk 40k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 800k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * b.id LIMIT 10 | walk 40k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 800k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * DISTINCT b.score | walk 40k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 800k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * edge ids of the reach set | walk 190k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk ERR-rows - | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * path list LIMIT 3 | walk 40k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 800k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| * count by kind | walk 40k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - | walk 800k | walk ERR-hop - | walk ERR-hop - | walk ERR-hop - |
| *2..3 count(DISTINCT b) | walk 125 | walk 269 | walk ERR-rows - | walk 11 | walk 125 | walk 284 | walk ERR-steps 20M | walk 11 |
| *2..3 DISTINCT id ORDER BY | walk 197 | walk 431 | walk ERR-rows - | walk 15 | walk 197 | walk 456 | walk ERR-steps 20M | walk 15 |
| *2..3 DISTINCT id | walk 161 | walk 350 | walk ERR-rows - | walk 13 | walk 161 | walk 370 | walk ERR-steps 20M | walk 13 |
| *2..3 DISTINCT id ORDER BY LIMIT 10 | walk 171 | walk 360 | walk ERR-rows - | walk 15 | walk 171 | walk 380 | walk ERR-steps 20M | walk 15 |
| *2..3 count(b) | walk 125 | walk 269 | walk ERR-rows - | walk 11 | walk 125 | walk 284 | walk ERR-steps 20M | walk 11 |
| *2..3 b.id LIMIT 10 | walk 125 | walk 269 | walk ERR-rows - | walk 11 | walk 125 | walk 284 | walk ERR-steps 20M | walk 11 |
| *2..3 DISTINCT b.score | walk 134 | walk 279 | walk ERR-rows - | walk 13 | walk 134 | walk 294 | walk ERR-steps 20M | walk 13 |
| *2..3 edge ids of the reach set | walk 326 | walk 727 | walk ERR-rows - | walk 22 | walk 326 | walk 772 | walk ERR-steps 20M | walk 22 |
| *2..3 path list LIMIT 3 | walk 125 | walk 269 | walk ERR-rows - | walk 11 | walk 125 | walk 284 | walk ERR-steps 20M | walk 11 |
| *2..3 count by kind | walk 125 | walk 269 | walk ERR-rows - | walk 11 | walk 125 | walk 284 | walk ERR-steps 20M | walk 11 |
| *2..6 count(DISTINCT b) | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 23 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 23 |
| *2..6 DISTINCT id ORDER BY | walk 5.8k | walk 25k | walk ERR-steps 20M | walk 33 | walk 5.8k | walk 32k | walk ERR-steps 20M | walk 33 |
| *2..6 DISTINCT id | walk 4.7k | walk 21k | walk ERR-steps 20M | walk 28 | walk 4.7k | walk 26k | walk ERR-steps 20M | walk 28 |
| *2..6 DISTINCT id ORDER BY LIMIT 10 | walk 4.7k | walk 21k | walk ERR-steps 20M | walk 33 | walk 4.7k | walk 26k | walk ERR-steps 20M | walk 33 |
| *2..6 count(b) | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 23 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 23 |
| *2..6 b.id LIMIT 10 | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 23 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 23 |
| *2..6 DISTINCT b.score | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 28 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 28 |
| *2..6 edge ids of the reach set | walk 16k | walk 75k | walk ERR-steps 20M | walk 64 | walk 16k | walk 91k | walk ERR-steps 20M | walk 64 |
| *2..6 path list LIMIT 3 | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 23 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 23 |
| *2..6 count by kind | walk 3.6k | walk 17k | walk ERR-steps 20M | walk 23 | walk 3.6k | walk 20k | walk ERR-steps 20M | walk 23 |
| *0..3 count(DISTINCT b) | bfs 133 | bfs 279 | bfs 55k | bfs 15 | bfs 133 | bfs 294 | bfs 1.1M | bfs 15 |
| *0..3 DISTINCT id ORDER BY | bfs 213 | bfs 451 | bfs 73k | bfs 23 | bfs 213 | bfs 476 | bfs 1.5M | bfs 23 |
| *0..3 DISTINCT id | bfs 173 | bfs 365 | bfs 64k | bfs 19 | bfs 173 | bfs 385 | bfs 1.3M | bfs 19 |
| *0..3 DISTINCT id ORDER BY LIMIT 10 | bfs 183 | bfs 375 | bfs 64k | bfs 23 | bfs 183 | bfs 395 | bfs 1.3M | bfs 23 |
| *0..3 count(b) | walk 133 | walk 279 | walk ERR-rows - | walk 15 | walk 133 | walk 294 | walk ERR-steps 20M | walk 15 |
| *0..3 b.id LIMIT 10 | walk 133 | walk 279 | walk ERR-rows - | walk 15 | walk 133 | walk 294 | walk ERR-steps 20M | walk 15 |
| *0..3 DISTINCT b.score | walk 143 | walk 289 | walk ERR-rows - | walk 18 | walk 143 | walk 304 | walk ERR-steps 20M | walk 18 |
| *0..3 edge ids of the reach set | walk 336 | walk 740 | walk ERR-rows - | walk 26 | walk 336 | walk 785 | walk ERR-steps 20M | walk 26 |
| *0..3 path list LIMIT 3 | walk 133 | walk 279 | walk ERR-rows - | walk 15 | walk 133 | walk 294 | walk ERR-steps 20M | walk 15 |
| *0..3 count by kind | walk 133 | walk 279 | walk ERR-rows - | walk 15 | walk 133 | walk 294 | walk ERR-steps 20M | walk 15 |

### Block B: other shapes

| shape | tree 10k | sparse 10k | hub 10k | chain 10k | tree 200k | sparse 200k | hub 200k | chain 200k |
|---|---|---|---|---|---|---|---|---|
| count all | cnt 20k | cnt 20k | cnt 20k | cnt 20k | cnt 400k | cnt 400k | cnt 400k | cnt 400k |
| count by kind | cnt 20k | cnt 20k | cnt 20k | cnt 20k | cnt 400k | cnt 400k | cnt 400k | cnt 400k |
| count label | cnt 12k | cnt 12k | cnt 12k | cnt 12k | cnt 250k | cnt 250k | cnt 250k | cnt 250k |
| range seek | range 22k | range 22k | range 22k | range 22k | range 440k | range 440k | range 440k | range 440k |
| equality seek (WHERE) | pidx 21k | pidx 21k | pidx 21k | pidx 21k | pidx 420k | pidx 420k | pidx 420k | pidx 420k |
| equality seek (props) | pidx 11k | pidx 11k | pidx 11k | pidx 11k | pidx 220k | pidx 220k | pidx 220k | pidx 220k |
| STARTS WITH seek | sw 22k | sw 22k | sw 22k | sw 22k | sw 450k | sw 450k | sw 450k | sw 450k |
| IN seek | pidx 22k | pidx 22k | pidx 22k | pidx 22k | pidx 440k | pidx 440k | pidx 440k | pidx 440k |
| id seek | id 3 | id 3 | id 3 | id 3 | id 3 | id 3 | id 3 | id 3 |
| id IN seek | id 10 | id 10 | id 10 | id 10 | id 10 | id 10 | id 10 | id 10 |
| ordered page | oidx 30k | oidx 30k | oidx 30k | oidx 30k | oidx 600k | oidx 600k | oidx 600k | oidx 600k |
| top-k heap (two keys) | scan 30k | scan 30k | scan 30k | scan 30k | scan 600k | scan 600k | scan 600k | scan 600k |
| full sort | scan 30k | scan 30k | scan 30k | scan 30k | scan 600k | scan 600k | scan 600k | scan 600k |
| limit without order | scan 20k | scan 20k | scan 20k | scan 20k | scan 400k | scan 400k | scan 400k | scan 400k |
| DISTINCT property | scan 20k | scan 20k | scan 20k | scan 20k | scan 400k | scan 400k | scan 400k | scan 400k |
| numeric aggregates | scan 20k | scan 20k | scan 20k | scan 20k | scan 400k | scan 400k | scan 400k | scan 400k |
| count DISTINCT property | scan 20k | scan 20k | scan 20k | scan 20k | scan 400k | scan 400k | scan 400k | scan 400k |
| one hop, ids | one 8 | one 4 | one 2.5k | one 4 | one 8 | one 8 | one 50k | one 4 |
| one hop both, count DISTINCT | one 8 | one 10 | one 5.0k | one 4 | one 8 | one 10 | one 100k | one 4 |
| edge type filter | one 7 | one 4 | one 1.3k | one 3 | one 7 | one 6 | one 25k | one 3 |
| edge property filter | one 6 | one 3 | one 1.6k | one 3 | one 6 | one 6 | one 31k | one 3 |
| two fixed hops | one 23 | one 11 | one 8.7k | one 5 | one 23 | one 15 | one 175k | one 5 |
| join of two labels | one 13k | one 16k | one 18k | one 15k | one 267k | one 325k | one 363k | one 300k |
| join with node filter | one 15k | one 21k | one 25k | one 15k | one 305k | one 410k | one 510k | one 305k |
| EXISTS one hop | one 17k | one 20k | one 21k | one 20k | one 333k | one 398k | one 413k | one 400k |
| EXISTS variable length | bfs 26k | bfs 69k | bfs 8.7M | bfs 29k | bfs 537k | bfs 1.4M | bfs ERR-steps 20M | bfs 585k |
| OPTIONAL MATCH | one 8 | one 4 | one 2.5k | one 4 | one 8 | one 8 | one 50k | one 4 |
| node filter in traversal | bfs 137 | bfs 46 | bfs 27k | bfs 13 | bfs 137 | bfs 73 | bfs 612k | bfs 13 |
| label filter in traversal | bfs 90 | bfs 31 | bfs 21k | bfs 9 | bfs 90 | bfs 49 | bfs 439k | bfs 9 |
| edge type filter in traversal | bfs 107 | bfs 75 | bfs 1.3k | bfs 3 | bfs 107 | bfs 54 | bfs 25k | bfs 3 |
| edge property filter in traversal | bfs 10 | bfs 3 | bfs 12k | bfs 3 | bfs 25 | bfs 8 | bfs 320k | bfs 3 |
| UNION | scan 8 | scan 8 | scan 8 | scan 8 | scan 8 | scan 8 | scan 8 | scan 8 |
| two anchors | id 5 | id 5 | id 5 | id 5 | id 5 | id 5 | id 5 | id 5 |
| filter then sort limit | range 24k | range 24k | range 24k | range 24k | range 480k | range 480k | range 480k | range 480k |
| count all edges | one 30k | one 50k | one 70k | one 30k | one 600k | one 1.0M | one 1.4M | one 600k |
| count DISTINCT targets | one 30k | one 50k | one 70k | one 30k | one 600k | one 1.0M | one 1.4M | one 600k |
| targets sorted LIMIT | one 40k | one 70k | one 100k | one 40k | one 800k | one 1.4M | one 2.0M | one 800k |
| group by kind over edges | one 30k | one 50k | one 70k | one 30k | one 600k | one 1.0M | one 1.4M | one 600k |
| SKIP LIMIT | lbl 15k | lbl 15k | lbl 15k | lbl 15k | lbl 300k | lbl 300k | lbl 300k | lbl 300k |

### Slowest cells (time is indicative: shared machine, includes the JSON of the answer)

| ms | graph | shape | steps | rows | outcome |
|---|---|---|---|---|---|
| 2016 | hub 200k | A: both *1..6 count(b) | 20M | None | error |
| 1875 | hub 200k | A: out *1..6 count(b) | 20M | None | error |
| 1830 | hub 10k | A: both *2..6 b.id LIMIT 10 | 20M | None | error |
| 1820 | hub 200k | A: both *2..3 count(DISTINCT b) | 20M | None | error |
| 1790 | hub 200k | A: both * DISTINCT id | 2.0M | 200000 | ok |
| 1750 | hub 10k | A: both *1..6 count(b) | 20M | None | error |
| 1746 | hub 200k | A: out *1..6 edge ids of the reach set | 20M | None | error |
| 1731 | hub 10k | A: both *2..6 DISTINCT b.score | 20M | None | error |
| 1718 | hub 200k | A: out *1..6 count by kind | 20M | None | error |
| 1695 | hub 10k | A: both *2..6 count(DISTINCT b) | 20M | None | error |
| 1693 | hub 200k | A: in *2..3 count(b) | 20M | None | error |
| 1685 | hub 200k | A: out *2..3 count(b) | 20M | None | error |
| 1684 | hub 200k | A: out *1..3 edge ids of the reach set | 20M | None | error |
| 1666 | hub 10k | A: both *1..6 edge ids of the reach set | 20M | None | error |
| 1627 | hub 200k | A: both *1..3 count by kind | 20M | None | error |
| 1618 | hub 10k | A: both *1..6 count by kind | 20M | None | error |
| 1610 | hub 200k | A: in *2..3 DISTINCT id ORDER BY LIMIT 10 | 20M | None | error |
| 1591 | hub 200k | A: both *1..6 edge ids of the reach set | 20M | None | error |
| 1577 | hub 200k | A: out *1..6 path list LIMIT 3 | 20M | None | error |
| 1566 | hub 10k | A: both *1..6 DISTINCT b.score | 20M | None | error |
