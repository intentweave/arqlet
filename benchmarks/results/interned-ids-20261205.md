# Interned ids for the source graph, where string keys are left (#262, step 3, second part; 2026-12-05)

Provisional. Steps 1 and 2 (the id table, validation, the import's structure and index) and the first part of step 3 (the
projection in one walk) are on main; design and order: ADR 0019, addendum of 2026-11-29. This round measures what is left at
100k, 500k and 1M nodes on main `96ad83b`, and takes one small slice of it. The slice does not show against the noise of
this run (below): **no speedup is claimed.**

## Machine, build, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared and heavily loaded**: the 1-minute load was 4 to
  30 during the before/after rounds (the driver waited at most 60 s for a load below 5, then went on), 3 to 6 during the
  baseline run. Wall times below are therefore indicative; minima are the least disturbed figure.
- **Build:** `cargo build --release --locked -p arqlet-runtime --bin layout-command` (thin LTO). Baseline and "before": `96ad83b`
  clean. "After": `96ad83b` plus the two changes below (`dirty`).
- **Graphs and driver:** as in [throughput-1m-20261128.md](throughput-1m-20261128.md) (code-index shaped, seed 1, SHA-256 of 100k
  `2e32aa73...`, 1M `29444589...`; the 500k graph is generated the same way, `benchmarks/datasets/throughput-500000-s1.json`),
  `benchmarks/scaling/throughput.py --mode session --no-overview`, native sessions.

```sh
python3 benchmarks/scaling/throughput.py --sizes 100000 500000 1000000 --reps 1 --mode session --no-overview \
  --max-load 5 --max-wait 60 --binary BINARY --out ROUND.jsonl   # before and after alternate, three rounds
```

Raw rows: `interned-ids-20261205-baseline.jsonl` (two repetitions, load 3 to 6), `-before.jsonl`, `-after.jsonl`.

## Baseline on main (two repetitions, load 3 to 6; seconds, median)

| nodes | import | toggle-open | toggle-close | reveal | patch-small | patch-large | layout in a toggle / patch (of the answer) | peak resident (patch-large) |
|---|---|---|---|---|---|---|---|---|
| 100,000 | 0.64 | 0.49 | 0.45 | 0.50 | 0.53 | 0.71 | 0.44 s (about 85-90 %) | 382 MiB |
| 500,000 | 1.69 | 1.01 | 0.81 | 0.98 | 1.14 | 1.17 | 0.78-0.87 s (about 70-80 %) | 1,387 MiB |
| 1,000,000 | 3.08 | 1.76 | 1.32 | 1.65 | 2.32 | 2.05 | 1.26-1.62 s (about 65-75 %) | 2,561 MiB |

The 1M import was 10.25 s in the baseline of 2026-11-28. Where the time is:

- **The layout of the bounded view** is 65 to 90 % of every toggle, reveal and patch (`timings.layout`), and it grows with the
  source graph (0.44 / 0.78 / 1.26 s for toggle-close at 100k / 500k / 1M, placement 157 / 332 / 576 ms, routing 250 / 404 / 639
  ms), although the view is the same 10 000 nodes. So the share of string-keyed work in the layout (ordered maps by id) is
  the largest left, and it matters already at 100k.
- **Import** (3.1 s at 1M): the JSON parse is about a quarter, the layout 1.3 s, the rest is `prepare_import`.

## Profile (own `sample` runs, 1 ms; the driver's `--profile` writes empty reports on this machine, as on 2026-11-29)

A 1M native session, `patch-small`, 1 647 samples of the engine thread:

| where | samples | share |
|---|---|---|
| layout of the view (`compute_counted_*`: `abstract_realization` 590, `place` 216, `hierarchy_order` 187, ...) | 1 155 | 70 % |
| patch staging (`stage_with`: the node and edge lists are cloned once) | 201 | 12 % |
| `scene_of` (`filter::scene_of`, `build_scene_with`) | 139 | 8 % |
| drop of the replaced snapshot and structure | about 220 | 13 % (at the end of the patch) |
| projection (`project_view_on`) | 34 | 2 % |

