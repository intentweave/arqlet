# Query: EXISTS and pattern predicates against the OPTIONAL MATCH workaround (#313)

Driver: `crates/runtime/tests/query_exists_bench.rs`
(`QE_SIZES=10000,50000,200000 cargo test --release -p arqlet-runtime --features query --test all query_exists_bench -- --ignored --nocapture`).

- Graph: 10 node kinds (`kind0` to `kind9`, a tenth of the nodes each), 2.2 edges per node from a seeded generator (seed 313; every third edge `uses`, the others `calls`), imported with `levelOfDetail: {depth: 0}`, no payload; resident `EngineSession`, the operation `query`. Each query once as warm-up (the "first" column includes building the query store), then 15 runs; the p50 is reported. Both formulations must return the same rows (the driver asserts it).
- Machine: Apple Silicon Mac (macOS, Darwin 25.0.0), release build (`lto = "thin"`), based on origin/main `d27404e` plus this change (`d27404e` plus the working tree), **heavily loaded** (load average 8 to 10, other builds running): wall clock, indicative only.
- EXISTS form: `MATCH (n:kind0) WHERE NOT (n)<-[:uses]-() RETURN n.id ORDER BY n.id`; workaround: `MATCH (n:kind0) OPTIONAL MATCH (n)<-[:uses]-(x) WITH n, count(x) AS k WHERE k = 0 RETURN n.id ORDER BY n.id`. The other rows change the pattern as named.

```
nodes 10000: edges 22000
  kind0 without an incoming `uses`           EXISTS first     2.70 p50     0.33 ms | OPTIONAL first     0.76 p50     0.65 ms | rows 466
  kind0 with an incoming `uses`              EXISTS first     0.34 p50     0.32 ms | OPTIONAL first     0.68 p50     0.70 ms | rows 534
  kind0 without any `calls` edge, either way EXISTS first     0.38 p50     0.28 ms | OPTIONAL first     1.12 p50     0.97 ms | rows 50
  kind0 reaching kind1 in 1..3 `calls`       EXISTS first     0.92 p50     0.72 ms | OPTIONAL first     1.13 p50     0.98 ms | rows 402
nodes 50000: edges 110000
  kind0 without an incoming `uses`           EXISTS first    12.80 p50     1.49 ms | OPTIONAL first     3.41 p50     4.15 ms | rows 2393
  kind0 with an incoming `uses`              EXISTS first     2.59 p50     1.55 ms | OPTIONAL first     3.57 p50     3.44 ms | rows 2607
  kind0 without any `calls` edge, either way EXISTS first     2.10 p50     1.28 ms | OPTIONAL first     6.17 p50     5.21 ms | rows 264
  kind0 reaching kind1 in 1..3 `calls`       EXISTS first     6.70 p50     3.94 ms | OPTIONAL first     9.96 p50     6.69 ms | rows 1995
nodes 200000: edges 440000
  kind0 without an incoming `uses`           EXISTS first   106.13 p50     9.56 ms | OPTIONAL first    18.21 p50    18.44 ms | rows 9605
  kind0 with an incoming `uses`              EXISTS first    11.09 p50     9.91 ms | OPTIONAL first    17.50 p50    18.54 ms | rows 10395
  kind0 without any `calls` edge, either way EXISTS first    12.61 p50     8.55 ms | OPTIONAL first    31.96 p50    32.01 ms | rows 1027
  kind0 reaching kind1 in 1..3 `calls`       EXISTS first    39.25 p50    39.49 ms | OPTIONAL first    49.20 p50    50.35 ms | rows 8034
```

Reading: on the check query of the issue ("nodes of one kind without an incoming edge of a type") `EXISTS` takes about half the time of the workaround at every size (p50 0.33 against 0.65 ms at 10k, 9.6 against 18.4 ms at 200k nodes), and the same for the positive test. Both are linear in the nodes scanned (the label scan reads every node, 90 % of which are dropped by the label), so the per-node cost of the existence test is what differs: no row is built per edge, no aggregation. A node with many matching edges gains more (the test stops at the first one; the workaround visits every edge): the test `an_existence_test_stops_at_the_first_match_and_counts_its_steps` shows a hub with 10 000 edges answered within 15 000 steps where the workaround stops at the budget. The variable-length row gains least (1.0 to 1.3 times): the breadth-first end-node search dominates,. The "first" column of `EXISTS` is the first query of the session (it builds the query store), not a property of `EXISTS`.

Not measured: a quiet machine, graphs with high-degree nodes through the session (only the step-count test), `min >= 2` (not part of this change), other stores than the resident model.
