# `localPatch` steps 1 and 2 (#431, ADR 0040), 2026-12-05

First measurement of the local patch path in views that lift their edges (`levelOfDetail`). Driver: `crates/runtime/examples/patch_stream.rs`,
config `lp` (`localPatch` alone) against `default`. Provisional, indicative; the machine was shared and loaded.

- Machine: Apple M3 (8 cores), 16 GB, macOS (Darwin 25.0.0), `cargo build --release` (thin LTO). Load average 5 to 20 during the runs
  (a build and tests of other agents ran beside them). Medians of 3 samples (2 at the 100k source), single process per view.
- Revision: branch `local-patch-431b` (origin/main `1dc7d63`, which has the work budget of #457, plus the changes of this branch).
- Seed: the driver's xorshift stream starts at 7 for every kind; graph `synthetic:N` of the baseline (package > dir > file > symbol,
  70/15/15 % edges). Views: `open1` and `open-all` (`levelOfDetail` depth 1 and 99, edges lifted). The writes name source nodes
  (leaves and containers of the source, also those below a collapsed container: in `open1` most writes fall below a collapsed container
  and change nothing the view shows; that is the read-through situation, not a selection of easy cases).
- Gates: G1 line-node hits 0 in every patch (fresh 0); G2 geometry issues not above the fresh layout (checked in the property test);
  G3 a route for every edge with its ends at its ports (checked in the property test, 109 local patches); G4 hard violations not above
  the fresh layout in the table below (and not above the drawing before in the property test); G5 crossings and bends over all
  local patches 0.958 to 1.016 and 0.992 to 1.001 of the fresh layout.
- Not measured: chains of 10 and 100 writes (drift), batches, WASM, an idle machine, 500k and 1M sources, the plain (non-lifted) view
  (declines with `the view does not lift its edges`), `opts`.

## Outcome of every write

`local` = the patch laid out the touched areas (`Local patch: N of M routes carried along ...`), `kept` = the view did not change or only
properties did (`Local patch: the view did not change, the drawing is kept`), `declined` = `Local patch declined: REASON`.

| view | writes | local | kept | declined | reasons |
|---|---|---|---|---|---|
| 2.8k open1 | 21 | 2 | 19 | 0 | |
| 2.8k open-all | 21 | 12 | 6 | 3 | a node moved to another container (3, `reparent`) |
| 12k open1 | 21 | 6 | 15 | 0 | |
| 100k open1 | 14 | 2 | 7 (+2 property) | 3 | work budget (3: 2 `reparent`, 1 `add_edge_across`) |

The shares do not say how often a real stream is local: a uniformly random write falls below a collapsed container most of the time in
`open1`, and what a real change stream does is unknown (ADR 0040, owner question 2).

## Time per write (ms, median of the samples; fresh = the layout of the same patched view)

| view | kind | default | `localPatch` | fresh | outcome (local/kept/declined) |
|---|---|---|---|---|---|
| 2.8k open1 | all 7 kinds | 15 | 0 to 1 | 15 | 2 / 19 / 0 |
| 2.8k open-all | add_node | 300 | 124 | 300 | 3 / 0 / 0 |
| 2.8k open-all | add_edge | 309 | 124 | 308 | 3 / 0 / 0 |
| 2.8k open-all | remove_node | 299 | 80 | 297 | 3 / 0 / 0 |
| 2.8k open-all | remove_edge | 307 | 80 | 308 | 3 / 0 / 0 |
| 2.8k open-all | add_edge_across (joins boxes joined already) | 308 | 4 | 306 | 0 / 3 / 0 |
| 2.8k open-all | property | 312 | 1 | 308 | 0 / 3 / 0 |
| 2.8k open-all | reparent | 308 | 309 | 308 | 0 / 0 / 3 |
| 12k open1 | add_node, add_edge, add_edge_across, property | 528 to 542 | 2 to 4 | 529 to 537 | 0 / 12 / 0 |
| 12k open1 | remove_edge | 543 | 4 | 537 | 1 / 2 / 0 |
| 12k open1 | remove_node | 536 | 31 | 527 | 2 / 1 / 0 |
| 12k open1 | reparent | 545 | 56 | 540 | 3 / 0 / 0 |

