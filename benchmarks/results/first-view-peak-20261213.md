# The peak of the first view of a deferred import: two contained items (#583, 2026-12-13)

Follow-up of `first-view-rss-20261213.md`. Case: `graph180k` (180,000 nodes, 400,000 edges, seed 583), import `limit: 1000, layout: "defer", scene: false`, then one `scene` request.

## Machine, build, revision

- Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0; shared machine (heap figures do not depend on load).
- `cargo build --profile fast -p arqlet-runtime --example structure_memory --locked`; `structure_memory first-view target/tmp-x/graph180k.json`, n = 3 per row (heap figures identical in all three runs; RSS within 1 MB).
- Base: `origin/memory-query-index` (c73be029). Items: commit "Size the child owners of an area by the area" and commit "Lay out the first view ... without a flat copy".

## Result (MB = 10^6)

| | base | (a) child owners | (a) + (b) no flat copy |
|---|--:|--:|--:|
| live heap before the view | 212.9 | 212.9 | 212.9 |
| peak live heap during the view | 941.3 | 941.3 | **732.2** |
| live heap after settling | 246.4 | 246.4 | 246.4 |
| cumulative bytes allocated | 3,460.7 | **2,676.8** | **2,397.2** |
| RSS right after the request | 1,327.8 | 1,327.6 | 1,118.5 |
| RSS after `malloc_zone_pressure_relief` | 1,233.5 | 1,233.4 | 1,118.0 |

- (a) `area_ranks` owner lookup: the per-area `vec![None; index.nodes.len()]` (75,840 B x 7,935 calls) is replaced by the sorted depth-first ranges of the area's children and a binary search (`ChildOwners`). Cumulative allocation -783.9 MB (-22.7 %). **The peak does not move**: those vectors were not alive together (churn only), which the earlier file left open.
- (b) The layout does not read the whole graph of a bounded import (`Bounds.full` is read only to be recorded in the snapshot). `restore_whole` built a flat copy from the placeholder's chunks (`SourceGraph::to_graph`) only for `finish_layout` to chunk it again. Now the snapshot keeps the placeholder's chunks (`Bounds.released`, `lay_out_first`). Peak -209.0 MB (-22.2 % of the peak), cumulative -279.6 MB, RSS after the request -209 MB (-8.9 %, -9.4 % after relief). An import with the second gate (retry record) never released the graph, so it records as before.

## Time (first-lens instructions)

`scopes_memory ops 1 lens` (`--features query`, `--profile fast`), `/usr/bin/time -l` instructions retired, n = 3 interleaved:

| run | base | new |
|--:|--:|--:|
| 1 | 121.755 G | 121.536 G |
| 2 | 121.546 G | 121.504 G |
| 3 | 121.537 G | 121.503 G |

No regression (-0.0 to -0.2 %). Max RSS of that run 1.51 to 1.64 GB (base) against 1.53 to 1.54 GB (new): noise.

## Not done: item (c), the rest of the working set

After (a) and (b) the live heap still rises from about 430 to 732 MB (+300 MB over the 430 at the start of the layout, which is the import's 213 plus the chunked-copy figures), at 24 MB per new high, in `place` (recursive per area), `placement_structure::Memo::plan`, `hierarchy_order::hierarchical_sweep_margin`, `AreaPlan::sections`, `align_lanes`, `improve_order_around`, and finally `placed_snapshot` (a `Graph::clone` of the view's graph). The live heap after the request is 264.7 MB (246.4 settled), so this is state of the whole layout (plans, memos and per-area results of about 3,600 areas) kept until `compute_once` ends, not one large allocation: the allocator log names no block above 8.5 MB there. No allocation sized by the whole graph was found by reading `place`, `align_lanes` and the plan code (the `vec![..; n]` sites found are sized by an area's own `n`). Reducing it needs a per-site live-heap profile (which structure is alive at the top: e.g. a counting allocator tagged by phase, or dropping each area's plan after its parent is placed) and probably releasing per-area state earlier, which changes the pipeline's structure, so it is a plan and not a contained change:

1. Tag the counting allocator by phase and report live bytes per phase at the peak (in the example, no engine change).
2. Free `Memo` entries and `AreaPlan`s of finished subtrees when their parent is placed, if the profile shows them dominant.
3. Avoid the final `placed_snapshot` clone of the whole view graph if a move is possible.

## Checks

- `cargo fmt --all -- --check` clean; `cargo check --workspace --locked` clean.
- `nice cargo test --workspace --profile fast --locked`: 75 result lines, 2,413 passed, 0 FAILED (`benchmarks/datasets` linked from the main checkout).
- Default fingerprints (`bench --limit 100 --reps 1 --threads 1,4`, release, `benchmark-timings`) against `fingerprints-20261212-default-0.16.0.jsonl` through `fingerprint_compare.py`: identical 14; layerweave-code not run.
- `node tools/platform-parity.mjs </dev/null` (release `layout-command` and WASM, both `--features query`): 107 of 107 identical.
