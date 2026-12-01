# Content in columns and property indexes (#304), 2026-12-01

Before: revision 08513c8 (map form, no property index). After: the change of this branch. Same machine, same driver files.

## Machine, build, inputs

- Apple M3, macOS 26.0, rustc 1.99.0, `--release` (thin LTO). Not an idle machine: other processes were running
  (load average 4 to 6 during the runs), so the times are **indicative**, the ratios are large enough not to depend on it.
  One run per figure (the p50 of 15 queries at 200k, 5 at 1M). Memory figures are counted at the allocator and do not depend on load.
- Time: `crates/runtime/tests/query_store_bench.rs` (seed 318; 10 kinds; about 800 B of 12 scalar properties per node; imported
  with `levelOfDetail: {depth: 0}`), `QS_SIZES=200000` and `QS_SIZES=1000000 QS_RUNS=5`, one test at a time (`--exact --test-threads=1`).
- Memory: `benchmarks/session-memory/src/bin/content-memory.rs` (counting allocator; the change log, which keeps the JSON of
  every payload, is released before the count, as the content alone is the question).

## Queries (ms, p50; "first" in brackets is the first run, which builds an index)

| Query | 200k before | 200k after | 1M before | 1M after |
|---|---|---|---|---|
| property equality, int (unique) | 52.9 | 0.02 (first 1.7) | 400.9 | 0.02 (first 11.9) |
| property equality, string (unique) | 79.9 | 0.02 (first 12.0) | 542.7 | 0.02 (first 103.6) |
| property equality, string, no match | 69.6 | 0.02 (first 11.4) | 487.0 | 0.02 (first 68.2) |
| label + property equality + count | 13.4 | 0.03 (first 4.4) | 109.0 | 0.04 (first 23.6) |
| label + range filter `n.loc > 4000` + count (scan) | 13.1 | 1.58 | 114.8 | 22.1 |
| ORDER BY uid DESC LIMIT 50, one label | 17.6 | 0.61 | 142.7 | 3.2 |
| ORDER BY name SKIP 5000 LIMIT 50 | 163.7 | 0.04 (first 0.05, the index of `name` was built by the equality query before it) | 1072.0 | 0.04 |
| anchored 1 hop, `*1..3`, count by label, `RETURN 1` | unchanged (0.01 to 0.08) | unchanged | unchanged | unchanged |

The first run of a query that needs an index builds it: the sorted positions of the nodes that have the key (4 B per node,
plus 2 bits), about 1.7 ms (ints) to 12 ms (strings) at 200k and 12 to 104 ms at 1M, once per key until the column or the
graph changes. Equality is a binary search in that index; an `ORDER BY` page walks it. Reads without an index (the range
filter) are 8 to 5 times faster: no look-up by id and no JSON conversion.

## Loading and changing

Three revisions, back to back on the same machine, release builds, `query_store_bench` with the request text of each chunk of
10 000 nodes built outside the timed section (only `EngineSession::run` is timed: parsing the text, applying, the change log):
"before" is origin/main 08513c8, "columns" is ee79bc2 (first commit of the PR), "columns + counts" is the head after the
commit that follows it (unknown-id counts kept incrementally, change log moved instead of copied). Machine: Apple M3, macOS 26.0,
rustc 1.99.0; the load average (1, 5, 15 minutes) was 4.1 6.9 8.2 at 200k and 4 to 10 during the 1M runs (other agents were
working on the machine), so the times are indicative.

| Payload load of all nodes (12 keys each, engine only) | before | columns | columns + counts |
|---|---|---|---|
| 200k nodes | 4 239 ms | 1 180 ms | 670 ms |
| 1M nodes | 180 728 ms | 31 320 ms | 4 086 ms |

| 200k nodes, payload of 100 values (`query_columns_patch_bench`, load average 5.7 6.6 7.4) | before | columns | columns + counts |
|---|---|---|---|
| the first after a patch | 372 ms | 39 ms | 35 ms |
| the next one, no patch between | 381 ms | 37 ms | 0.12 ms |
| patch of one added and one changed node | 303 ms | 306 ms | 296 ms |

What is left in the first payload after a patch is the id tables of the new source graph (made once per graph, 200k nodes
and edges: about 35 ms) and the count of content that names ids the graph lacks, which a patch invalidates and the next payload
counts again. A payload that follows another one counts only the ids it touches. The tables are heap the session keeps
(`memory` part `contentIds`): the heap estimate after the queries went from 317 to 330 MB at 200k and from 1 558 to 1 642 MB at 1M.
The change log still keeps the JSON of each payload (what a replica reads); a request read from text moves its parts into it
instead of cloning them (`run`); a request passed as a `Value` (`run_value`) is cloned as before.

The queries of the table above were run again on the same three revisions in the same session (same ratios: for example
equality on a unique string 78.7 ms before, 0.02 ms after at 200k; 967 ms and 0.02 ms at 1M; `ORDER BY name SKIP 5000
LIMIT 50` 159.8 ms before and 0.03 ms after at 200k, 1 742 ms and 0.04 ms at 1M; first-use index builds 1.7 to 10.6 ms at
200k, 10 to 80 ms at 1M).

## Memory of the content (counted heap, B per node)

| Nodes | Schema | Before | After |
|---|---|---|---|
| 100k | 5 keys, same on every node | 759 | 114 |
| 100k | 20 keys, same on every node | 2 846 | 298 |
| 1M | 5 keys | 762 | 140 |
| 100k | mixed: 10 kinds, 5 shared keys + 5 of the kind's own, `status` int on even kinds and string on odd, nodes in graph order (kinds take turns) | 1 358 | 626 |
| 100k | the same, one kind after another | 1 343 | 185 |
| 1M | the same, kinds take turns | 1 360 | 652 |
| 1M | the same, one kind after another | 1 341 | 205 |

The session's own estimate (`memory`, parts.content) is within 5 % of the counted figure after the change (before: the 5-key
case 753 against 759; the mixed case was estimated at 2 168 against 1 358 counted).

What the table says about kind-specific schemas: a column is stored in pages of 1 024 rows that exist only where a row has a
value, and each page is typed on its own. When the rows of a kind are close in the order the ids came (a payload that
lists one kind after another) a key one kind uses costs only the pages that kind fills (185 B per node), and `status` is typed per
page. When kinds take turns, every page holds a bit of every kind's keys: each kind-specific column has all its pages
allocated (8 B per row for an integer, though only a tenth of the rows have a value) and `status` is generic in every
page, hence 626 against 185. A family per `(kind, key)` would give the first figure whatever the order; see the PR for why this
change did not do it.

## Not measured

A build with the default features (without `query`) was not timed; the content change does not touch it. WASM and 32-bit
timings were not taken.
