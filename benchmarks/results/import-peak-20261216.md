# Import peak of a structure-only session (#839, 2026-12-16)

What this measures: the peak live heap, the steady heap and the RSS of an import with `limit: 1000`, `layout: "defer"`, `scene: false`
(structure only), in the flat and the compact graph form (`graphForm: "compact"`, ADR 0048), before and after this change. Nothing else is
claimed; bytes of one build on one machine.

## Conditions

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and loaded**: 1-minute load average 12 to 96 during
  the runs (listed per row in the raw output; heap figures do not depend on load, RSS does, see the noise note).
- **Build:** `cargo build --release -p arqlet-runtime --example structure_memory --locked` (thin LTO). Before: `origin/main` at 022056c0 plus
  the one-line compile fix (side change commit; main did not compile: `import_options` call in `lens_render.rs`). After: this branch.
- **Command:** `STEPS=import [GRAPH_FORM=compact] structure_memory session FILE`, one process per run; input from `structure_memory gen SHAPE
  FILE` (seed 583). `short180k` (180,000 nodes, 400,000 edges, 65.1 MB JSON), `graph180k` (same counts, long shared-prefix ids, 174.4 MB),
  `short1m` (1,000,000 nodes, 2,200,000 edges, 359.1 MB). One run per cell, interleaved before/after per shape (not repeated: the heap
  figures are deterministic, they were identical in the earlier runs of #583 and #766). Units: MB = 10^6 bytes; "held" = live heap after the
  request is dropped; "peak" = peak live heap of the process; RSS = above the start of the process after the import and the allocator's
  `pressure_relief`. Per element = per node or edge (580,000 and 3,200,000).

## Where the peak came from (phases, `short180k`)

| phase | live heap, MB |
|---|--:|
| input text | 65.1 |
| request built (a second copy of the input, text still alive) | 130.3 |
| the typed graph parsed (121 MB with the lists' room, 101 shrunk) + whole-graph index (20) + chunked copy of every id (100), request alive | 310.7 (flat peak, before) |
| flat, after: the placeholder moves the nodes and edges into the chunks (no id copy) | 287.7 |
| **compact, before: the request read into a `serde_json::Value` tree, because an import naming `graphForm` was excluded from the typed fast path** | **1,082.1** |
| compact build from a flat copy of the chunks (before: a whole second graph) | 304.4 after the first fix alone |

The largest contributor was not in the typed pipeline at all: `import_text` sent every import that names `graphForm` the general way,
which parses the entire request into a `Value`. That is 1,082 MB for a 65 MB input (16.6 times the input, 3.8 times the flat form's peak) and
1,519 MB on `graph180k`. The ranked remainder is below.

## Result

| shape, form | peak before | peak after | held (steady) | B/element steady | peak / held | RSS above start, before to after |
|---|--:|--:|--:|--:|--:|---|
| `short180k` flat | 310.7 | 287.7 (-7.4 %) | 102.6 | 176.9 | 2.8 | 367 to 385 |
| `short180k` compact | 1,082.1 | **287.7 (-73.4 %)** | 23.0 | **39.7** | 12.5 | 1,252 to 330 |
| `graph180k` flat | 639.7 | 618.0 (-3.4 %) | 213.0 | 367.3 | 2.9 | 702 to 722 |
| `graph180k` compact | 1,519.3 | **618.0 (-59.3 %)** | 19.1 | **32.8** | 32.4 | 1,713 to 666 |
| `short1m` flat | 1,705.9 | 1,626.1 (-4.7 %) | 559.6 | 174.9 | 2.9 | 2,515 to 1,645 (1,487 to 1,645 in 2 runs) |
| `short1m` compact | not run (about 6 GB expected from the `Value` tree: not risked on the shared 16 GB machine) | 1,626.1 | 121.7 | **38.0** | 13.4 | 2,166 |

`maxRSS`: `short180k` compact 1,409 to 412 MB; `graph180k` compact 1,867 to 855 MB. RSS has the noise of the earlier records (macOS keeps
freed pages); the compact rows' fall is the `Value` tree and well beyond it. Flat RSS rows moved by less than that noise in both directions.
The compact form's RSS stays above its heap (330 MB RSS for 23 MB held) because the parse peak's pages are not returned by macOS; that is the
second acceptance point of the issue ("RSS step at the first view") only for the import, not measured at the first view here.

## Changes (three, smallest first for the largest contributor)

1. `import_text` reads `graphForm` from the request head and stays on the typed path (`engine_session.rs`): the Value tree is gone for
   every compact import. A `null` or unknown `graphForm` still goes the general way, which refuses it as before.
2. `defer_prepared` lets the prepared import go of the whole graph first (`release_whole` returns it) and the placeholder's chunks take
   the nodes and edges by move (`SourceGraph::from_shared`; it falls back to the copy when another holder exists): the 100 MB copy of every
   id string is gone from the flat peak (-7 %).
3. `CompactWhole::from_source` builds the columns from the chunks (`CompactGraph::build_by`, by position) when no flat form exists, instead
   of materialising a second whole graph for the build (it was the compact peak after change 2: 304 MB).

Answers are unchanged: the compact base and the `memory` totals are identical before and after (`memory()` 24.16 MB on `short180k`
compact in both).

## Remaining peak, ranked (not done)

1. **The parse itself** (request 65 + typed graph 101 + index 20 + chunks 100 in `short180k`: the flat 287.7 MB): a loader that reads the
   request into chunks or columns without the typed graph (ADR 0046 stage 2 loader, ADR 0053 source types). Estimated peak about request +
   columns (91 MB on `short180k`), -68 %; a project, not a contained change.
2. **The whole-graph index of the import** (20 MB): built beside the typed graph; build it from the chunks or the columns after the parse.
3. **The second copy of the input** (65 MB, `request built`): the host's string and the request; a host that hands the engine its string
   without a copy (Node adapter, `bytes: true` framed import) does not have it.

After change 1 the peak of the compact import is the peak of the flat one, so any later reduction of the parse reduces both.
