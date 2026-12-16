# Organic drawing: continue from the last drawing, `organicWarmStart` (#723), 2026-12-16

Machine: Apple M3, macOS 27.2.1, rustc 1.99.0, Node v24.21.0. Revision: `5176f1a3` plus the change of branch `organic-warm-723`.
Build: `--profile fast` (`target/fast/layout-command`), `CARGO_BUILD_JOBS=3`. The machine was not idle (other agents), so
**instructions retired** (`/usr/bin/time -l`, whole process, one request on stdin) are the cost figure. Raw rows
(`rows.jsonl`), the driver (`run.mjs`) and the table (`summarize.mjs`, output in `summary.txt`) are in
`organic-warm-start-723-20261216/`. The 76 requests are those of `organic-stress-default-722-20261216/mkall.mjs` (8 organic
imports, seed 722, and 34 datasets as they are and forced to `defaultStrategy: "organic"`).

## Why the warm start was lost

An edit that continues a drawing (`patch`, compacting `filter`) hands the layout the earlier boxes, and an organic area seeds its
stress from them (`start`). Two things lost it:

1. `start` was built with `collect::<Option<_>>()`: one child without an earlier box (any new node) made `start` `None` for the
   whole area, and the area was seeded again from the pivots: 0 of 200 boxes kept after a patch that adds two nodes.
2. With a complete `start` the stress is skipped, but the area's separation still ran over every box with nothing held, because
   a patch marks every node dirty (the existing hold applies to the clean ones only): 1 to 5 of 200 boxes stayed within one unit
   (`patch` that adds one edge), the separation moved 150 of 200.

Also: a non-compacting `filter` already keeps every box (200 of 200); an edit that abstracts, has buses or trunks is laid out from
scratch by design (`patch.rs`) and does not reach the organic placement with a start.

## The change (provisional, off by default)

`LayoutOptions::organicWarmStart` (default `false`, omitted from serialized options). For an organic area of a layout that
continues a drawing (`previous` given, not `full`, not `forceDirected`): children with an earlier box are held at its centre (as
pinned children are: no stress, no separation move, only the repair may move them); a child without one starts next to the
earlier boxes of its linked children (centroid, plus one node spacing in a golden-angle direction by index, `p_cos`/`p_sin`), or
near the centroid of the held ones if it has no linked held neighbour. **A fresh import never reaches the new branch**: the 76
import answers are byte-identical with and without the option (boxes and routes compared, 76 of 76). Defaults unchanged.

## Acceptance (through `dispatch`, `crates/runtime/tests/organic_warm_start.rs`, 8 tests, fast and debug)

- Import with the option equals the import without (boxes, routes); the option is omitted when off.
- Ring of 60 nodes with chords, patch adding 2 nodes with an edge each: without the option under 10 % of the boxes stay within 1
  unit; with it at least 90 % do; each new node stands within three node sizes of its neighbour; 0 overlaps; every edge has a route.
- Patch removing 3 nodes, compacting `filter`: at least 90 % stay.
- Same request twice: identical snapshot. Refinement after the edit identical for `threads` 1 and 4. A stale
  `expectedRevision` is refused (as before).
- Not built: `start.nodes` / `start.carry` on `import` (criteria 1, 2, 4 of the issue as written name a request key that does not
  exist for `import`; the places come from the previous snapshot of the same session or request). Deployment modes: the option
  is a layout option on the layout itself, so the split, browser-only and backend-only modes give the same answer (the engine is
  the same code); not run separately here.

## Quality and cost over the 76 views

Edits on each view's import (`run.mjs`): `add2` (patch: two new nodes, one edge each), `remove3` (patch), `addEdge` (patch) and
`compact` (filter hiding the most frequent edge kind with `compact`). "Kept" is the share of unchanged nodes whose box is within
**1 layout unit** of its place before. Columns: earlier drawing / edit without the option / edit with it, over the views
where the option changed the answer ("continued"); the others are laid out from scratch by the engine (buses, abstraction,
trunks, mixed layered areas) and give the same answer in both modes. Five views refuse a patch in both modes (the tree and radial
areas of `tree-*` and `nested-tree-radial` reject the added node or edge).

