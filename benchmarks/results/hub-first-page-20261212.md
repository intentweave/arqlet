# Hub `[*1..3]` first page on a scope session (ADR 0044 addendum, 2026-12-12)

The query `MATCH (n {id: <hub>})-[*1..3]-(m) RETURN count(DISTINCT m) AS c` on the scope session of the #586 synthetic graph (seed 586,
176,000 nodes, 385,605 edges; a 3,000-member subtree opened with `layout: "defer"`; the hub `h.hubs[0]`, degree 2,600, is not a member).
Before this change it answered `demandTooLarge` and no rows (`serve-targets-20261212.md`). Now it takes `demand.onTooLarge: "page"`.

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 27.2.1, rustc 1.99.0, `--release` (thin LTO), cargo feature `query`.
- **Revisions.** Rows A: the binary built from `439ecb48` (branch `hub-first-page`, clean tree), the final code of the review fixes
  (default `maxDemand` 1,000 in page mode, bounded left-out set, query hash in the token). Rows B (k = 10,000, an earlier run): built from
  `e410f99d` plus the driver's `PAGE_LIMIT` and trace lines (a working-tree edit, committed as `3a2076f7`), where the engine code had no
  default of 1,000 and no token bound; the rows are kept for the comparison of k, not as the final code.
- **Load:** shared machine. 1-minute load average: A 23 to 25; B 25 to 49. Wall times are inflated by an unknown factor; **instructions retired
  (`Mi`) do not move with load and are the figure to compare between rows.**
- **n:** 3 repetitions per row. **p95 is not measured**: with n = 3 the "p95" column is the maximum, and no claim about a p95 is made.
- **Command:** `target/release/examples/scopes_memory ops 7 traverse` (cases `var-length 1..3, hub` and `var-length 1..3 first page, hub`);
  rows B with `PAGE_LIMIT=<k>`.

| Row | k (`maxDemand`) | rounds | engine Minstr p50 | engine ms p50 / max (n=3) | host ms p50 | load | loaded nodes / edges | left out | answer |
|---|---|---|---|---|---|---|---|---|---|
| A: no key, the refusal | 10,000 (the default without the key) | 3 | 4,109 | 339 / 342 | 50 | 25 | n/a | n/a | `demandTooLarge`, no rows |
| A: first page | 1,000 (the default of page mode) | 4 | 5,446 | 468 / 489 | 64 | 23 | 38,622 / 20,360 | 4,285 | incomplete page, `rows: "unknown"` (count) |
| B: first page | 1,000 (set by `PAGE_LIMIT`, earlier code) | 4 | 5,445 | 982 / 1,955 | 128 | 49 | 38,622 / 20,360 | 4,285 | same |
| B: first page | 10,000 | 4 | 34,764 | 8,367 / 8,793 | 430 | 25 | 103,806 / 110,431 | 1,032 | incomplete page, `rows: "unknown"` (count) |

Demands per round: k = 10,000: 67, 2,564, 10,000 (1,032 left out); k = 1,000: 67, 1,000 (1,564 left out), 1,000 (4,285 left out in all).

**Size of the `leftOut` token (measured, rows A):** 4 bytes in round 0 (empty), 160,555 bytes (about 157 KiB, 1,564 ids) after round 1, and
**443,053 bytes (about 433 KiB, 4,285 ids)** after round 2, the one the host sends back with the last round. That is within the bound
(10,000 ids, 1 MiB of ids); at k = 10,000 the set was 1,032 ids.

## Reading

- By instructions, the first page at k = 1,000 costs 5,446 Mi against 4,109 Mi for the refusal (1.33 times), and 34,764 Mi at k = 10,000
  (6.4 times the k = 1,000 page). Wall time follows instructions at a comparable load: 468 ms for the page against 339 ms for the refusal in rows A.
- The 1 s traversal target is met by the page at k = 1,000 in rows A (n = 3, load 23, maximum 489 ms) and **not** at k = 10,000 (8.4 s at load 25).
  Rows B at k = 1,000 (982 ms, maximum 1,955 ms at load 49) are the same work at twice the load. No p95 claim.
- The cost is the repeat: the blocks of the cut round are validated again by every later round of the page (a follow-up lever, ADR 0044 addendum).
- The choice of 1,000 is from this one graph and one hub; the sweep k = 250 to 5,000 on an idle machine is open.
- Not measured: the second page, an idle machine, a wire size beyond the token bytes above.
