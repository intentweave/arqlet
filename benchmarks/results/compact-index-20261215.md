# A smaller kept query index (#583, #605; 2026-12-15)

What this measures: the heap the kept query index (`queryCache`, `ModelIndex` and what `find`, `neighbourhood`, `details` keep beside it)
holds after the six reads of `graph-form-reads-20261215.md`, and the latency of those reads, before and after this change. Nothing else is
claimed.

## Conditions

- **Machine:** Apple M3 (8 cores), macOS (Darwin 27.2.0), rustc 1.99.0, **shared and very heavily loaded** (1-minute load average 40 to 240
  during the runs, other agents building). Times are wall time: read them as indications, not ratios. Sizes are exact (`memory`, counted
  from lengths and capacities) and do not depend on load.
- **Build:** `--profile fast`, `--features query,graph-form-env`, example `structure_memory` (before: binary of main at 68a16cab; after: this
  change; both built from the same tree apart from it).
- **Driver:** `STEPS=query GRAPH_FORM=<form> LIMIT=1000 SEED=583 structure_memory session graph180k.json`, input `graph180k` (180,000 nodes,
  400,000 edges, 580,000 elements), two runs of each binary and form, interleaved. Microseconds, first request and the least of the next two.

## Breakdown of the +34.1 MB before (compact session, bytes; elements: 180,000 nodes, 400,000 edges)

| part | bytes | per element | note |
|---|---|---|---|
| id table of nodes | 4,194,304 | 7.2 | 524,288 slots of 8 B (hash half and position), load 0.34 |
| id table of edges | 8,388,608 | 14.5 | 1,048,576 slots of 8 B, load 0.38 |
| `edges` (position, source, target) | 6,291,456 | 10.8 | 12 B an edge, but the vector's capacity was 524,288 (grown by pushes) |
| adjacency out (CSR) | 2,320,004 | 4.0 | `u32` offset per node and edge id per edge |
| adjacency in (CSR) | 2,320,004 | 4.0 | |
| label postings and `label_of` | 1,314,953 + 720,000 | 3.5 | the lists' capacities were up to twice their length |
| tree of nodes (`details`, `find`, `neighbourhood`) | 2,145,728 | 3.7 | not the index |
| view structure | 2,651,115 | 4.6 | not the index |
| kept view data | 3,784,523 | 6.5 | not the index |
| **total `queryCache`** | **34,134,132** | **58.9** | |

The index is 25.55 MB of it; 12.6 MB are the two id tables (they hold no id, but 8 B a slot at a load of about a third) and 1.5 MB are
unused capacity of `edges`. No id string, kind string or per-edge copy is in the index; the "reuse the base's columns" lever has little to
take: the base has no id lookup of its own (only `ends`, which the index already reads), and a node id decodes through its parent chain, so
the tables keep a one-byte tag to avoid decoding the ids of other slots.

## Change

- `arqlet_model::ids::Table`: slots are a `u32` position plus a `u8` tag in a second array (5 B, was 8 B); the start slot is the low half of
  the hash scaled to the table length (no power of two needed). A table of a graph read through columns (`GraphRead::indexed()`, the compact
  form) is built dense (`Table::first_dense`, `last_dense`): 1.7 slots an id (load 0.59), 8.5 B an id against 20 to 40 B. A table that is
  patched keeps the old sizing (room for `renumbered`); a patch of a dense table builds it anew. The probe bound (`MAX_RUN`) and its fall
  back to a sorted list are unchanged.
- `ModelIndex::new`: `edges`, `unresolved` and the postings lists give back their spare capacity.

## Result

| `memory`, after the six reads | before | after | change |
|---|---|---|---|
| compact: `queryCache` | 34,134,132 B (58.9 B/element) | 24,345,876 B (42.0 B/element) | -9.79 MB (-28.7 %) |
| compact: total | 55,456,806 B (95.6 B/element) | 45,668,550 B (78.7 B/element) | -17.7 % |
| flat: `queryCache` | 31,172,798 B | 24,367,934 B | -6.80 MB (-21.8 %) |
| flat: total | 246,452,452 B | 239,647,588 B | -2.8 % |

Latency (microseconds, first / later; two runs, before then after; load 40 to 240):

| compact | before run 1 | before run 2 | after run 1 | after run 2 |
|---|---|---|---|---|
| `count` | 203,534 / 75 | 161,783 / 74 | 576,463 / 96 | 150,045 / 71 |
| `kind-count` | 933,010 / 2,260,587 | 1,479,740 / 1,578,322 | 4,015,899 / 2,971,368 | 2,327,563 / 2,128,511 |
| `one-hop` | 515 / 105 | 488 / 105 | 1,274 / 108 | 261 / 104 |
| `find` | 1,150,369 / 393,755 | 913,584 / 390,959 | 1,522,690 / 617,146 | 514,478 / 387,375 |
| `neighbourhood` | 5,158 / 283 | 6,821 / 295 | 4,276 / 290 | 3,413 / 313 |
| `details` | 516 / 77 | 569 / 82 | 467 / 83 | 470 / 88 |

| flat | before run 1 | before run 2 | after run 1 | after run 2 |
|---|---|---|---|---|
| `count` | 670,563 / 99 | 406,008 / 81 | 387,938 / 46 | 200,168 / 36 |
| `kind-count` | 1,219,341 / 1,095,738 | 394,705 / 398,848 | 707,907 / 664,746 | 245,036 / 223,611 |
| `one-hop` | 251 / 218 | 247 / 121 | 253 / 179 | 156 / 64 |
| `find` | 188,852 / 172,080 | 141,400 / 145,349 | 155,293 / 107,762 | 52,102 / 49,367 |
| `neighbourhood` | 1,201 / 39 | 1,142 / 39 | 1,200 / 41 | 978 / 34 |
| `details` | 41 / 15 | 31 / 14 | 36 / 15 | 30 / 13 |

## Reading

- The index shrinks by 9.8 MB on the compact session (the cache from 34.1 to 24.3 MB); the rest of the cache is the tree (2.1 MB), the
  view structure (2.7 MB) and the kept view data (3.8 MB) of the `limit: 1000` view, which this change does not touch, and 15.6 MB of index.
- Latency: no read is slower beyond the spread between the two runs of one binary (a factor of two to four at this load). The lookups that
  the dense table touches (`one-hop`, `details`, `neighbourhood`, later requests) are within 1.0 to 1.1 times; the first compact `one-hop`
  of after run 1 (1,274 us) against 261 us in run 2 shows the noise. `kind-count` and `find` scan; they do not use the tables. Do not read any
  single figure as a speedup.
- A lookup of an id reads the tag byte before the id, so an absent id costs about 3 tag reads at this load instead of one slot read.

## Not done, not measured

- `edges` as 8 B an edge (the position is the identity for a graph without unresolved edges): 1.6 MB, a change through every reader of the
  index. A lazy edge-id table (3.4 MB, only `{id: ...}` on edges needs it). Smaller `tree` and `ViewData`.
- Instructions, RSS, a second graph shape (`short180k`), a quiet machine, more than two runs.
