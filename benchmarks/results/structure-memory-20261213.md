# Memory of a structure-only session, by component (#583, 2026-12-13)

The measurement part of #583: where the bytes of a structure-only session are, on synthetic graphs of the issue's shape, and what
interning (ADR 0048, `CompactGraph`) would save at session level. Measure only: no engine code changed. Driver:
`crates/runtime/examples/structure_memory.rs` (new; its own counting allocator). Raw lines: `structure-memory-20261213.jsonl`
(one JSON line per reading, fields `shape`, `run`, `measure`, `step`).

## Machine, build, revision, seeds

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. Shared machine; 1-minute load average 5 to 7 during
  the runs. The heap figures (counting allocator) do not depend on load and are identical between runs; RSS varies by about 3 %
  (graph180k structure-only session, two runs: 878.7 MB and 868.1 MB; first view 1,594.3 and 1,551.8 MB).
- **Build:** `cargo build --release -p arqlet-runtime --example structure_memory` (thin LTO), one process per run
  (`structure_memory components|compact-only|session FILE`), no `query` feature needed.
- **Revision:** `origin/main` at `44bd58e4` plus the commit that adds this file and the driver (`git log -1 -- benchmarks/results/structure-memory-20261213.md`).
- **Seed:** 583 (`SEED`, default). The graph is written to `target/tmp-583/*.json` by `structure_memory gen SHAPE PATH` and read back
  by each run; nothing is committed.
- **Units:** bytes, and MB = 10^6 bytes. "live" is the counting allocator's requested bytes above the start of the process;
  "live16" is the same with each block rounded up to the 16-byte granule of the platform malloc; `memory()` is the `total` of
  the session's `memory` operation; RSS is `ps -o rss` after `malloc_zone_pressure_relief`. Per element = per node or edge.

## Shapes (structure only: ids, kinds, parent, edges with types; no labels, no properties)

| shape | nodes | edges | trees | depth cap | node id length (min / mean / max) | kinds (node / edge) |
|---|---|---|---|---|---|---|
| `tree40k` | 41,700 | 0 | 40 | 24 | 60 / 263.1 / 299 | 21 / 0 |
| `graph180k` | 180,000 | 400,000 | about 3,600 | 19 | 60 / 120.1 / 189 | 21 / 26 |

Ids are `<source>::<type>:<path>`; a child's path is its parent's path plus one segment, so ids share prefixes along the containment
chain. `tree40k` is a stress shape for long ids (mean 263 characters; the issue says "up to a few hundred"); `graph180k` has 75 %
of its edges between nearby nodes and 25 % anywhere, edge types drawn with weights 1/(rank+1). The issue's own graphs (176k / 396k;
41.7k tree) are not available here; these are generated stand-ins of that size and shape, not the same graphs. The
`tree40k` shape has no edges (a pure containment tree), so it shows nothing about adjacency.

## 1. Session: structure only, first view, first read

Import with `limit: 1000`, `layout: "defer"`, `scene: false` (no layout is made), then `scene` (the first view, a 1,000-node
selection), then a `neighbourhood` read of one node (builds the query index). Heap and RSS above the start of the process.

**graph180k (580,000 elements)**

| step | live | live16 | `memory()` | RSS | peak live |
|---|---|---|---|---|---|
| structure only (first layout deferred) | 212.9 MB (367 B/el) | 230.4 MB (397 B/el) | 213.7 MB (368 B/el) | 878.7 MB (1,515 B/el) | 812.5 MB |
| after the first view | 244.5 MB (422 B/el) | 264.0 MB | 237.4 MB | 1,594.3 MB | 939.5 MB |
| after a `neighbourhood` read | 276.5 MB (477 B/el) | 296.2 MB | 237.4 MB (unchanged) | 1,626.4 MB | 939.5 MB |

**tree40k (41,700 elements, all nodes)**

| step | live | live16 | `memory()` | RSS | peak live |
|---|---|---|---|---|---|
| structure only | 27.5 MB (660 B/el) | 28.5 MB | 27.5 MB (659 B/el) | 133.7 MB (3,206 B/el) | 105.9 MB |
| after the first view | 28.3 MB | 29.4 MB | 28.1 MB | 108.2 MB | 105.9 MB |
| after a `neighbourhood` read | 31.1 MB | 32.1 MB | 28.1 MB (unchanged) | 110.2 MB | 105.9 MB |

`memory()` parts, structure only, graph180k: `fullGraph` 209,102,430 (the chunked whole graph, 98.1 % of the total), `sourceGraph`
2,277,059 and `viewGraph` 2,277,059 (the 1,000-node selection; both figures are listed, I did not check whether they are one shared
`Arc`), everything else (boxes, routes, layout plans, snapshot rest) 538 bytes. After the first view: `layeredPlans` 12,391,329,
`snapshotRest` 9,690,545, `boxes` 949,522, `routes` 667,233 (23.7 MB counted; the live heap grew 31.6 MB). tree40k: `fullGraph`
26,327,813; the first view adds `boxes` 327,639 and `layeredPlans` 339,903.

