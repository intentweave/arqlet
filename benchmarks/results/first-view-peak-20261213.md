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

---

# Item (c): the working set of the placement (follow-up, 2026-12-13)

Same case (`graph180k`, `limit: 1000, layout: "defer", scene: false`, then one `scene`), same machine and build as above, base = `origin/main` (6b68a579, with #686). `structure_memory first-view target/tmp-fvws/graph180k.json`, n = 3 per row.

## Step 1: what is alive at the peak

The example got a second counting mode, `ARQLET_SITES=1 structure_memory first-view FILE`: every block of 2 KiB or more is registered with the engine frames of its backtrace, smaller blocks are sampled (one in 32 by a splitmix choice, counted 32 times: a fixed stride aliased with the call sites and over-counted), and the table of live bytes by site is copied at every 4 MB new high; the last copy is printed (`live-at-peak-site`). It is slow (3 minutes) and off by default (the table itself is on the heap). Built with `CARGO_PROFILE_FAST_DEBUG=line-tables-only`, the frames carry source lines. Blocks over 2 KiB are 16 MB of the 730 MB (the earlier "no large block" finding); the rest is millions of small blocks, so the sites are sampled estimates (517 MB of the 785 MB live were attributed).

Phases of the base run (live heap at each new 24 MB high, MB): 454 `hierarchical_sweep_margin`, 479 `AreaPlan::sections`, 504 to 630 `place` (recursive), 655 and 681 `align_lanes`, 706 `placement_order::compute` (`improve_order_around`), 731 `placed_snapshot` (the input snapshot of the completion: the graph clone and `to_stored`), then 330 to 390 in the completion after `release_caches`.

Live bytes by site at the peak (sampled, MB):

| site | MB |
|---|--:|
| `placement_structure::Input::new` (line 73: the reversed-link set of every ancestor, cloned) | 169 |
| the clone of that `Input` into the structure memo (`Memo::plan`, derived `Clone` of `ancestors`) | 167 |
| everything else (plans, cross plans, regions, orders, the input snapshot's `to_stored`, the graph clone of the snapshot: each 3 to 8 MB) | about 180 of the sampled, 270 unsampled |

So two thirds of the sampled working set is one structure: `placement_structure::Input.ancestors`, a `Vec<BTreeSet<(String, String)>>` with a copy of the reversed links of every ancestor area, for every area. In a tree of depth d the sets of an ancestor are copied into all its descendants' inputs, and the memo keeps a second copy of each input. The memos are cleared before the completion (`release_caches`), but the placement itself runs with all of them alive.

## Step 2: the `placed_snapshot` graph clone

Not a copy of the whole graph: it clones the view's graph (the bounded view, at most 1000 members plus their areas); its sites are 3 to 8 MB of the sampled live bytes. A move is not contained: `compute_once` borrows `&Graph` and is called repeatedly (`PORT_SIZING_ROUNDS`, retries), so the clone stays. Nothing done.

## Step 3 and the change that was made instead: share the ancestor sets

Freeing memos and plans of finished subtrees is not needed. Memo hits in this run: structure 3,968, order 0, cross plan 0, region 0 over two placement passes, and the structure entries of pass one are the ones pass two hits, so dropping them early would cost time. The contained change is to keep each distinct reversed-link set once: `placement_structure::Sets` interns the sets (`HashSet<Rc<BTreeSet>>`, lookups only, no iteration, so no order enters the output), `Input.ancestors` is `Vec<Rc<BTreeSet>>`, the memo owns the interner and clears it with the cache. `Input` equality compares the sets as before. Moving `release_caches` before the completion's input snapshot was tried and gave no change in the peak (421.3 MB both ways), so it was not kept.

| | base (#686) | shared ancestor sets |
|---|--:|--:|
| live heap before the view | 212.9 MB | 212.9 MB |
| peak live heap during the view | 732.2 MB | **421.3 MB** (-42.5 %) |
| above the live heap before the view | 519.3 MB | 208.4 MB (-59.9 %) |
| live heap after settling | 246.4 MB | 246.4 MB |
| cumulative bytes allocated | 2,397.4 MB | **1,726.1 MB** (-28.0 %) |
| RSS right after the request | 1,118.1 / 1,118.8 / 1,120.3 MB | 805.1 / 795.8 / 795.8 MB (-28.9 %) |
| RSS after `malloc_zone_pressure_relief` | 1,118.2 / 1,118.8 / 1,120.3 MB | 805.1 / 795.8 / 795.8 MB |
| answer bytes | 11,163,453 | 11,163,453 |

The heap figures were identical in the three runs of each side; RSS varies by 10 MB. The new peak is below the example's 24 MB high-logging threshold (443 MB), so there is no phase log for it; the 421 MB is reached in the completion or the placement's end (not resolved further).

## Time

`scopes_memory ops 1 lens` (`--features query`, `--profile fast`), `/usr/bin/time -l` instructions retired, n = 3 interleaved:

| run | base | new |
|--:|--:|--:|
| 1 | 121.744 G | 121.737 G |
| 2 | 121.693 G | 121.722 G |
| 3 | 121.696 G | 121.695 G |

No change (within 0.03 %). Max RSS of that run 1.54 to 1.56 GB in both: its peak is elsewhere (the 3,000-member subtree), so this change does not move it.

## Checks

- `cargo fmt --all -- --check` clean; `cargo check --workspace --locked` clean.
- `nice cargo test --workspace --profile fast --locked`: 75 result lines, 2,413 passed, 0 FAILED.
- Default fingerprints (`bench --limit 100 --reps 1 --threads 1,4`, release, `benchmark-timings`) against `fingerprints-20261212-default-0.16.0.jsonl` through `fingerprint_compare.py`: identical 14; layerweave-code not run.
- `node tools/platform-parity.mjs </dev/null` (release `layout-command` and WASM, both `--features query`): 107 of 107 identical.
