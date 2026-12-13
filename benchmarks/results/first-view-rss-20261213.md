# The first view of a structure-only session: where the RSS step comes from (#583, 2026-12-13)

Follow-up of `structure-memory-20261213.md`: the first view of `graph180k` (180,000 nodes, 400,000 edges, seed 583) raised RSS by
684 to 716 MB while the steady live heap grew 31.6 MB. Measured here, not fixed: nothing in the engine changed for this file.

## Machine, build, revision

- Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0; load average 2 to 10 during the runs (heap figures do not depend on it).
- `cargo build --profile fast -p arqlet-runtime --example structure_memory --locked` (release optimisation, no LTO; the first-view
  figures of the earlier file came from `--release`, so RSS differs by a few percent: +526 MB here after trim against +684 to 716 MB
  there; the heap figures are the same: steady +31.6 MB live in both).
- Revision: `origin/structure-memory-breakdown` (d774a83d) plus the commits of branch `memory-query-index`.
- Command: `target/fast/examples/structure_memory first-view target/tmp-x/graph180k.json` (new command of the driver). The session is
  imported with `limit: 1000, layout: "defer", scene: false` (as in the earlier file), settled, then the counting allocator is armed
  around one `scene` request: peak live heap during the request, cumulative bytes by size class, every allocation of 4 MiB or more with
  the engine frames of its backtrace, every allocation of 32 KiB to 4 MiB summed by code path, and each new high of the live heap
  (steps of 24 MB). No raw file is committed (the backtraces are long); the figures are below.

## Result

| | bytes (MB = 10^6) |
|---|---|
| live heap before the view (the session as imported) | 212.9 |
| **peak live heap during the view** | **941.2 (+728.4 over before)** |
| live heap when the request returns (the flat copy and layout state not yet freed: their drop runs on the engine's release thread) | 473.8 |
| live heap after 600 ms | 246.4 (+33.5) |
| cumulative bytes allocated during the view (not net) | 3,460 (3.5 GB; 16.2 times the session) |
| the answer (the `scene` JSON text) | 11.2 |
| RSS before | 708.1 (left by the import's peak of 812.5 MB live) |
| RSS right after the request | 1,328.0 (+620) |
| RSS after `malloc_zone_pressure_relief` | 1,233.8 (+526) |

So the step is a **transient peak that the allocator keeps**, not a steady structure: the live heap rises to 941 MB (128 MB above the
import's own peak of 812.5 MB) and falls back to +33 MB, while RSS stays +526 MB (after relief) because the pages are not returned.

### What makes the peak (live heap, in order of the code path)

1. **+209.0 MB at the start: a flat copy of the whole graph.** `EngineSession::lay_out_pending` -> `PreparedImport::restore_whole` ->
   `SourceGraph::to_graph` -> `ChunkedVec<Node,1024>::to_vec` (18.72 MB, the 180,000 node structs) and `ChunkedVec<Edge,1024>::to_vec`
   (41.60 MB, the 400,000 edge structs), plus a copy of every id string behind them (live goes 233 -> 319 -> about 420 MB). The
   first layout of a deferred import "takes the whole graph back from the placeholder's chunks" (`restore_whole`, see the memory row in
   `docs/specification.md`), which builds the typed `Graph` again. It is freed after the layout (the +473.8 MB at return, 246.4 after
   the release thread ran).
2. **About +520 MB of layout working set on top, rising steadily from about 430 to 941 MB** through `arqlet_layout::compute_once` ->
   `place` (recursive per area) -> `placement_structure::Memo::plan`, then `separate::plan_global`, `hierarchy_order`,
   `align_lanes`, `AreaPlan::to_stored`. The allocator's new highs (every 24 MB from 454 to 932 MB) fall in these functions. The view is
   a selection of 1,000 nodes but its graph has about 4,740 nodes with their containers, in about 3,600 areas.
3. The serialisation of the answer is not the peak: the `Value` to text writer of the 11.2 MB answer grows its buffer to 16.8 MB (the
   4 -> 8 -> 16 MiB reallocs at 528 to 541 MB live), a transient of about 30 MB at the end of the view.

### Allocation sizes

By size class (cumulative bytes, during the view; counts in millions): 64 to 127 B: 553.7 MB (6.7 M allocations); 512 to 1,023 B: 574.5 MB
(0.94 M); 32 to 63 B: 389.3 MB (7.5 M); 128 to 255 B: 327.3 MB (2.0 M); 256 to 511 B: 291.7 MB (0.9 M). Mid-size blocks:
**65,536 to 131,071 B: 685.8 MB in 8,773 allocations (20 % of everything allocated)**; of 32 KiB and up, three code paths give it:

| path | allocations | bytes | size of one |
|---|---|---|---|
| `arqlet_layout::area_ranks` called from `compute_once` (`compute_mode_buses` -> `compute_mode_selected` -> `compute_once`) | 3,968 | 300.9 MB | 75,840 B |
| `arqlet_layout::area_ranks` called from `place` (closure in `Memo::plan`) | 3,569 + 398 | 270.7 + 30.2 MB | 75,840 B |
| `SourceGraph::from_graph` (`Bounds::record`, `finish_layout`; the chunks of the whole graph, kept) | 392 + 177 | 41.7 + 18.8 MB | 106,496 B |

`area_ranks` allocates `vec![None; index.nodes.len()]` (`child_position`: 4,740 nodes x 16 B = 75,840 B) once per area, over the nodes of
the whole view, not over the area's children: 7,935 calls, about 600 MB cumulative. I did **not** establish that these blocks are
alive at the same time (the vector is a local of `area_ranks`'s caller `build_structure` and the allocator log cannot show what is
alive when the peak is reached); as written it is churn of 600 MB of the 3.5 GB, and it is the first candidate if the peak is to go
down (a vector per area proportional to the view instead of to the area). The same holds for the rest of the 520 MB: the allocator
log names where the heap rises, not which structures are alive at the top.

### Why RSS stays

A hypothesis, not tested here: the import left 813 MB of freed pages with sizes the import used (large strings and the chunked
copies); the view's 3.5 GB of mostly 32 to 1,023 byte allocations are served from other size classes of the platform allocator, so the
heap takes new pages instead of reusing the freed ones, and `malloc_zone_pressure_relief` returns only part of them (-94 MB). tree40k
shows the other case: its RSS falls at the first view (the peak stays within the import's).

## What would change the step (candidates, none tried)

- Not building the flat copy for the first layout (a layout that reads the chunks, as `restrict` already does): -209 MB of peak.
- The per-area vectors of `area_ranks` (sized by the view's node count): up to -273 MB of live if they are alive together, otherwise
  only less churn.
- Running the first view in a process other than the one that imported (the host's choice): the import's pages are not held.

Each would need a before-and-after run of `first-view` on this graph and the fingerprint check before a claim.
