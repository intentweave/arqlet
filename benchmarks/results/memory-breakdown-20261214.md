# Memory of a structure-only session: the breakdown, and the gap to RSS (#766, 2026-12-14)

What a host sees for a session imported with `layout: "defer"` and no properties: the `memory` estimate, the process RSS, and where
the difference is. Builds on `structure-memory-20261213.md` (#583), whose driver this extends. The engine change of this branch is
the provisional field `breakdown` of the `memory` answer (the estimate by what the bytes hold); nothing else in the engine changed.

## Machine, build, revision, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and heavily loaded**: the 1-minute load
  average was 23 to 53 during the runs (`uptime` after each run). The heap figures (counting allocator, `live`) and the estimate do
  not depend on load and are identical in every run. RSS does: see the noise rows below.
- **Build:** `cargo build --release -p arqlet-runtime --example structure_memory` (thin LTO), one process per run, no `query` feature.
- **Revision:** `origin/main` at `b684ab83` plus this branch's commit (`git log -1 -- benchmarks/results/memory-breakdown-20261214.md`).
- **Driver:** `crates/runtime/examples/structure_memory.rs`: new shapes `short180k` and `short1m`, `session` with the stages of the
  import (`measure: stage`), `LIMIT` (default 1000) and `STEPS=import`, the JSON size, `ru_maxrss`, and the engine's `breakdown`
  printed with each reading. `components` prints the typed graph as parsed (before `shrink_to_fit`). The request is built at its exact
  size (one copy of the input, as a host that hands the engine a string gives it).
  `structure_memory gen SHAPE PATH` writes the input (seed 583); nothing is committed. Raw lines are not committed: the tables
  below are the runs' figures.
- **Units:** bytes, MB = 10^6 bytes. `memory()` is the answer's `total`; `live` is the counting allocator's requested bytes above the
  start of the process; `live16` rounds each block to the 16-byte granule of the platform malloc; RSS is `ps -o rss` after the import
  returned and the request was dropped and the allocator was asked to give back its free pages (`malloc_zone_pressure_relief`);
  `maxRSS` is `ru_maxrss`. Per element = per node or edge. Runs: 3 per row (1 for the lever's `graph180k` row).

## Shapes

Structure only: ids, kinds, parent, edges with types and ids; no labels, no properties.

| shape | nodes | edges | JSON | id length (nodes, mean) | notes |
|---|---|---|---|---|---|
| `short180k` | 180,000 | 400,000 | 65.1 MB | 23.5 | ids like `method:<16 hex>`, edges `call:<16 hex>`: the shape of a code export (no shared prefix); closest to the host's 120 B per element |
| `graph180k` | 180,000 | 400,000 | 174.4 MB | 120 | the #583 shape: `<source>::<type>:<path>`, a child's path extends its parent's |
| `short1m` | 1,000,000 | 2,200,000 | 359.1 MB | 23.5 | `short180k` at 1M nodes |

Import: `limit: 1000`, `layout: "defer"`, `scene: false` (the ordinary bounded session; the whole graph is held chunked as
`fullGraph`, the 1,000-node selection as `sourceGraph` and `viewGraph`).

## 1. The estimate, by what it holds (`breakdown`, structure only)

| | `short180k` | B/el | share | `graph180k` | B/el | share | `short1m` | B/el | share |
|---|---|---|---|---|---|---|---|---|---|
| `records` (104-byte node and edge structs) | 61.8 | 106.6 | 60.6 % | 61.8 | 106.6 | 28.9 % | 334.4 | 104.5 | 60.5 % |
| `idCopies` (`parentId`, `source`, `target`) | 23.4 | 40.3 | 22.9 % | 118.3 | 204.0 | 55.4 % | 126.9 | 39.7 | 23.0 % |
| `ids` (own ids of nodes and edges) | 12.9 | 22.3 | 12.7 % | 29.6 | 51.0 | 13.9 % | 70.0 | 21.9 | 12.7 % |
| `kindsAndLabels` | 3.9 | 6.7 | 3.8 % | 3.9 | 6.7 | 1.8 % | 21.2 | 6.6 | 3.8 % |
| `adjacency`, `indexes`, `caches`, `changeLog`, `content`, `other` | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `layoutState` (a pending layout and the empty snapshot) | 0.0005 | 0 | 0 | 0.0005 | 0 | 0 | 0.0005 | 0 | 0 |
| **`memory()` total** | **102.0** | **176** | | **213.7** | **368** | | **552.5** | **173** | |
| live heap | 101.0 | 174 | | 211.4 | 365 | | 551.5 | 172 | |
| live16 (granules) | 120.9 | 208 | | 228.8 | 394 | | 660.2 | 206 | |

The estimate and the live heap agree to 1 % on all three (as in #583). Two things it does not count are the granules (+19.7 % on the
short ids, +8.2 % on the long ones: many strings of 16 to 32 bytes) and everything transient. After the first view `layoutState`
becomes 16.2 MB (`short180k`; 28 B per element, a 1,000-node view); after the first `neighbourhood` read `caches` becomes 28.0 MB
(48 B per element; the query index) and `adjacency` stays 0 (the structure's own index is only built for a view or patch).
In a structure-only session the three of `ids`, `idCopies` and `records` are 96 % of the estimate on short ids (`short180k`: 96.2 %).

The `memory` test (`crates/runtime/tests/memory_breakdown.rs`) checks that the eleven categories add up to `total` to the byte (the
stated tolerance is none: every part of `parts` goes into one category) on a tree, a graph with parallel edges and a self-loop, and a
star, with the bounded and the whole-graph import, structure only, after the first view, after a read, and after a write.

## 2. Estimate against RSS, and the gap

`short180k` (580,000 elements), steady state after the import, 3 runs (`liveBytes` and `memory()` identical in every run):

| reading | MB | per element |
|---|---|---|
| JSON input | 65.1 | 112 B |
| `memory()` | 102.0 | 176 B |
| live heap of the session | 101.0 | 174 B |
| live16 (allocator granules) | 120.9 | 208 B |
| RSS above the start of the process | 359 to 369 (3 runs) | 619 to 636 B; **3.5 to 3.6 times `memory()`** |
| peak live heap during the import | 307.5 | |
| `maxRSS` | 479.5 | |

Where the 307.5 MB peak comes from (an arithmetic sum of separately measured items, not a trace; it reconciles to 0.4 %):

| item | MB | measured by |
|---|---|---|
| the request text (one copy of the input, held by the caller while the import runs) | 65.1 | `stage` lines |
| the typed graph as the parse leaves it (serde's lists have room: 262,144 nodes and 524,288 edges for 180,000 and 400,000; 20.0 MB of it is that room) | 121.2 | `components`, "typed graph as parsed" |
| the whole-graph index of the import (id table, parents, container flags, edge ends) | 20.1 | `components`, `GraphIndex::of_shared` |
| the chunked whole graph (`fullGraph`), built as a copy while the parsed graph is alive | 99.8 | `memory().parts.fullGraph` |
| sum | 306.2 | peak measured: 307.5 |

After the import returns, the request, the parsed graph and the index are freed (live falls from 166.1 to 101.0 MB with the request
dropped, and the typed graph and index were freed before), but RSS does not follow: the `stage` lines show RSS at 371.0 MB before
and after the request is dropped and after `malloc_zone_pressure_relief`, which gave back nothing. Of the 359 to 369 MB above the
start, 101 are the session, 20 granule rounding (live16), and about 240 pages the process keeps although its heap no longer uses
them (by subtraction, not attributed block by block): the freed request, parsed graph, list room and index, and probably the
holes that the freed small strings of the parsed graph leave among the 99.8 MB of chunk strings allocated after them. Explanation of
the gap, in order of size:

1. **Memory that was used and freed (the transient peak) and that macOS does not take back.** RSS stays near the high-water mark of
   the import: `maxRSS` 479.5 MB against RSS 361 to 371 MB and a session of 101 MB. Linux with glibc returns large freed blocks at
   once (not measured here); the host's RSS may differ from this file's by platform.
2. **Duplicate copies at the import:** the input text and the engine's request copy (the host's own string beside it), the parsed
   typed graph, the whole-graph index, and the chunked copy of the graph (every id string cloned: `SourceGraph::from_arc`).
3. **`Vec` capacity of the parse:** 20.0 MB (6.5 % of the peak).
4. **Allocator granules:** 19.9 MB (+19.7 % over `live`) for the strings of 16 to 32 bytes.
5. **Not duplicated, not a gap:** the layout state (a deferred session holds 538 bytes of it), the change log (0), the serde `Value`
   tree (the import reads the request straight into its types, `import_text`), the query index (built by a read; 28.0 MB, counted).

`graph180k` (long ids): `memory()` 213.7 MB, live 211.4, live16 228.8, RSS 705 MB (3.30 times), peak live 636.6, `maxRSS` 856.0.
`short1m`: `memory()` 552.5 MB (173 B per element), live 551.5, live16 660.2, peak live 1,689.7 MB (3.06 times the estimate),
RSS 1,200 to 2,167 MB (**2.2 to 3.9 times**; 3 runs: 2,162, 1,200, 2,167: macOS returned about 750 MB in the middle run; the machine
was loaded and memory-pressured), `maxRSS` 2,164 to 2,187 MB. RSS noise is therefore up to 2 times on the large input and under
3 % on the 180k inputs between runs, except after the first view (545 to 649 MB on `short180k`, three runs), so a single RSS
figure is not a result.

## 3. The levers, ranked

Savings per element are for `short180k` (580,000 elements; estimate 176 B per element), from the breakdown and from measurements of
the compact form made on the same graph with `components` (`CompactGraph` 21.84 MB live, its id table 4.20 MB). "Estimate" is
`memory()`, "peak" the import's peak live heap and with it the RSS the process keeps on macOS.

| rank | lever | estimate | peak / RSS | needs |
|---|---|---|---|---|
| 1 | **Compact columns plus the id table** (ADR 0048 stage 2, #605; ids front-coded, positions for parent and ends, kinds as `u8`) | 102.0 to 26.0 MB (176 to 45 B per element, -75 %); measured on the compact form of the same graph, not on a session | none alone: the typed graph is still parsed first (the 237 MB RSS of `compact-only` in #583) | `GraphRead` over the chunks; the source types (ADR 0053); not built here |
| 2 | **Import straight into chunks or columns, no typed graph, no second copy** (ADR 0046 stage 2 loader; ADR 0053 slice for the source) | none | the peak's three items after the request (121.2 + 20.1 + 99.8 MB) fall to the columns (26 MB) plus the request: about 91 MB against 307.5 (arithmetic, -70 %); the RSS the process keeps falls with it | the ingest path and the source types; not built here |
| 3 | **Id copies as positions** (without the rest of the compact form) | -23.4 MB (-23 %): 176 to 135 B per element | peak -23 MB at most | the source types |
| 4 | **Compact adjacency for the query index** (CSR of `u32`) | `caches` after the first read 28.0 to about 4.6 MB (arithmetic: 2 x 400,000 edge ends and 2 x 180,000 offsets, 4 bytes each), -23 MB (-84 %) | | the query store; after a read only, not structure only |
| 5 | **Move the strings into the chunks at the import** (tried, below) | none | peak -19.7 MB (-6 %); RSS inconsistent | `PreparedImport`, small; not kept |
| 6 | **`shrink_to_fit` of the parse** | none (the chunks are exact) | -20 MB of peak (the lists' room) | the parse; same as 2 |
| 7 | **Lazy layout state** | none: a deferred import holds 538 bytes of it before its first view | none | nothing to do; after the first view `layoutState` is the view's (16.2 MB for a view of 1,000 nodes) |
| 8 | **Kinds interned** (`kindsAndLabels` 3.9 MB) | -3.8 % at most | | inside 1 |

The host's bound of "well below 100 B per element" is met by lever 1 (45 B) and not by lever 3 alone (135 B). On the issue's
numbers (120 B in the estimate, three times in RSS) the order for RSS is 2 first, for the estimate 1 first; 1 and 2 are one project
(the source types of ADR 0053 and the loader of ADR 0046), and 3, 4 and 8 are parts of 1.

### The lever that was tried: strings moved into the chunks, not built

`defer_prepared` made the placeholder, which records the whole graph as `SourceGraph::from_shared(full)`: while the prepared import
still held the same `Arc<Graph>` that call cloned every string (`from_arc`), and `release_whole` freed the original afterwards. Letting
go of the `Arc` first (`release_whole` returns it) makes the call a move (`Arc::strong_count` was 1: nodes and edges move into the
chunks, their strings stay where the parse put them). Output is identical (`fullGraph` and every answer unchanged). Measured against
the same driver, 3 runs (`short180k`), 1 run (`graph180k`):

| | peak live | `maxRSS` | RSS after the import |
|---|---|---|---|
| `short180k` before | 307.5 MB | 479.5 | 361 to 371 MB |
| `short180k` after | 287.8 MB (-6.4 %) | 410.3 to 410.4 (-14 %) | 397 MB (+7 %) in all 3 runs |
| `graph180k` before | 636.6 MB | 856.0 | 707 MB (3 runs) |
| `graph180k` after | 618.1 MB (-2.9 %) | 855.3 | 539 MB (-24 %) |

The peak falls by less than the 99.8 MB that the copy of the strings was (the chunk structs, 60 MB, are still made beside the
lists), the `maxRSS` falls on one shape and not on the other, and the RSS after the import goes down on one and up on the other, with
the run-to-run noise of RSS above. It is not "small and clearly worth it" by these runs, so it is not part of this change; lever 2
removes the same copy and more. The patch is not kept.

## What was not measured

- Linux and glibc (returning of freed large blocks), Windows, the WASM build (type sizes differ, 4-byte `usize`), and the Node adapter
  (it adds the host's copy of the string; the host's RSS includes V8).
- The lever's effect at 1M, and the first view and read at 1M (`STEPS=import` there: a 3.2 M element session through scene and
  `neighbourhood` was not run).
- An export of real ids: `short180k` and `graph180k` are generated, with ids of two lengths and no shared prefix or a long one.
  `interning-real-ids-20261212.md` has the compact form on a real export (47.6 B per element against 175.0 trimmed, 3,956 nodes).
- `memory()` is an estimate by design; nothing here is a performance claim (bytes of one build on one machine).
