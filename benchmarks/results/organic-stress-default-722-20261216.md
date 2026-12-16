# Organic: first-attempt skip, phases of `scalableStress`, default question, straight lines (#722), 2026-12-16

Machine: Apple M3, macOS 27.2.1, rustc 1.99.0, Node v24.21.0. Revision: origin/main `a3ee8ceb` plus the two commits of branch
`organic-stress-722` (option 1, spatial query). Build: release (thin LTO), `layout-command` and `bench` with
`--features benchmark-timings`, `CARGO_BUILD_JOBS=3`. The machine was **not idle** (1-minute load average 30 to 75, other
agents), so **instructions retired** (`/usr/bin/time -l`, whole process, `layout-command < request`, no node) are the figure;
millisecond timers are the minimum of 3 runs and only give shares. Requests: `import`, `scene: false`, `limit` = node count
(at most 400 for datasets), `timings` only in the phase runs. Scripts and raw rows: `organic-stress-default-722-20261216/`
(`mkall.mjs` writes the requests, `corpus.sh` runs one set, `phases.mjs`, `score2.mjs`, `table.py`, `cmpsnap.mjs`, `fp2.sh`).
Corpus: 76 requests: the 8 `organic-import` inputs (seed 722), and for 34 datasets (`organic-25..300`, the vehicle views, petri
nets, `mixed-*`, `nested-tree-radial`, the default datasets, `tree-*`, `self-loops`, `can-bus`, `metro-map`, `fixed-ports`) the
dataset as it is (`ds-`) and forced to `defaultStrategy: "organic"` (`org-`). `benchmarks/eval/grid.mjs` has no organic views.

## 1. Option 1: skip the second layout when the forces changed nothing (built)

Capping the first attempt's budget would change answers (the kept drawing is the one with fewer issues, and a capped first
attempt has more). The exact observation is different: the second layout (`organicForces: false`) is the **same computation**
when no area took its force continuation (`x = forced` never ran) and no other path reads the option on a fresh layout (the only
other read is the end of a drag, `Effort::Moderate`). A counter (`SearchCounters::organic_forces_taken`, provisional) says so,
and `compute_counted_forced` returns the first layout then. Where a force continuation was taken, both layouts still run.

- Answers: **76 of 76 byte-identical** (`cmp`; baseline = the same binary with the skip switched off by a temporary environment
  variable, not committed), default fingerprints **13 of 13 identical** against `fingerprints-20261216-default-0.18.0.jsonl`
  (`bench --limit 100 --threads 1,4`, `fingerprint_compare.py`; `synthetic-2k` and `layerweave-code` not run).
- Instructions: a4 42.7e9 to 21.4e9 (2.00x), a8 54.8e9 to 27.5e9 (2.00x), advisor 14.2e9 to 7.1e9 (1.99x), d1000 125.5e9 to
  63.7e9 (1.97x), d2000 346.3e9 to 176.6e9 (1.96x). Everything else unchanged (`mixed-large`: forces taken, both layouts run).

## 2. Phases of `scalableStress`

Timers (ms, minimum of 3, load 30 to 75), before the speedup below (`phases.jsonl`, first 11 rows). Two phases matter: **stress**
(sparse pivot stress and the force refinement, `organicStress`) and **routing**; separation, repair and port resolution are each
under 3 % except `aspects-8` separation (9 of 157 ms) and `organic-300` repair (7 of 159 ms).

| input | instr | layout ms | stress | separation | repair | port res. | routing |
|---|---:|---:|---:|---:|---:|---:|---:|
| advisor 200/40 | 0.47e9 | 42 | 35 | 0.2 | 0.9 | 0.1 | 0.5 |
| works 200/380 | 1.11e9 | 108 | 77 | 2.2 | 1.4 | 0.5 | 19 |
| all 200/506 | 1.50e9 | 157 | 103 | 8.8 | 1.6 | 0.6 | 36 |
| d1000 200/1000 | 3.30e9 | 409 | 198 | 1.0 | 2.3 | 1.0 | 192 |
| d2000 200/2000 | 9.40e9 | 1763 | 613 | 0.2 | 3.4 | 1.7 | 1035 |
| d500 500/1500 | 8.97e9 | 2440 | 886 | 53 | 4.6 | 1.6 | 1470 |
| organic-300 | 2.1e9 | 159 | 72 | 1.1 | 6.9 | 1.5 | 0.7 |

