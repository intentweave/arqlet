# Phase breakdown of a write at a 100k source, level-of-detail view (#456), 2026-12-05

Phase 1 of #456: where does one write spend its time? Driver `crates/runtime/examples/patch_stream.rs` with `PHASES_ONLY=1`
(phases from `arqlet_runtime::patch::phases`, recorded only when a clock is installed). Provisional, indicative.

- Machine: Apple M3 (8 cores), 16 GB, macOS (Darwin 25.0.0), `cargo build --release` (thin LTO). Revision: origin/main `e95b87c` plus the instrumentation. Shared, loaded machine (load 3 to 15): single samples, absolute times noisy.
- Graph: `synthetic:100000` (99 792 nodes, 118 168 edges), view `open1` (`levelOfDetail` depth 1: 2 592 visible boxes, 21 902 view edges), config `default`, seed 7, 1 sample per kind. Candidates are named in the source (leaves and containers of the source).
- Not measured: 500k and 1M sources (the import of 100k alone took 55 to 114 s; 500k did not fit in the time); `incrementalPatch`/`opts`; scene.

| kind | patch ms | stage (incremental apply) | structure | project (lift + merge) | view_options | layout |
|---|---|---|---|---|---|---|
| add_node | 54 665 | 13.8 | 0.0 | 9.6 | 1.1 | 54 636 |
| property | 57 100 | 10.8 | 0.0 | 9.1 | 1.0 | 57 075 |
| remove_node | 85 374 | 17.8 | 0.0 | 11.2 | 1.4 | 85 338 |
| add_edge | 81 507 | 17.0 | 0.0 | 9.3 | 1.1 | 81 474 |

(add_edge_across, remove_edge, reparent did not finish within the 590 s limit.) Import of the base view: 55 s and 114 s in two runs.

Finding: staging and the abstract projection together cost about 25 to 30 ms at a 100k source (0.05 % of the patch); the whole patch is
`arqlet_layout::compute` of the 2 592-box, 21.9k-edge view from scratch (an abstracting view is always laid out fresh). Staging and
projection are already incremental (#260, #262). The 55 s of the baseline is layout, not staging.