| edit | views continued (of 68) | kept, median: without / with | views with at least 90 % kept | instructions with / without (median; cheaper in) |
|---|---:|---:|---:|---:|
| add2 | 37 | 0.000 / 0.958 | 26 of 37 | 0.73; 22 of 37 |
| remove3 | 24 | 0.936 / 1.000 | 20 of 24 | 0.99; 15 of 24 |
| addEdge | 23 | 0.900 / 0.960 | 21 of 23 | 0.99; 17 of 23 |
| compact filter | 32 | 0.963 / 1.000 | 25 of 32 | 0.99; 22 of 32 |

Totals over the continued views (earlier / without / with):

| edit | overlaps | line-node hits | crossings | bends | area (k units²) | geometry issues |
|---|---|---|---|---|---|---|
| add2 | 162 / 109 / 108 | 46,718 / 36,513 / 40,013 | 347,303 / 366,537 / 367,313 | 33,455 / 36,253 / 36,893 | 323,872 / 424,117 / 340,085 | 592 / 520 / 388 |
| remove3 | 162 / 15 / 93 | 46,718 / 20,054 / 35,187 | 346,513 / 458,730 / 366,846 | 32,518 / 49,302 / 37,478 | 260,678 / 276,987 / 273,960 | 592 / 114 / 340 |
| addEdge | 162 / 15 / 102 | 46,718 / 21,787 / 38,560 | 346,455 / 493,206 / 379,092 | 32,206 / 49,948 / 36,240 | 239,365 / 275,246 / 268,146 | 592 / 124 / 366 |
| compact | 159 / 15 / 102 | 45,184 / 18,690 / 32,782 | 340,580 / 368,041 / 286,616 | 30,328 / 39,632 / 28,710 | 247,448 / 247,631 / 244,487 | 548 / 116 / 354 |

Findings, including what does not look good:

- Every edge is drawn in its logical direction in all continued edits (0 incomplete, 0 reversed). The overlaps and geometry issues in
  the totals come from the dense inputs (`aspects-8`, `dense-200n-1000e`, `dense-200n-2000e`), whose **imports already leave 26,
  60 and 73 overlaps**; the held drawing carries them, and the repair continues on them: with the option no view has more overlaps
  or (but 2 to 3 views) more geometry issues than its earlier drawing. The edit without the option re-separates every box and so
  shows fewer overlaps (15 against 93 to 102 after `remove3`/`addEdge`/`compact`) and fewer hits there, **at the price of moving
  nearly every box**. Against the edit without the option the continued drawing is worse in overlaps in 3 views, line-node hits
  in 4 to 7, crossings in 1 to 16 and bends in 1 to 9, per edit; fewer crossings and bends in total after `remove3`, `addEdge` and
  `compact`, and a smaller area after `add2` (340 against 424).
- Cost: `add2` is cheaper (median 0.73, no stress and no pivots); the other three are about equal (median 0.99; total 266e9
  without, 293e9 with, after `remove3`): the repair of the conflicts the earlier drawing still had runs on the held boxes (e.g.
  `aspects-1`: 96 ms of repair on a held drawing with 15 left-over conflicts, resolved to 0, against 1 ms after the separation that
  moved 150 boxes). No claim that the continuation is cheaper beyond `add2`.
- The share is below 90 % in the views where the earlier repair left conflicts (dense inputs): the repair then moves boxes (the
  boxes that move, move by several hundred units in the dense views), by design ("only the repair may move a held box").
- When a new node stands left of or above the frame, the continuation shifts the whole drawing (`aspects-2` after `add2`:
  shift (0, 55)); the measure `keptShifted` in `rows.jsonl` counts boxes within 1 unit of the common shift (199 of 200 there).
  The rows used here count absolute positions.

## Gates

- Default fingerprints against `fingerprints-20261216-default-0.18.0.jsonl` (`bench --limit 100 --threads 1,4`, `--profile fast`
  build): 13 of 13 identical (`synthetic-2k` and `layerweave-code` not run).
- `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs`: 231 of 231 identical between native and WASM (darwin-arm64).
- `cargo test --workspace --profile fast`: all passed; the 8 new tests also in the debug profile.
- Contracts regenerated (`packages/contracts`); `docs/configuration.md`, `docs/specification.md` (row) and
  `changes/unreleased/723-organic-warm-start.md` updated.
