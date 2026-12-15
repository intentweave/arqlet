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