Validation and serialization are outside these timers (the `total` minus `layout` is 1 to 2 %). Sampling (`sample`, 1 ms, d2000):
about 30 % of the samples in `SpatialHash::query_bounds` called from the force refinement's edge push (150 ticks x 2000 edges, one
`BTreeMap` lookup per cell of the edge's window), about 31 % in the binary heap of the legacy grid router (`search_grid`), 14 % in
`search_grid` itself and 12 % in `FreeSteps::free`; the many-body and spring part is under 5 %.

Speedup built (byte-identical on the 76 requests and on the straight variants): `query_bounds` scans the occupied cells when
the window has more cells than the hash has occupied ones, one range per column otherwise. Instructions of `scalableStress`: works
1.07e9 to 1.00e9, all 1.44e9 to 1.32e9, d1000 3.19e9 to 2.54e9 (1.26x), **d2000 9.20e9 to 6.20e9 (1.48x)**, d500 8.80e9 to
7.59e9; the default path gains 2 to 5 % on `organic-300` and `mixed-large` (the edge push runs there too). After it, d2000: stress
213 of 925 ms, routing 673 ms (73 %). **The next lever is the grid router** (heap and `free` tests per edge, over half of the
time on the dense inputs); not touched: a byte-identical change there has to keep the Dijkstra tie order that `search_grid`
documents.

## 3. `scalableStress` against the default, all organic views (measurement only; the default is unchanged)

`default-vs-scalable.md` has the table (instructions after sections 1 and 2; cells default/scalable: geometry issues, routing
issues, line-node hits on the engine's own routes, crossings, bends, area per node box, all scored by the engine's `metrics`).
24 of the 76 views have equal measures (no organic area) and are left out. Summary:

- **Cost.** Scalable is cheaper on every organic view of size: 3x to 28x on the 200-node inputs (a4 21.4e9 vs 1.0e9; d2000 173e9
  vs 6.2e9; the 40-edge advisor input 7.1e9 vs 0.46e9), `organic-300` 6.5x, `organic-100` and `-200` 1.7 to 2x, `mixed-large` 3x.
- **Geometry and hits.** Scalable has 0 geometry issues and 0 routing issues on all five import inputs (default 30 to 238 and 77 to
  28,694) and on all clean `organic-N`; it is worse on `mixed-large` (125 geometry issues, 242 routing issues, 81 hits vs 0) and
  `fixed-ports` (3 hits vs 0).
- **Crossings and bends.** Mixed: crossings fewer on a4 (1,396 vs 5,892), a8, d1000 and most small views, more on d2000 (298,815
  vs 219,419, +36 %) and `mixed-layouts` (4 vs 0); bends fewer on advisor, awards, a4, `mixed-large` (10 vs 150), more on a8,
  d1000, d2000 (13,604 vs 7,216).
- **Area.** The default wins everywhere: scalable takes **2 to 10 times** the area (organic-25 6.1 vs 14.9; organic-300 7.5 vs
  22.2; a4 3.8 vs 20.2; d2000 3.0 vs 30.7; advisor 2.8 vs 26.1). On the clean sparse views the default is small and valid, so
  scalable only costs area there (and saves 1.7 to 6.5x time).
- Where each wins: **scalable** on every dense or aspects input (time, 0 issues), **default** on every sparse clean view, wherever
  area matters, and on `mixed-large`. The cost of the default follows its repair, not the size (`organic-300` 13e9, `d500` 8e9 with
  0 conflicts; a4 21e9 with 44 left).

## 4. Straight lines, measured

An option exists: `defaultRouting: "straight"` on the graph or `edgeRouting: "straight"` in the options; `straightDetours: false`
keeps a blocked line straight (default: it is drawn around the blocker, with bends). With `scalableStress` the orthogonal router
is skipped (`only_straight` in `legacy_routes`; routing 1 to 3 ms), but the **repair still runs** on the straight edges: with 1,500
scans it cannot resolve hundreds of hits, so the straight mode **costs more** than the orthogonal one on dense inputs (d2000
14.1e9 vs 6.2e9; repair 590 of 1,018 ms). The record's 6x for `defaultRouting: "straight"` on a4 with the default stress is, by
the same reading (inferred, not re-run), the default's 200,000-scan repair on straight edges that it cannot resolve.