`_platform_memcmp` as own frame is 348 samples (21 %); its callers by nearest `arqlet` frame: `Geometry::rect` 64
(`BTreeMap<String, Rect>` lookups in the abstract realization), `filter::scene_of` 57 (`count_children`: one ordered-map
entry per node of a view that is the 1M-node source), `build_scene_with` 42 (the `aggregates` set: all 1M source parents
collected and sorted), `place` 28, `realize_plan` 25, the rest below 12 each. The import (one-shot, 1M, 3 772 samples) has the
serialization of the answer's source (660 + 368, one-shot only), `select_visible` / `initially_collapsed_indexed` 167,
`prepare_import` self 270, and `memcmp` 339 (9 %).

So, per size, what is source-graph key cost today: **import** about 10 % (selection, index lookups), **patch / toggle /
reveal** about 8 % (`scene_of`), the rest is the layout's own per-view maps, the patch's clones and drops (ADR 0019 step 3's open
point), and JSON.

## The slice

Both sites scanned all source nodes with an ordered map or set although consecutive nodes mostly share a parent:

1. `arqlet_scene::build_scene_with`: `aggregates` (does a scene node have children in the source?) collected every source
   parent id into a `BTreeSet` (a sort of 1M ids) and was then asked for the 10 000 scene ids. Now each source parent id that
   differs from the previous one is looked up among the scene's ids.
2. `arqlet_runtime::filter::count_children`: one `BTreeMap` entry per view node; now one per run of equal parents.

Answers are identical (same sets and counts). Test: `aggregates_are_the_scene_nodes_with_children_in_the_source`
(interleaved parents, a parent that is not in the scene, a parallel edge and a self-loop in the source).

## Before and after (three interleaved rounds; seconds; minimum and median, load range in the raw rows)

| nodes | message | before min / median | after min / median |
|---|---|---|---|
| 100,000 | patch-small | 0.53 / 0.54 | 0.52 / 0.58 |
| 100,000 | toggle-open | 0.50 / 0.51 | 0.49 / 0.52 |
| 500,000 | patch-small | 1.17 / 1.38 | 1.17 / 1.19 |
| 500,000 | reveal | 1.00 / 1.16 | 0.96 / 1.02 |
| 500,000 | toggle-open | 1.04 / 1.18 | 0.99 / 1.10 |
| 1,000,000 | import | 3.17 / 3.24 | 3.06 / 5.41 |
| 1,000,000 | patch-small | 2.03 / 2.12 | 1.96 / 2.35 |
| 1,000,000 | reveal | 1.73 / 1.92 | 1.59 / 1.96 |
| 1,000,000 | toggle-open | 1.84 / 2.00 | 1.67 / 2.22 |
| 1,000,000 | toggle-close | 1.38 / 1.50 | 1.34 / 1.78 |

The minima are 0 to 10 % lower at 500k and 1M (as the profile's 8 % predicts for `scene_of` at best), the medians are
mixed because the load (4 to 30) differed between the rounds. This is **not** a measured speedup; it needs a quiet machine.
The 100k rows do not move (the scene cost does not scale with 100k nodes).

## Byte identity

Release `bench` with `benchmark-timings`, the 15 views of `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4
(`--limit 100 --reps 1 --threads 1,4`, `benchmarks/datasets` copied from the main checkout): `fingerprint_compare.py` says
`summary: identical 15` (layerweave-code included, no restore needed).

## Next slices, by the measured shares

1. The layout's own string-keyed maps (`Geometry::rect`, coordination `domain`, `place`, `hierarchy_order`, channels): 65 to 90 %
   of the operations, growing with the source graph; first find why the layout of a 10 000-node view grows from 0.44 to
   1.26 s with the source (a per-source-node pass inside the layout is more likely than the keys themselves). Needs a profile of
   the layout alone at 100k and 1M.
2. The patch's clones and drops (about 25 % of a small patch at 1M): the session owning the snapshot through the patch.
3. The request's JSON parse (a quarter of the import).
