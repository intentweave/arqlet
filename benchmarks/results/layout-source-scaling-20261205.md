# Why the view's layout grows with the source graph (#262 follow-up, 2026-12-05)

Question: toggle-close layout is 0.44 / 0.78 / 1.26 s at 100k / 500k / 1M source nodes with the same first view
(`levelOfDetail` nodes 1000, edges 3000, limit 10000). Is there a per-source-node pass inside layout, placement, routing or
the scene? Answer: **no. The views are different graphs; the layout of the same view costs the same without the source.**
No engine change; nothing to fix in the layout for this.

Machine: Apple M3, shared (load 3 to 16), rustc 1.99.0, release build of `9069906` (`layout-command`, thin LTO), graphs and
first view of [interned-ids-20261205.md](interned-ids-20261205.md).

## The views (first import, `timings: true`)

| source nodes | boxes in the view | edges = routes | ports | layout (ms) |
|---|---|---|---|---|
| 100,000 | 1,000 | 2,527 | 5,054 | 481 |
| 500,000 | 670 | 3,000 | about 6,000 | 850 |
| 1,000,000 | 409 | 3,000 | 6,000 | 1,370 |

The node budget (1000) is spent on fewer, higher containers as the graph grows, and the edge budget (3000) is then filled
by lifted edges between them: about 7 edges per box at 1M against 2.5 at 100k, so the same layout has far more channels,
tracks and crossings per box.

## The control: the view alone

The view's own graph (`snapshot.graph` of each answer, 1000 / 670 / 409 nodes, all its edges) imported as a graph of its
own, no source behind it (`op: import`, limit 10000, `timings: true`):

| view | layout in the full import (ms) | layout of the view alone (ms) |
|---|---|---|
| 100k's | 481 | 490 |
| 500k's | 850 | 873 |
| 1M's | 1,370 | 1,358 |

Equal within 3 %: the layout does not read the source. Whatever the source's size, the layout's cost is that of the view's graph.

## Profile (1M, `sample`, patch-small, same build; 100k for comparison)

Inclusive samples (1 ms), engine thread: `compute_counted_*` 469 at 100k and 1,256 at 1M; inside it every phase grows by a
similar factor (`abstract_realization::run_until` 272 to 633, `place` 99 to 370, `hierarchy_order::hierarchical_sweep_margin`
59 to 205, `abstract_routing::build_with` 28 to 176, `placement_order::compute` 30 to 145), which is what a denser view does,
not what one pass over the source would do (that would add one block). What does scale with the source is outside the layout:
`stage_with` / `apply` (clones of the node and edge lists, 23 to 168) and the drops of the replaced snapshot (`GraphIndex`,
`Graph`, `ViewStructure`: 22 to 200), the next slices already named in ADR 0019.

## Consequence

- The layout needs no O(source) fix. Its cost follows the view's shape (edges per box), which the first view's budgets decide;
  a cheaper layout of dense abstract views is a layout job (channels and tracks, `abstract_routing`, `placement_order`), not
  an id-table job.
- At 1M the source-dependent part of a patch is staging and dropping (about 25 % of patch-small), then the scene (8 %, trimmed).
- `local_toggle.rs` and the route-repair code were not touched; no hot spot of this question is there.
