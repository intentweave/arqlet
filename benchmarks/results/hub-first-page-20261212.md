# Hub `[*1..3]` first page on a scope session (ADR 0044 addendum, 2026-12-12)

The query `MATCH (n {id: <hub>})-[*1..3]-(m) RETURN count(DISTINCT m) AS c` on the scope session of the #586 synthetic graph (seed 586,
176,000 nodes, 385,605 edges; a 3,000-member subtree opened with `layout: "defer"`; the hub `h.hubs[0]`, degree 2,600, is not a member).
Before this change it answered `demandTooLarge` and no rows (`serve-targets-20261212.md`). Now it takes `demand.onTooLarge: "page"`.

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0, `--release` (thin LTO), cargo feature `query`.
- **Revision:** branch `hub-first-page`, code of `e410f99d` plus the driver's `PAGE_LIMIT` and trace lines (committed after; they change only the driver).
- **Load:** **very high and shared**: 1-minute load average 25 to 69 during the rows below (given per row). Wall times are inflated by an unknown
  factor; instructions retired (`Mi`) do not move with load and are the figure to compare.
- **n:** 3 repetitions per row (the hub rows of the driver), so "p95" is the maximum. No claim of a stable p95.
- **Command:** `PAGE_LIMIT=<k> target/release/examples/scopes_memory ops 7 traverse` (the case `var-length 1..3 first page, hub`); the row
  `var-length 1..3, hub` (no key) is from the same binary's run at load 42.

| Row | maxDemand k | rounds | engine ms p50 / max (n=3) | engine Minstr p50 | host ms p50 | load | loaded nodes / edges | left out (still open) | answer |
|---|---|---|---|---|---|---|---|---|---|
| no key (refusal) | 10,000 | 3 | 1,131 / 1,711 | 4,109 | 262 | 42 | n/a | n/a | `demandTooLarge`, no rows |
| first page | 1,000 | 4 | 982 / 1,955 | 5,445 | 128 | 49 | 38,622 / 20,360 | 4,285 | incomplete page, `rows: "unknown"` (count) |
| first page | 10,000 (default) | 4 | 8,367 / 8,793 | 34,764 | 430 | 25 | 103,806 / 110,431 | 1,032 | incomplete page, `rows: "unknown"` (count) |

Demands per round: k = 10,000: 67, 2,564, 10,000 (1,032 left out); k = 1,000: 67, 1,000 (1,564 left out), 1,000 (4,285 left out in all).
The `leftOut` token of the k = 1,000 page carries 4,285 ids of about 100 characters each (hundreds of KB, estimated, not printed: the driver keeps `leftOutTokenBytes` in the answer, which the row output truncates).

## Reading

- The page is **an answer** where there was none, but at the default limit it costs 34.8 GI (8.4 s at load 25): the 10,000 blocks of the cut round
  are validated again by the final round and are the cost. The 1 s target for a hub traversal is **not met at the default `maxDemand`**; at k = 1,000
  the page took 982 ms p50 at load 49 (5.4 GI, 38,622 nodes), within 1 s at p50 on a loaded machine, n = 3, not demonstrated for p95.
- The first page is a function of k: a smaller k is a smaller, cheaper page and more pages to fetch. A host that wants the 1 s target asks with a small
  `maxDemand` (about 1,000 here), and fetches `after` for more.
- The count in these rows is a lower bound the engine does not claim (`rows: "unknown"`); a monotone `RETURN DISTINCT m.id` would be `subset`.
- Not measured: the second page, the byte size of the left-out token on the wire, an idle machine.