Readings:

- **`memory()` agrees with the heap** of a structure-only session (graph180k: 213.7 against 212.9 MB, +0.4 %; tree40k -0.1 %).
  The allocator's granule rounding adds 8.2 % (graph180k) and 3.8 % (tree40k) on top, which no estimator counts.
- **`memory()` misses the query index.** A `neighbourhood` read grows the live heap by 32.0 MB (graph180k, 55 B per element) and
  2.8 MB (tree40k, 66 B per node), and `memory()` shows no `queryCache` part and no change. The first view is under-counted
  too: +31.6 MB live against +23.7 MB counted (graph180k).
- **RSS is 4.1 times `memory()` (graph180k) and 4.9 times (tree40k)**, because the import's peak (text, request copy, parsed
  graph, chunk copy: 812.5 MB live) leaves its pages with the process; `malloc_zone_pressure_relief` returned little. The first view
  of graph180k adds 684 to 716 MB of RSS while its peak live heap rises by 127 MB and its steady heap by 31.6 MB (not explained here;
  tree40k's RSS falls by 25 MB at the same step).

## 2. Component breakdown of the whole graph (typed `Graph`, trimmed)

The typed graph is what the chunked whole graph holds today (`fullGraph`): a `Node` and an `Edge` are 104 bytes of struct each,
and `parentId`, `source` and `target` are copies of the ids they name. Bytes requested of the allocator (sums of string
capacities and struct sizes; they add up to the estimator's figure).

**graph180k**

| component | bytes | B per element (580,000) | share |
|---|---|---|---|
| node structs (180,000 x 104) | 18,720,000 | 32.3 | 9.0 % |
| edge structs (400,000 x 104) | 41,600,000 | 71.7 | 19.9 % |
| node id strings | 21,610,145 | 37.3 | 10.3 % |
| `parentId` copies (176,431) | 20,365,486 | 35.1 | 9.7 % |
| node kind strings (180,000 allocations) | 1,172,944 | 2.0 | 0.6 % |
| edge id strings | 6,879,595 | 11.9 | 3.3 % |
| edge kind strings (400,000 allocations) | 2,651,283 | 4.6 | 1.3 % |
| edge `source` copies | 48,008,441 | 82.8 | 23.0 % |
| edge `target` copies | 48,026,768 | 82.8 | 23.0 % |
| **sum (estimator 209,034,662)** | 209,034,662 | 360.4 | 100 % |
| live heap of the trimmed graph | 210,477,948 | 362.9 | |
| live16 | 227,696,128 | 392.6 | |

Id strings (node id, edge id, the three kinds of copy) are 144.9 MB, 69 % of the graph; the copies alone (`parentId`, `source`,
`target`) are 116.4 MB, 55.7 %; the structs are 60.3 MB, 28.9 %; kind strings 3.8 MB, 1.8 % (and 16 bytes each in granules:
9.3 MB of granules for 3.8 MB requested).

**tree40k (41,700 nodes)**

| component | bytes | B per node | share |
|---|---|---|---|
| node structs | 4,336,800 | 104 | 16.5 % |
| node id strings (mean 263 characters) | 10,971,542 | 263.1 | 41.7 % |
| `parentId` copies (41,660) | 10,719,041 | 257.0 | 40.8 % |
| node kind strings | 270,566 | 6.5 | 1.0 % |
| **sum (estimator 26,297,949)** | 26,297,949 | 630.6 | 100 % |
| live heap of the trimmed graph | 26,634,833 | 638.7 | |

Next to the graph, in the same process, what an id lookup and the per-node vectors cost (`GraphIndex::of_shared`, which holds
the table and `Vec<Option<usize>>` parents, container flags and `(Option<usize>, Option<usize>)` edge ends):

| | graph180k | B per element | tree40k | B per node |
|---|---|---|---|---|
| `GraphIndex::of_shared` (live) | 20,055,722 | 34.6 | 1,758,894 | 42.2 |
| of which the id table (`ids::Table`, hashes and positions, no strings) | 4,194,304 | 7.2 (23.3 per node) | 1,048,576 | 25.1 |
| of which parent vectors (16 B per node) | 2,880,000 | 5.0 | 667,200 | 16 |
| of which edge ends (32 B per edge) | 12,800,000 | 22.1 | 0 | 0 |

A structure-only session as imported holds none of this for the whole graph (no `structureIndex` part; the chunked whole graph is
all there is), only for the 1,000-node selection. It exists when a view or a patch needs the whole-graph index.

## 3. The same graph interned (`CompactGraph::build`, ADR 0048)

Columns only: ids front-coded against the parent, `u32` parent and edge ends, kinds as `u8`. It has no id to position lookup
(the `ids::Table` above would be added: it reads the ids through a closure, so its size does not depend on the representation).
`roundTripEqual` is checked by the `compact` variant of `scopes_memory`, not rerun here.

| graph | typed, trimmed (live) | `CompactGraph` (live) | change | per element, typed to compact | compact + id table |
|---|---|---|---|---|---|
| graph180k | 210,477,948 (362.9 B) | 16,693,864 (28.8 B) | -193.8 MB (-92.1 %, 12.6x smaller) | 362.9 to 28.8 | 20,888,168 (36.0 B) |
| tree40k | 26,634,833 (638.7 B) | 1,638,316 (39.3 B) | -25.0 MB (-93.8 %, 16.3x smaller) | 638.7 to 39.3 | 2,686,892 (64.4 B) |

The live heap of the compact columns alone with the typed graph dropped is the same (16,695,086 and 1,639,536), but **RSS of that
process stays at 237.2 MB (graph180k) and 36.8 MB (tree40k)**, because the typed graph that was parsed first (peak live 404.9 and
52.6 MB) left its pages behind. A representation saves RSS only if the import does not build the typed form first.

Session level, graph180k structure only: 212.9 MB live now; the whole graph as compact columns plus the id table would be about
20.9 MB, plus the 1,000-node selection (2.3 MB) and the transient: about 23 MB steady (about 40 B per element), if nothing else grows.
This is a computed figure from two separate measurements, not a measured session; the session does not hold the compact form today.

## 4. Revision copies

Not measured here. `session-memory-levers-20261212.md` measured a one-node write on the 176k graph at +12.2 MiB (the chunk that
changed and the spine; the earlier flat copy is gone since lever 1). The structure-only readings above are of one revision.

## Ranked reductions, with expected savings (graph180k, structure only, today 212.9 MB live, 367 B per element)

1. **Do not store ids twice: `parentId`, `source`, `target` as positions or keys** (the interning of ADR 0048). Removes the three
   copies: 116.4 MB measured as bytes of strings (55.7 % of the graph). Alone this leaves the graph at 92.6 MB (160 B per element,
   still above the issue's 100 B). Needs the stage 2 `GraphRead` split; stable keys for the live session.
2. **Columns instead of 104-byte structs, plus front coding of the remaining ids and interned kinds** (the rest of
   `CompactGraph`). With item 1 the measured total is 210.5 MB to 16.7 MB (-193.8 MB, -92.1 %; 28.8 B per element, 36.0 B with the id
   table). The split between items 1 and 2 beyond the 116.4 MB is not measured (the columns are not reported separately). On
   tree40k, the long-id stress, 638.7 to 39.3 B per node (64.4 B with the table): front coding is what makes it so small there,
   since 82 % of its typed bytes are id text.
3. **Do not build the typed form at import (parse straight into chunks or columns), and free the request and text early.**
   Peak live is 812.5 MB and RSS 878.7 MB for 213 MB steady; RSS is 4.1x `memory()`. Upper bound of the lever: RSS minus live,
   about 666 MB; not measured as a reduction. Without it the savings of 1 and 2 show in `memory()` and live but only partly in RSS
   (section 3: RSS 237 MB for 16.7 MB of columns).
4. **Compact adjacency for the query index.** The first `neighbourhood` read adds 32.0 MB live (55 B per element) and 2.8 MB on
   tree40k, and `memory()` does not count it: first make `memory()` report it (a measurement gap, small change), then build the
   adjacency as `u32` offsets and positions over the compact columns. Arithmetic, not measured: two `u32` lists per edge and
   two offsets per node is about 4.6 MB for graph180k, so up to about -27 MB (-85 %).
5. **Narrow the index vectors** (`Option<usize>` 16 B and `(Option<usize>, Option<usize>)` 32 B to `u32`): 20.1 MB to about 8.3 MB
   (arithmetic: table 4.2, parents 0.7, flags 0.2, ends 3.2), -11.8 MB, but only for a session that holds the whole-graph index,
   which a structure-only session does not.
6. **Lazy layout state:** a deferred import already holds none (538 bytes outside the graph). The first view of a 1,000-node
   selection adds 31.6 MB live (13 % of the post-view heap; `layeredPlans` 12.4 MB and `snapshotRest` 9.7 MB are JSON-text estimates).
   Little to gain on the structure-only side; the open question is the 684 to 716 MB RSS step at the first view of graph180k
   (not explained). A view of 10,000 nodes costs far more (388 MiB in `session-memory-levers-20261212.md`, not rerun).
7. **Allocator granules:** 17.2 MB (8.2 %) of live16 over live for the typed graph, 0.0 % for the compact columns (a few large
   buffers). It goes with items 1 and 2; no separate action.

## What was not measured

Edges between trees were random, and the shapes are generated; real exports differ in segment lengths and fan-out. No wasm32
figures (type sizes differ; ADR 0048 parity rule). No `patch`/revision-copy run, no 10,000-node view, no 1 M run. The
`compact-only` step does not include a lookup structure, adjacency or the containment index (`container` flags, children).
Nothing here is a performance claim: the figures are bytes of one build on one machine, and `memory()` is an estimate by design.