Placement alone (experiment, **not committed**: the repair budget set to 0 behind an environment variable) is the lower bound.
The drawing is the same to within a few hits (a4: 171 hits without the repair, 169 with it), so the repair of the straight mode
buys nothing at this density. Scalable stress, straight lines over nodes, no detours; cells: instructions / overlaps / crossings /
line-node hits / area per node box (ours port to port, the libraries centre to centre, all scored by the engine's `metrics`;
library rows from `organic-comparison-722-20261216.md`: same inputs and machine, 0.28e9 of node start-up included):

| engine | a4 | a8 | d500 | d1000 | d2000 |
|---|---|---|---|---|---|
| scalable, straight, no repair | 1.01e9 / 0 / 1,108 / 171 / 20.2 | 1.27e9 / 0 / 3,572 / 331 / 10.3 | 5.10e9 / 0 / 56,198 / 2,626 / 12.1 | 2.05e9 / 0 / 42,154 / 951 / 18 | 4.03e9 / 0 / 274,905 / 2,121 / 30.7 |
| scalable, straight, repair 1,500 | 1.36e9 / 0 / 1,118 / 169 / 21.7 | 1.92e9 / 0 / 3,573 / 328 / 10.3 | 7.16e9 / 0 / 56,296 / 2,619 / 12.1 | 4.30e9 / 0 / 42,026 / 943 / 20.1 | 10.84e9 / 0 / 274,798 / 2,113 / 30.7 |
| d3-sized | 4.2e9 / 0 / 2,331 / 551 / 38 | 4.2e9 / 0 / 5,958 / 1,032 / 16.3 | 10.4e9 / 0 / 35,028 / 4,062 / 14.7 | 4.1e9 / 0 / 15,371 / 1,657 / 6 | 4.2e9 / 0 / 60,962 / 3,402 / 5.5 |
| fa2-100-noverlap | 2.6e9 / 49 / 3,104 / 1,085 / 4.2 | 2.6e9 / 60 / 4,822 / 1,456 / 4.5 | 5.5e9 / 224 / 53,394 / 8,410 / 4 | 2.7e9 / 51 / 25,527 / 3,344 / 4.7 | 2.6e9 / 40 / 123,127 / 7,011 / 4.7 |
| fcose | 4.4e9 / 289 / 507 / 943 / 1.6 | 4.8e9 / 420 / 996 / 1,737 / 1.3 | 35.6e9 / 2,422 / 10,415 / 12,235 / 0.7 | 13.7e9 / 804 / 6,037 / 5,879 / 0.7 | 19.8e9 / 1,380 / 29,608 / 17,912 / 0.4 |

(The "repair 1,500" row is `straightDetours: false` with the default scalable budget; the hit counts are the engine's own, lines
over nodes counted, none hidden.)

Reading: placement plus straight lines costs 1.0 to 5.1e9: on d2000 the same as d3-sized (4.0e9 vs 4.2e9), well under fcose
(19.8e9), above fa2 (2.6e9). It has **0 overlaps** (fa2+noverlap 40 to 224, fcose 289 to 2,422) and **fewer line-node hits than
every library on every input** (d2000: 2,121 vs 3,402 for d3-sized, 7,011, 17,912). It has fewer crossings than d3-sized on a4
and a8 and **more on d500, d1000, d2000** (275k vs 61k on d2000), more than fcose everywhere. Its area is less than d3-sized on
a4, a8 and d500 (20.2 vs 38, 10.3 vs 16.3, 12.1 vs 14.7), but 3x and 5.6x more on d1000 and d2000, and 3 to 80 times that of
fa2 and fcose. Crossings and area, not the cost, are what is weak.

## Recommendation

1. Keep the default; the two byte-identical speedups are in (option 1: 2x on the dense default; edge-push query: 1.48x on
   dense `scalableStress`).
2. `scalableStress` is the better answer wherever the default's repair exhausts its budget (aspects and dense inputs: 3x to 28x
   fewer instructions, 0 issues), at 2 to 10 times the area; it is worse on `mixed-large` and costs area on every clean sparse
   view. "The first attempt's repair used its budget" is a measurable trigger; a density threshold is not (the 40-edge advisor
   input already takes 7e9).
3. A straight mode without repair (`edgeRouting: "straight"`, `straightDetours: false`, repair budget 0) would be a small option
   (a few lines in `repair.rs`, one key in `LayoutOptions` with its TypeScript and `docs/configuration.md` entries); it is not
   built, because the drawing's crossings and area are weak next to d3-force and fcose and the placement is the same one.
