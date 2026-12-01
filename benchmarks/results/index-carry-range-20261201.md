# Property indexes across patches and range seeks (#344 items 2 and 3), 2026-12-01

Before: origin/main 19abdcb (a patch drops the row maps and indexes; range filters scan). After: this change (`index-344`),
the same driver file (`crates/runtime/tests/query_store_bench.rs`: `query_carry_bench` and `query_store_bench`, which have the
range queries added; the file is the same on both revisions).

## Machine, build, load

Apple M3, macOS 26.0, rustc 1.99.0, `--release` (thin LTO), one test at a time (`--exact --test-threads=1`), p50 of 5 runs at
1M and 15 at 200k; one measurement per figure, so the small differences are noise. **The machine was shared and loaded**:
load average (1, 5, 15 minutes) at the start of the base runs 6.9 11.9 17.1 (200k carry), then 13.2 37.4 31.3 to 7.1 32.4 29.8
(1M runs); at the start of the runs after the change 8.8 23.3 26.5, at their end 6.8 20.6 25.3. The ratios below are far larger
than that noise, the absolute times are indicative.

## First query after a patch (p50, ms; indexes held before the patch, content untouched)

Patch `add`: one node added, one kind changed. Patch `remove`: also one node removed. Queries: equality on `uid`, an ORDER BY
page on `name`, `n.loc > 4990` with `count`.

| | patch (before / after) | equality uid | ORDER BY name page | range loc > 4990 |
|---|---|---|---|---|
| 200k add, before | 69.4 | 7.64 | 10.85 | 12.52 |
| 200k add, after | 73.2 | 0.06 | 0.05 | 0.15 |
| 200k remove, before | 79.6 | 23.60 | 10.98 | 12.66 |
| 200k remove, after | 88.6 | 13.87 | 0.06 | 0.15 |
| 1M add, before | 365.6 | 55.70 | 58.44 | 61.95 |
| 1M add, after | 354.9 | 0.08 | 0.06 | 0.56 |
| 1M remove, before | 418.2 | 169.17 | 59.17 | 61.95 |
| 1M remove, after | 454.4 | 114.62 | 0.07 | 0.76 |

After the change the counters say `builds 1, carried 10, indexes_carried 30, row_maps_carried 10` (3 indexes over 10 patches
per mode; before: `builds 1, carried 10`, the indexes were made again). What remains in the `equality uid` cell of the
`remove` rows is not an index: a patch that removes ids makes the count of content that names ids the graph lacks
(`ignored`) be counted again by the next query (`recount`, an id look-up for every content entry: 14 ms at 200k, 115 ms at
1M, the same before and after). The cost of carrying is inside the patch time: no difference outside the noise for `add`; for
`remove` at 1M the patch is about 36 ms longer in this run (three indexes renumbered, 1M entries each), against 55 to 60 ms
saved per index by the first query; indexes that nothing queries again are carried for nothing.

## Range filters (ms, p50; "first" in brackets builds the index of the key when it is not there)

| Query (no label unless said) | 200k before | 200k after | 1M before | 1M after |
|---|---|---|---|---|
| `loc > 4990` (about 0.2 % of nodes) + count | 12.14 | 0.06 (first 0.13, the index of `loc` was made by the query before) | 60.95 | 0.19 (first 0.59) |
| `loc > 4000` (about 20 %) + count | 13.35 | 3.56 (first 5.44) | 72.33 | 28.89 (first 30.43) |
| `score >= 99.5` (float, about 0.5 %), the ids | 11.15 | 0.25 (first 5.12) | 56.53 | 1.27 (first 31.54) |
| `name STARTS WITH 'name12345'` + count | 18.56 | 0.02 (first 0.04) | 92.72 | 0.02 (first 0.07) |
| `n:kind3`, `loc > 4000` + count | 1.50 | 0.72 (first 5.71) | 15.00 | 8.45 (first 42.25) |

Where a range holds a good part of the nodes the gain is the candidates only: the rows are still made and the filter still
evaluated for each, as the scan does. The first run of a query on a key that has no index yet pays the build, once per key
until the column or the graph changes (a build costs what it did for equality, `content-columns-20261201.md`).

## Checks

Byte-identical answers, counted steps and errors: `crates/runtime/tests/content_columns.rs` (range queries in every shape,
budgets and row limits, against the scan over the map form, across payloads, patches with removals and additions; and
`carried_indexes_answer_as_fresh_ones`, a session that carries against one that builds again, with `QueryCache::verify`
comparing the kept maps and indexes with fresh builds element by element) and `tools/content-differential.py` against a
`layout-command` built from 19abdcb (12 seeds, 60 steps, 47 968 answers identical).

## Not measured

WASM and 32-bit timings; a graph with several hundred indexed keys (the carry costs one pass per held index per patch); the
patch of many nodes (`k` of 100 or 1000).