Against the gate of ADR 0040 (median at most a third of the fresh layout): met at 12k open1 and at 2.8k open1; not met at 2.8k open-all for
`add_node` and `add_edge` (0.41, 0.40) and met for `remove_*` (0.27, 0.26). The cost left in a touched area of 2.8k open-all is
whole-view work around the local layout (checks of the whole drawing, `labels::decorate`), not routes: 12 to 15 routes are built.

## 100k source, `open1` (2 592 boxes, 21.9k lifted edges), `PHASES_ONLY`, ms

Before: any write took 55 to 85 s (`benchmarks/results/projection-patch-phases-20261205.md`: staging 11 to 18 ms, projection 9 to 11 ms,
layout the rest). Import of the base view 53 to 83 s.

| write | `localPatch` | what happened |
|---|---|---|
| add_node, add_edge, remove_edge, remove_node (below a collapsed container) | 58 to 71 (stage 12, project 9, comparison of the views 36 to 43) | the view did not change: the drawing is kept |
| property | 37 | properties only: the drawing is kept |
| remove_node (a node whose only lifted edge goes) | 997 to 1 067 | local: 21 901 of 21 901 routes carried along (the touched area is the root: all lifted edges) |
| add_edge_across (a new lifted edge) | 4 861 (local, 8 routes built, 521 million steps) and 64 366 (declined, work budget 1 485 million of 1 484 million steps, then the layout of today) | the root area holds all 22k routes; the budget (600 million plus 40 000 per touched route) is about the cost of the full layout |
| reparent | 85 578 to 104 704 | declined by the work budget, then the layout of today: a moved leaf re-ends many lifted edges |

So at a 100k source a write the view does not show costs about 60 ms instead of 55 s (about 900 times less), a write that changes the
view without a new route about 1 s, and a write that needs new routes in the root area is as slow as the full layout or slower
(declined after its budget). The budget for a patch is not tuned: it should be below the cost of the full layout it is declined to.

## Findings of the measurement

- `local_toggle::complete` evaluated `published_metrics` of the drawing and of the drawing before for every toggle, also without
  `localToggleStrict` (they sat in a tuple with the option as its first element). At the 100k source that was 48 of the 49 s of a local
  patch that carried every route. Now they are measured only with the option. The output of toggles does not change (the 15 default
  fingerprints are identical, and the toggle tests pass); toggles at large views are faster by that cost.
- The remaining whole-view work of a local layout at 100k (about 1 s): `labels::decorate`, port lanes of the plans, ordering memo.

## Fingerprints

The 15 default views of `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4 (`bench`, release): `fingerprint_compare.py`
says `identical` for all 15 (`summary: identical 15`).

## Review fixes (G4 enforced, 2026-12-05)

A patch's local layout now checks gate G4 itself (an internal option set only by the patch call, `continue_local_patch`; toggles
and `localToggleStrict` are unchanged). It is not the whole-drawing metric (that costs 48 s at 100k, see above): the routes of the
touched areas are compared with the drawing before once more after the last nudge. Release build, `patch_stream`, machine loaded
(load average about 8, so times are noisy; one run each of 3 repetitions):

- 2.8k open-all: add_node/add_edge about 160 ms against about 400 ms for the default path, remove_node/remove_edge 100 to 140 ms
  against 390 to 450 ms. 12k open1: remove_node 35 ms, reparent 65 ms, against about 650 ms. 100k open1: remove_node 1.2 s,
  writes the view does not show 75 to 90 ms.
- The 15 default fingerprints: 14 identical; layerweave-code reports `input changed` because the dataset file in the checkout was
  regenerated since (the known drift); the same code path compared identical earlier today on the restored file.
