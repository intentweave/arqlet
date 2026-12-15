# `graphForm`: `query` on a compact session against a flat one (#605, ADR 0048 stage 2, PR 6 slice 1; 2026-12-15)

What this measures: the wall time of three `query` requests on the structure-only session of `graph-form-20261215.md` (`import` with
`limit: 1000`, `layout: "defer"`), once flat and once compact, and the engine's `memory` total before and after them. Nothing else is
claimed. A single run per form, each request three times (the first, and the least of the second and third), so the figures are
indications: the machine was loaded.

## Conditions

- **Machine:** Apple M3 (8 cores), macOS (Darwin 27.2.0), rustc 1.99.0, **shared and heavily loaded** (1-minute load average 50 to 60 at
  the runs). Times are wall time, not instructions: do not read ratios closer than a factor of two.
- **Build:** `--profile fast` (release optimisation level, no LTO), `--features query,graph-form-env`, example `structure_memory`.
- **Revision:** branch `interning-pr6-compact-reads` from `interning-pr5-graphform` (PR #815) plus this change (uncommitted when measured).
- **Driver:** `STEPS=query GRAPH_FORM=<form> LIMIT=1000 SEED=583 structure_memory session F.json` (the `STEPS=query` step is new).
- **Input:** `graph180k` (180,000 nodes, 400,000 edges, 580,000 elements; the generated graph of `graph-form-20261215.md`, seed 583).
- **Requests:** `count`: `MATCH (n) RETURN count(n)`; `kind-count`: `MATCH ()-[e]->() RETURN e.kind, count(*) ORDER BY e.kind LIMIT 5`;
  `one-hop`: `MATCH (a {id: $id})-[e]->(b) RETURN e.kind, b.id LIMIT 20`.

## Result (microseconds)

| request | flat first | flat later | compact first | compact later |
|---|---|---|---|---|
| `count` | 290,455 | 39 | 148,194 | 344,813 |
| `kind-count` | 560,120 | 434,504 | 2,812,021 | 2,962,546 |
| `one-hop` | 188 | 66 | 411,702 | 383,848 |

`memory` total: flat 215,279,654 B before, 246,452,452 B after (the kept query index, part `queryCache`, +31.2 MB); compact 21,322,674 B
before and **21,322,674 B after** (no `queryCache`, no `fullGraph`: nothing was kept and nothing was thawed).

## Reading

- The compact session answers the same bytes (tests) and stays at the compact level, but **every request builds its query store over the
  columns** (the index of ids, one pass over 580,000 elements, decoding each id) and drops it: an index-bound request such as `one-hop`
  costs about 0.4 s on the compact session against 0.07 ms on the flat one with its kept index. The flat first `count` built that index
  (0.29 s); the later `count` is answered from it. A request that scans (`kind-count`) costs about 5 to 7 times the flat one here, the
  decoding of an edge per row. The compact `count` (0.15 s first, 0.34 s later) shows the noise of the loaded machine: one run, do not
  read it as a difference between first and later.
- The trade is the 31 MB (+14 %) that a flat session grows by with a kept index, against a per-request cost that does not depend on what
  the request asks. A kept compact index (a `ModelIndex` over the columns, part of `queryCache`) would close most of the gap and is not
  built: it needs the query store's kept structures (`Whole`, `GraphRef`) to hold a compact graph.

## Not measured

Instructions, RSS, any operation but `query`, a second graph shape (`short180k`), repeated runs.

## Addendum: a kept index and `find`, `neighbourhood`, `details` on the compact base (PR 6 slice 2; 2026-12-15)

Same machine, build, driver and input as above (loaded M3, `--profile fast`, `graph180k`, seed 583, `limit` 1000, one run each,
`STEPS=query`, now with `find` (`member1`, limit 20), `neighbourhood` (anchor, 2 hops) and `details` (anchor)); revision: branch
`interning-pr6-compact-reads-b` from PR #820's branch plus this change (uncommitted when measured). Microseconds, first request and
the least of the next two.

| request | flat first | flat later | compact first | compact later |
|---|---|---|---|---|
| `count` | 238,419 | 45 | 185,040 | 69 |
| `kind-count` | 274,266 | 253,895 | 856,421 | 850,730 |
| `one-hop` | 176 | 72 | 236 | 94 |
| `find` | 69,437 | 60,462 | 563,992 | 246,101 |
| `neighbourhood` | 1,360 | 38 | 1,499 | 320 |
| `details` | 84 | 14 | 103 | 87 |

`memory` total after the six requests: flat 246,452,452 B (part `queryCache` 31,172,798 B); compact **55,456,806 B** (the base 21.3 MB
before, `queryCache` 34,134,132 B; `compactGraph` unchanged, no `fullGraph`, nothing thawed).

- **The kept index** is the `ModelIndex` the flat session keeps, built over the columns (`GraphRead`, `indexed()`): it was already
  `u32` positions and CSR rows, and it holds no copy of an id, so there is no more compact form of it to build. Its cost is therefore the
  flat one: the cache is +34.1 MB on the compact session against +31.2 MB on the flat one (the 3 MB more is the tree and the view's
  structure that `find`, `neighbourhood` and `details` also keep, which flat counts in the same part; the id tables are 12.6 MB of it,
  slots of 8 bytes at a load of one half). It is **not** well below flat's; it is built lazily on the first read, as the flat one is,
  and `import` drops it. The saving of the compact form stays the base: 55.5 MB against 246.5 MB after the reads (-77 %), 95.6 B per
  element against 424.9 B. A smaller index (a sorted id table of 4 bytes a slot, a load above one half) is a trade of lookup time
  that was not tried.
- **Latency.** With the index kept, an index-bound request is within about 1.3 times the flat one (`one-hop`, `details`, `neighbourhood`
  first request); `count` later is the kept count. Where the answer decodes many nodes the cost is the decoding: `kind-count` 3 times
  (an edge decoded per row), `find` 4 to 8 times (every node of the graph decoded, as the flat search scans every node). A later
  `neighbourhood` is 8 times a flat one (0.32 ms against 0.04 ms) and a later `details` 6 times (0.09 against 0.014): each
  access decodes an owned node or edge. All single runs on a loaded machine.
