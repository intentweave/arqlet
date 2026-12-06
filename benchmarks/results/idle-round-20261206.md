# Idle-machine round, 2026-12-06: `localToggle` default (#440), read-through at 100k to 1M (#456), estimate calibration and WASM (#460)

Machine: Apple M3 (8 cores, 16 GB), macOS (Darwin 25.0.0), nothing else of the owner's running. The 1-minute load average stayed at 1.1 to
4 (never below about 1.1: the desktop and the agent session itself count; the measured processes are single-threaded, `top` showed no other
process above 25 % CPU), with two exceptions noted below. Per-run load lines: `idle-round-20261206-*.jsonl.load`. rustc 1.99.0, `cargo build --release`
(thin LTO). Revision: origin/main `ea69213` (contains #445, #457, #458, #462, #463, #465, #466) on branch `idle-measure-20261206`, plus one driver change
(`patch_stream.rs`: the variant `bind`, `levelOfDetail {nodes 1000, edges 3000, edgesBindCommunities}`; no engine code). The budget
calibration in block A used a temporary local edit of `crates/layout/src/local_toggle.rs` (the work budget read from the environment
variable `ARQLET_TOGGLE_BUDGET="base,perRoute"`; not committed, the constants are unchanged in the repository). Seeds: the generators' fixed seed
(`synthetic:N` of the drivers, seed 1; `patch_stream` xorshift from 7); sampled containers are every k-th by id with `TOGGLE_OFFSET`.
Drivers (examples of `arqlet-runtime`): `toggle_default`, `patch_stream` (`PHASES_ONLY=1`), `dense_view`; the WASM timing is a Node 24.21 script
over `packages/engine-client/wasm-client.js` with the module of the same revision (`cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release`).
Helper scripts are outside the repository (`/Users/benjaminbecker/.claude/jobs/0e1b572b/tmp/idle-round/`). Rows: `idle-round-20261206-{a,a-budget,b,c,c-wasm}.jsonl`.

## Summary

- **#440**: the condition of ADR 0037 (local share above 90 % in every scenario of the large views) is **not met**: 12k with everything open
  78.1 % (two samples of 40 containers: 76.2 % and 80.0 %), 24k with everything open 67.2 % (two samples of 15 containers); collapsed 98.8 % and one
  container open 96.7 % at 12k. Work budget declines are 30 of the 35 declines at 12k and 18 of 19 at 24k. Raising the budget does not fix it
  (below): the local share rises to about 81 / 84 / 87 % at 2x / 4x / 8x the budget, every converted toggle is slower than the full layout, and every
  decline costs as much as the budget it burns (a decline is about 1.0 to 1.1 times a full layout at the current budget: 3.1 s at 12k, 3.2 s at 24k).
  The constants stay. Recommendation: do not make `localToggle` the default for the views with everything open; see "Recommendation".
- **#456**: the target holds for writes that leave the view unchanged (kept drawing): 25 to 67 ms at a 100k source, and does not
  grow with the view; it does **not** hold for writes that change the view (an edge between two groups, a removal of a lifted edge, reparent):
  those lay the view out again (58 s at 100k `open1`, 0.25 to 0.7 s at 100k `comm`/`bind`, 20 s at 500k `comm`, 71 to 87 s at 1M `comm`), or cost
  the local path (3.9 to 5.1 s at 100k `open1`). Staging and projection are incremental but still grow with the source: staging 10 to 25 ms at
  100k, 87 to 144 ms at 500k, 176 to 386 ms at 1M. Peak RSS up to 4.9 GB (500k) and 6.0 GB (1M); no swapping seen.
- **#460**: the estimate `30 us * B + 1 us * R^1.81` is within 0.82 to 1.60 of the measured layout on the dense series (rms of ln 0.27), over-estimates
  boxes alone by 1.3 to 2.3 (measured 13 to 23 us a box) and the structured code-index shape by 3.4 to 10.8 (safe side). Refit on the dense points:
  `16 us * B + 0.95 us * R^1.80` (0.70 to 1.38, rms 0.196) or, with the exponent kept: `30 us * B + 0.84 us * R^1.81` (0.69 to 1.35, rms 0.211).
- **WASM** (Node 24.21, V8) layout time is 1.23 to 1.42 times the native time (six views, median of 3 to 5 samples).

## A. #440: `localToggle` + `localToggleWiden` + `liftEdges: true` (configuration `widen-lift` of `toggle_default`)

Method as in `local-toggle-default-20261204.md`: every sampled container is toggled twice in a chain (once local, once as a fresh layout of the same
view state), `levelOfDetail` depth 0 (`collapsed`), 1 (`open1`) or 99 (`open-all`). `declined cost` is `msOn - msOff` of a declined toggle (the failed local
attempt plus the quality check; the toggle then is a full layout). Sample sizes: 12k collapsed and open1 three offsets of 40 containers (240 toggles; offset 2 of open1
ran during a load spike of 34, times of that sample are noisy, outcomes are deterministic), 12k open-all offsets 0 and 1 (80 toggles each; a third offset was dropped
for time), 24k open-all offsets 1 and 2 of 15 containers (29 toggles each), medium views offset 0 with 29 containers (58 toggles per scenario). `layerweave-code`
is the regenerated dataset of this checkout (2611 nodes, 3926 edges between non-siblings; sha256 `b0f8661d...`), not the graph of earlier results. All quality gates hold
in every local toggle of this round (line-node hits, geometry issues, missing or reversed routes, new hard violations all 0 above the fresh layout; crossings and bends
summed over the local toggles 0.995 to 1.092 and 0.983 to 1.017 of the fresh layout, the high end 1.092 crossings in synthetic-2k collapsed).

| view | scenario | toggles | local | declined (reasons) | local ms p50 / p90 / max | full ms p50 | local faster, median | decline cost ms p50 / p90 / max | local slower than full | total time local-config / full |
|---|---|---|---|---|---|---|---|---|---|---|
| synthetic-12k | collapsed | 240 | 237 (98.8 %) | 3 (shared line left 3) | 23.3 / 27.5 / 206.5 | 412.1 | 17.8x | 47 / 135 / 135 | 0 of 237 (0 %) | 0.07 |
| synthetic-12k | open1 | 240 | 232 (96.7 %) | 8 (shared line left 7, work budget 1) | 41.3 / 211.8 / 1234.6 | 518.3 | 12.8x | 540 / 1925 / 2100 | 3 of 232 (1 %) | 0.25 |
| synthetic-12k | open-all | 160 | 125 (78.1 %) | 35 (work budget 30, shared line left 3, route through box 2) | 1526.3 / 2581.1 / 4184.0 | 2936.1 | 2.0x | 3070 / 3809 / 9200 | 8 of 125 (6 %) | 0.85 |
| synthetic-24k | open-all | 58 | 39 (67.2 %) | 19 (work budget 18, route through box 1) | 879.6 / 2808.5 / 6705.6 | 4976.2 | 5.6x | 3132 / 4990 / 6093 | 3 of 39 (8 %) | 0.78 |
| layerweave-code | collapsed | 58 | 55 (94.8 %) | 3 (shared line left 3) | 3.4 / 12.2 / 41.9 | 19.1 | 5.3x | 16 / 29 / 29 | 1 of 55 (2 %) | 0.37 |
| layerweave-code | open1 | 58 | 54 (93.1 %) | 4 (shared line left 4) | 13.5 / 26.1 / 88.2 | 73.3 | 5.4x | 16 / 33 / 33 | 0 of 54 (0 %) | 0.30 |
| layerweave-code | open-all | 58 | 53 (91.4 %) | 5 (work budget 1, shared line left 4) | 527.5 / 1926.9 / 3274.1 | 565.2 | 1.1x | 215 / 1973 / 1973 | 16 of 53 (30 %) | 1.27 |
| synthetic-2k | collapsed | 58 | 57 (98.3 %) | 1 (shared line left 1) | 1.6 / 1.9 / 2.5 | 5.4 | 3.3x | 1 / 1 / 1 | 0 of 57 (0 %) | 0.32 |
| synthetic-2k | open1 | 58 | 57 (98.3 %) | 1 (shared line left 1) | 2.6 / 3.2 / 3.7 | 11.1 | 4.2x | 3 / 3 / 3 | 0 of 57 (0 %) | 0.25 |
| synthetic-2k | open-all | 58 | 56 (96.6 %) | 2 (shared line left 2) | 100.8 / 256.4 / 1472.1 | 226.2 | 2.3x | 46 / 49 / 49 | 8 of 56 (14 %) | 0.71 |
| synthetic-3k | collapsed | 58 | 57 (98.3 %) | 1 (shared line left 1) | 1.6 / 1.9 / 2.9 | 7.3 | 4.8x | 2 / 2 / 2 | 0 of 57 (0 %) | 0.23 |
| synthetic-3k | open1 | 58 | 57 (98.3 %) | 1 (shared line left 1) | 3.5 / 5.3 / 11.0 | 15.2 | 4.4x | 3 / 3 / 3 | 0 of 57 (0 %) | 0.28 |
| synthetic-3k | open-all | 58 | 56 (96.6 %) | 2 (shared line left 2) | 123.4 / 184.3 / 249.5 | 301.5 | 2.5x | 52 / 265 / 265 | 0 of 56 (0 %) | 0.43 |


Reading: collapsed and one-level-open views are far above the condition (93 to 99 %, median local toggle 3 to 18 times faster, the whole chain 7 to 37 % of the full-layout time). With everything open the
share is 78 % (12k) and 67 % (24k), the median local toggle is only 2.0 times (12k) and 5.6 times (24k) faster than the full layout, and the work-budget declines each cost one more full
layout. The chain as a whole is still faster (0.85 and 0.73 of the full-layout time) because most toggles are local; in layerweave-code open-all it is slower (1.27, local slower than full in 30 % of the local toggles).

### Budget calibration (work budget `BUDGET_BASE` 600 million + `BUDGET_PER_ROUTE` 50 000 per touched route)

Steps used by local toggles with everything open: 12k median about 0, p90 403 million, max 1 001 million (budget 600 to 1 168 million); 24k median about 0, p90 575 million, max 945 million (budget 600 to 1 208 million). A step took about 2.7 ns on this run
(decline cost 3.07 s for 1.15 billion steps).

Lower budgets, modelled from the 1x rows (a local toggle that used `s` steps of its budget `b` stays local at factor `f` iff `s <= f*b`; a toggle that no longer fits costs the full layout plus `f*b*2.67 ns`; other declines unchanged; this is a model, the 1.00 rows
differ from the measured chain by 0.03 in the time ratio):

12k open-all (160 toggles):

```
synthetic-12k open-all 160
f(budget x)  local%  total-on/total-off  decl-cost p50/p90/max ms  local-slower%
0.02  42.5  0.75  53/61/9200  0.0
0.05  45.6  0.75  132/154/9200  0.0
0.10  46.2  0.77  264/307/9200  0.0
0.20  46.2  0.81  527/613/9200  0.0
0.30  46.2  0.86  791/920/9200  0.0
0.50  66.9  0.78  1321/1534/9200  0.9
0.75  75.0  0.79  2064/2309/9200  2.5
1.00  78.1  0.82  2754/3078/9200  6.4
```

24k open-all (58 toggles):

```
synthetic-24k open-all 58
f(budget x)  local%  total-on/total-off  decl-cost p50/p90/max ms  local-slower%
0.02  55.2  0.58  56/62/2585  0.0
0.05  55.2  0.58  140/156/2585  0.0
0.10  55.2  0.60  280/311/2585  0.0
0.20  55.2  0.62  559/623/2585  0.0
0.30  56.9  0.63  839/934/2585  0.0
0.50  58.6  0.66  1398/1556/2585  0.0
0.75  62.1  0.69  2136/2335/2585  0.0
1.00  67.2  0.73  2882/3113/3244  7.7
```

Higher budgets, measured (`ARQLET_TOGGLE_BUDGET`, 2x = 1.2 billion + 100 000 per route, the work-budget declines of block A that came up again as the same container and kind, 17 of 30 at 12k and 4 of 18 at 24k, rows `idle-round-20261206-a-budget.jsonl`):

| budget | 12k: converted to local | local share of the 160 toggles (extrapolated) | chain time local / full | converted toggles slower than full | decline cost p50 / max | 24k converted | 24k decline cost p50 / max |
|---|---|---|---|---|---|---|---|
| 1x (current) | 0 of 30 | 78.1 % | 0.85 | - | 3.1 s / 3.8 s | 0 of 18 | 3.2 s / 6.1 s |
| 2x | 3 of 17 | 81.4 % | 1.01 | 3 of 3 | 5.8 s / 8.1 s | 0 of 4 | 5.6 s / 9.0 s |
| 4x | 5 of 17 | 83.6 % | 1.41 | 5 of 5 | 11.6 s / 52.3 s | 0 of 4 | 10.7 s / 17.3 s |
| 8x | 8 of 17 | 86.9 % | 1.71 | 8 of 8 | 23.7 s / 58.1 s | 0 of 4 | 21.3 s / 34.4 s |

The step count of a declining toggle is open-ended: doubling the budget converts a few (their local time is 1.7 to 6.5 s at 2x, 9.5 to 17.7 s at 4x and 8x, against a full layout of 2.4 to 3.0 s), the rest burn the whole budget again. The extrapolation assumes the uncovered declines convert at the same rate.

Recommendation on the constants: **keep `BUDGET_BASE` 600 million and `BUDGET_PER_ROUTE` 50 000.** No setting keeps the share at or above 90 % at 12k without long declines: lowering the budget (factor 0.02 to 0.3) cuts the decline to 0.05 to 0.9 s but the share
falls to 42 to 46 % (about 32 % of all toggles use between 0.3 and 1.0 of the budget); raising it raises the share by 3 to 9 points at 2x to 8x while every conversion is slower than the full layout and declines cost 6 to 58 s. The budget is not the lever; the toggles that decline do not converge
(the router and the construction search the channels the new routes cannot pass, see ADR 0037, "the router's routes through boxes").

### Recommendation (#440)

- Default for `localToggle`: **no** while the condition is measured on the views with everything open: 78 % at 12k and 67 % at 24k, with a decline costing one more full layout (up to 2x the full time for that toggle; p90 of the decline 3.8 s at 12k, 5.0 s at 24k).
- If the owner wants a default anyway: it is net positive over a chain of toggles at 12k and 24k (0.85 and 0.73 of the full-layout time with everything open, 0.07 to 0.37 in the collapsed and one-level scenarios), but not in the small views of the medium class with everything open where local gains little (layerweave-code open-all 1.27 of full, 30 % of local toggles slower than full).
  A rule that would hold the condition: attempt the local toggle only where it pays, for example not with everything open, or cap the attempt by the estimate (`detail::estimate_us` of the view times the fraction of a full layout the attempt may cost, as the patch path does) instead of the fixed 600 million; that needs its own measurement.
- ADR 0037's open item stays: the work-budget declines at open-all (30 of 35 at 12k).

## B. #456: read-through patches at a 100k, 500k and 1M source (`patch_stream`, configuration `lp`, `PHASES_ONLY=1`)

Seven kinds of writes (`add_node`, `remove_node`, `add_edge`, `add_edge_across`, `remove_edge`, `property`, `reparent`), samples as named (3, 2 for the 100k `open1`); `synthetic:N` (package > dir > file > symbol, 70/15/15 % of the edges), limit 10 000,
`localPatch: true`. Views: `open1` (`levelOfDetail` depth 1; run only at 100k; at 500k and 1M it was not run, the import alone would lay out tens of thousands of routes, which the fit of block C puts at hours), `comm` (`depth 1`, `communities: 200`), `bind`
(`levelOfDetail {nodes 1000, edges 3000, edgesBindCommunities}`), `auto` (`levelOfDetail {detail: "auto"}`, target 250 ms). Phases are the `patch::phases` of the engine (`stage.incremental` = staging of the patched source,
`project` = the abstract projection, `local` = the local path's attempt, `layout` = the fresh layout after a decline). The time of a decline is the sum, so a decline costs about the layout of that view.
Peak resident set per run (`/usr/bin/time -l`, `idle-round-20261206-b.jsonl.err`, in run order): 100k 0.81, 0.76, 0.85 GB; 500k 4.9, 3.5, 4.3 GB; 1M 5.9, 5.9, 6.0 GB; 100k `open1` 5.4 GB. No swap growth.

Outcome words: `kept` = the view did not change or only properties (the drawing is kept, no layout), `local` = the local path built the change, `declined` = the full layout ran.


#### 100000 source, `open1`: 2592 boxes, 21902 routes, import (= fresh layout of the view plus the source import) 54.24 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 2 | 67 | 64..70 | kept 2 | 12 | 9 | 41 | - |
| remove_node | 2 | 522 | 65..979 | kept 1, local 1 | 13 | 9 | 496 | - |
| add_edge | 2 | 65 | 62..68 | kept 2 | 12 | 9 | 40 | - |
| add_edge_across | 2 | 32695 | 4802..60588 | declined (work budget) 1, local 1 | 12 | 9 | 3918 | 57504 |
| remove_edge | 2 | 63 | 61..65 | kept 2 | 11 | 9 | 39 | - |
| property | 2 | 38 | 38..38 | kept 2 | 10 | - | - | - |
| reparent | 2 | 62895 | 62826..62965 | declined (work budget) 2 | 11 | 9 | 5146 | 57724 |

#### 100000 source, `comm`: 259 boxes, 1957 routes, import (= fresh layout of the view plus the source import) 0.52 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 26 | 26..28 | kept 3 | 18 | 4 | 2 | - |
| remove_node | 3 | 32 | 28..33 | kept 3 | 24 | 5 | 2 | - |
| add_edge | 3 | 28 | 26..28 | kept 3 | 20 | 5 | 2 | - |
| add_edge_across | 3 | 33 | 33..280 | kept 2, declined (partition) 1 | 25 | 5 | 2 | 249 |
| remove_edge | 3 | 26 | 26..28 | kept 3 | 18 | 4 | 2 | - |
| property | 3 | 25 | 25..25 | kept 3 | 17 | 4 | 2 | - |
| reparent | 3 | 322 | 34..574 | declined (partition) 2, kept 1 | 25 | 5 | 0 | 416 |

#### 100000 source, `bind`: 559 boxes, 3000 routes, import (= fresh layout of the view plus the source import) 0.85 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 30 | 30..32 | kept 3 | 19 | 5 | 3 | - |
| remove_node | 3 | 35 | 32..36 | kept 3 | 25 | 5 | 3 | - |
| add_edge | 3 | 31 | 30..31 | kept 3 | 21 | 5 | 3 | - |
| add_edge_across | 3 | 37 | 36..581 | kept 2, declined (partition) 1 | 26 | 5 | 3 | 548 |
| remove_edge | 3 | 29 | 29..31 | kept 3 | 19 | 5 | 3 | - |
| property | 3 | 28 | 28..28 | kept 3 | 18 | 5 | 3 | - |
| reparent | 3 | 643 | 37..828 | declined (partition) 2, kept 1 | 26 | 5 | 0 | 701 |

#### 100000 source, `auto`: 221 boxes, 913 routes, import (= fresh layout of the view plus the source import) 0.65 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 172 | 169..173 | declined (hubs/pins) 3 | 21 | 4 | 0 | 145 |
| remove_node | 3 | 176 | 172..177 | declined (hubs/pins) 3 | 25 | 5 | 0 | 145 |
| add_edge | 3 | 172 | 172..174 | declined (hubs/pins) 3 | 20 | 5 | 0 | 146 |
| add_edge_across | 3 | 177 | 162..180 | declined (hubs/pins) 2, declined (partition) 1 | 26 | 5 | 0 | 145 |
| remove_edge | 3 | 172 | 172..173 | declined (hubs/pins) 3 | 19 | 5 | 0 | 146 |
| property | 3 | 171 | 171..171 | declined (hubs/pins) 3 | 17 | 4 | 0 | 147 |
| reparent | 3 | 256 | 179..291 | declined (partition) 2, declined (hubs/pins) 1 | 26 | 5 | 0 | 223 |

#### 500000 source, `comm`: 2171 boxes, 25764 routes, import (= fresh layout of the view plus the source import) 22.57 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 193 | 192..200 | kept 3 | 113 | 33 | 31 | - |
| remove_node | 3 | 199 | 181..21362 | kept 2, declined (partition) 1 | 120 | 33 | 31 | 21175 |
| add_edge | 3 | 190 | 169..191 | kept 3 | 112 | 32 | 31 | - |
| add_edge_across | 3 | 19629 | 225..22985 | kept 1, declined (partition) 2 | 144 | 35 | 0 | 21119 |
| remove_edge | 3 | 177 | 169..177 | kept 3 | 99 | 32 | 31 | - |
| property | 3 | 171 | 171..174 | kept 3 | 94 | 32 | 31 | - |
| reparent | 3 | 20080 | 19576..21261 | declined (partition) 3 | 139 | 33 | 0 | 19893 |

#### 500000 source, `bind`: 434 boxes, 3000 routes, import (= fresh layout of the view plus the source import) 1.99 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 134 | 131..143 | kept 3 | 95 | 23 | 3 | - |
| remove_node | 3 | 142 | 136..8392 | kept 2, declined (partition) 1 | 105 | 24 | 3 | 8220 |
| add_edge | 3 | 126 | 125..134 | kept 3 | 90 | 23 | 3 | - |
| add_edge_across | 3 | 2980 | 166..6912 | kept 1, declined (partition) 2 | 131 | 25 | 0 | 4780 |
| remove_edge | 3 | 132 | 132..137 | kept 3 | 94 | 24 | 3 | - |
| property | 3 | 125 | 125..126 | kept 3 | 87 | 24 | 3 | - |
| reparent | 3 | 1688 | 1302..5594 | declined (partition) 3 | 140 | 24 | 0 | 1511 |

#### 500000 source, `auto`: 656 boxes, 902 routes, import (= fresh layout of the view plus the source import) 2.66 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 250 | 249..263 | declined (hubs/pins) 3 | 93 | 22 | 0 | 124 |
| remove_node | 3 | 255 | 204..261 | declined (hubs/pins) 2, declined (partition) 1 | 104 | 23 | 0 | 124 |
| add_edge | 3 | 258 | 251..259 | declined (hubs/pins) 3 | 101 | 22 | 0 | 124 |
| add_edge_across | 3 | 272 | 251..292 | declined (hubs/pins) 1, declined (partition) 2 | 134 | 23 | 0 | 101 |
| remove_edge | 3 | 251 | 251..259 | declined (hubs/pins) 3 | 95 | 22 | 0 | 124 |
| property | 3 | 244 | 243..244 | declined (hubs/pins) 3 | 87 | 22 | 0 | 124 |
| reparent | 3 | 220 | 206..285 | declined (hubs/pins) 2, declined (partition) 1 | 137 | 22 | 1 | 47 |

#### 1000000 source, `comm`: 4334 boxes, 58989 routes, import (= fresh layout of the view plus the source import) 104.97 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 423 | 410..465 | kept 3 | 231 | 81 | 82 | - |
| remove_node | 3 | 60736 | 593..83112 | declined (partition) 2, kept 1 | 354 | 81 | 0 | 71454 |
| add_edge | 3 | 395 | 388..411 | kept 3 | 204 | 79 | 79 | - |
| add_edge_across | 3 | 72112 | 583..87166 | declined (partition) 2, kept 1 | 313 | 80 | 0 | 79220 |
| remove_edge | 3 | 399 | 381..516 | kept 3 | 211 | 80 | 79 | - |
| property | 3 | 378 | 375..380 | kept 3 | 189 | 79 | 79 | - |
| reparent | 3 | 78044 | 75053..84611 | declined (partition) 3 | 386 | 81 | 0 | 77520 |

#### 1000000 source, `bind`: 5 boxes, 10 routes, import (= fresh layout of the view plus the source import) 2.59 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 301 | 269..312 | kept 3 | 213 | 59 | 1 | - |
| remove_node | 3 | 700 | 283..3217 | declined (partition) 2, kept 1 | 295 | 53 | 0 | 1559 |
| add_edge | 3 | 290 | 282..303 | kept 3 | 216 | 56 | 1 | - |
| add_edge_across | 3 | 389 | 375..2696 | local 1, kept 1, declined (partition) 1 | 297 | 58 | 1 | 2322 |
| remove_edge | 3 | 269 | 258..304 | kept 3 | 185 | 56 | 1 | - |
| property | 3 | 250 | 250..262 | kept 3 | 177 | 50 | 1 | - |
| reparent | 3 | 872 | 451..910 | declined (partition) 3 | 310 | 56 | 0 | 465 |

#### 1000000 source, `auto`: 5 boxes, 10 routes, import (= fresh layout of the view plus the source import) 3.59 s

| write | n | median ms | min..max ms | outcome | staging | projection | local path | layout (if declined) |
|---|---|---|---|---|---|---|---|---|
| add_node | 3 | 284 | 277..318 | kept 3 | 198 | 58 | 1 | - |
| remove_node | 3 | 718 | 278..3210 | declined (partition) 2, kept 1 | 289 | 53 | 0 | 1562 |
| add_edge | 3 | 290 | 278..302 | kept 3 | 213 | 56 | 1 | - |
| add_edge_across | 3 | 391 | 379..2722 | local 1, kept 1, declined (partition) 1 | 300 | 56 | 1 | 2348 |
| remove_edge | 3 | 268 | 261..311 | kept 3 | 187 | 56 | 1 | - |
| property | 3 | 251 | 248..266 | kept 3 | 176 | 51 | 1 | - |
| reparent | 3 | 854 | 455..890 | declined (partition) 3 | 309 | 57 | 0 | 456 |


Reading.

- Where the write does not change the view, the cost is staging plus projection plus a small check: 25 to 67 ms at 100k (both `comm`/`bind` and `open1`), 125 to 200 ms at 500k, 250 to 430 ms at 1M. That is **not independent of the source size**: staging (`stage.incremental`) is 10 to 25 ms at 100k, 87 to 144 ms at 500k, 176 to 386 ms at 1M; projection 4 to 9, 22 to 35 and 51 to 81 ms (about linear in the source).
- Writes that change the view are not served by the local path at these views: `add_edge_across` and `reparent` (and `remove_node` when a lifted edge goes away) decline because the partition changes (a node moves between communities, or a community appears or goes) or with the work budget (`open1`), and then the full layout runs: 58 s at 100k `open1` (the same as the import, the premise of #456), 0.25 to 0.7 s at 100k `comm`/`bind`, 1.5 to 21 s at 500k, 71 to 87 s at 1M `comm`. In `auto` views at 100k and 500k every write declines (hubs, `hubRefs` set by the tier; a decline costs the layout of the view, about the 250 ms target of the reference host plus staging 20 to 140 ms).
- At 1M the `auto` and `bind` views have **5 boxes and 10 routes** (500k: 656 and 434 boxes). This looks degenerate (the first view collapses to its five top-level groups) and makes the 1M `auto`/`bind` rows cheap; the 1M `comm` view (4 334 boxes, 58 989 routes, import 105 s) is the one that shows the cost of a layout at that size.
- Verdict: the target of #456 ("a write costs about the change plus the touched part of the view, not the source") is met for kept-drawing writes only in the sense that no layout runs; the remaining cost (staging and projection) is linear in the source (about 0.2 to 0.4 s at 1M), and every write that changes the view still pays a layout of the whole view.

## C. #460: calibration of the estimate (`detail::estimate_us`) and WASM

`dense_view lay` (import of the view's graph alone, `op: import`, `timings: true`, limit 10 000), medians of 5 samples (3 for the runs above 10 s, 1 for the 304 s run), `timings.layout` in seconds. The series: boxes only (the graphs of series B with the edges removed), series A (the `open1` view of `synthetic:100000`, 2 592 boxes, edges kept by hash order), series B (the `open1` views of `synthetic:N`), series C (the code-index graph, 100 000 nodes, with budgets and `liftEdges`).
`est` is the estimate of the engine, `30 us * B + 1 us * R^1.81` (`BOX_US` and `ROUTE_EXPONENT` of `crates/model/src/detail.rs`).

```
label B R measured_s estimate_s est/meas crossings
box-0e-498 498 0 0.01 0.015 1.54 0
box-0e-1002 1002 0 0.013 0.03 2.28 0
box-0e-2592 2592 0 0.044 0.078 1.77 0
box-0e-4986 4986 0 0.113 0.15 1.32 0
A-boxes2592-edges500 2592 500 0.107 0.155 1.45 1277
A-boxes2592-edges1000 2592 1000 0.293 0.347 1.18 20789
A-boxes2592-edges3000 2592 3000 1.277 2.044 1.6 383985
A-boxes2592-edges6000 2592 6000 7.362 6.971 0.95 1792018
A-boxes2592-edges12000 2592 12000 19.81 24.25 1.22 7514774
A-boxes2592-edges21902 2592 21902 55.022 71.903 1.31 25315896
B-boxes498-r2.5 498 1245 0.456 0.415 0.91 60332
B-boxes498-natural 498 3089 1.889 2.088 1.11 391566
B-boxes1002-r2.5 1002 2505 1.353 1.449 1.07 292712
B-boxes1002-natural 1002 7460 8.576 10.255 1.2 2606615
B-boxes2592-r2.5 2592 6480 5.368 8.002 1.49 2088565
B-boxes4986-r2.5 4986 12465 16.705 26.044 1.56 7866541
C-code100k-nodes1000-edges3000 1000 2527 0.429 1.471 3.43 12036
C-code100k-nodes1000-edges12000 1000 2527 0.424 1.471 3.47 12036
C-code100k-nodes1000-edges24000 1000 2527 0.427 1.471 3.45 12036
C-code100k-nodes3000-edges24000 3000 5275 0.926 5.55 5.99 23282
C-code100k-nodes9000-edges90000 9000 12986 2.617 28.156 10.76 44330
B-boxes4986-natural 4986 43671 304.1 250.616 0.82 103666394
current constants: dense (R>=500) min/max/rms ln (0.8241248478913148, 1.6006940478336396, 0.2702991541622459)  structured (3.428863226992373, 10.758396475487078, 1.6398669199981162)
box-only series: T/B per box (us): [19.5, 13.1, 16.9, 22.7] LS slope 21.2 us/box
dense free fit rms ln 0.196 a=16.0 us/box c=9.46e-07 p=1.80 (0.7004253243670463, 1.376973178425841, 0.19610864143365345)
dense fit with a from box-only series: rms ln 0.198 a=21.2 c=7.78e-07 p=1.82 (0.7129319009269814, 1.3400067312608073, 0.19786364847168617)
dense p=1.81,a=30us refit c=8.38e-07 rms ln 0.211 (0.6903266096363974, 1.3505565234139154, 0.21109391172464023)
all points (R>=500) free fit rms 0.685 a=36.0 c=2.49e-07 p=1.90 (0.45489151740123007, 6.354106267592076, 0.6849327496956578)
```

Reading.

- Boxes only: 13 to 23 us a box (498 boxes 9.7 ms, 1 002: 13.2 ms, 2 592: 43.9 ms, 4 986: 113 ms); the estimate's 30 us over-estimates by 1.3 to 2.3, so the box term alone reaches 250 ms (the interactive tier) at about 8 300 boxes in the estimate and 11 000 to 19 000 measured.
- Dense views: the current constants are within 0.82 to 1.60 (rms of ln 0.27), so the estimate under-predicts nowhere by more than 18 %. One measurement is at the low edge: 4 986 boxes / 43 671 routes (304 s measured, 251 s estimated, 0.82).
- Structured code-index views: over-estimate by 3.4 (1 000 boxes, 2 527 routes) to 10.8 (9 000 boxes, 12 986 routes), the safe side, consistent with the 2.3 to 9.8 of `dense-view-layout-20261205.md`. The `edges` of the budget (3 000 to 24 000) do not change the view of the first row (2 527 routes in all three rows).
- Refit (dense points, relative least squares in log space): `16.0 us * B + 0.95 us * R^1.80` gives 0.70 to 1.38 (rms 0.196); with `a` = 21.2 us from the box-only series: `7.8e-7 * R^1.82` (0.71 to 1.34, rms 0.198); with the current `a` = 30 us and exponent 1.81: `0.84 us * R^1.81` (0.69 to 1.35, rms 0.211). A fit over all points including the structured ones is not meaningful (rms 0.68; the structured shape is a different family). Recommendation: keep the exponent 1.81, set the route coefficient to 0.84 us (about 16 % lower) and `BOX_US` to 21 us if a tighter dense-view estimate is wanted; the structured views stay over-estimated by 3 to 11 times either way (the safe side), and a second gate after ordering (crossings known) would be the means to tighten them.
- Native layout time is stable across the two passes of this day: 1.889 s and 1.894 s (498 boxes, 3 089 routes), 8.576 s and 8.642 s (1 002 boxes, 7 460 routes).

### WASM against native (`idle-round-20261206-c-wasm.jsonl`)

The same view graphs imported by the native `dense_view lay` and by the WASM module in Node 24.21 (`lw_run` through `createEngine`, `timings: true`, so the module's clock is `performance.now`), one after the other, load 3.1 to 4.1 (the desktop; see above). `layout` is `timings.layout`, `total` `timings.total` (the code-index views include the import of the bounded view of the 100k source).

| view | boxes / routes | native layout ms | WASM layout ms | WASM / native (layout) | native total ms | WASM total ms | ratio (total) |
|---|---|---|---|---|---|---|---|
| box-0e-2592 | 2592 / 0 | 45 | 61 | 1.37 | 49 | 68 | 1.39 |
| B-boxes498-natural | 498 / 3089 | 1894 | 2535 | 1.34 | 1946 | 2624 | 1.35 |
| A-open1-first3000 | 2592 / 3000 | 1365 | 1780 | 1.30 | 1406 | 1850 | 1.32 |
| B-boxes1002-natural | 1002 / 7460 | 8642 | 12312 | 1.42 | 8798 | 12593 | 1.43 |
| C-code100k-nodes1000 | 1000 / 2527 | 440 | 539 | 1.23 | 669 | 825 | 1.23 |
| C-code100k-nodes3000-edges24000 | 3000 / 5275 | 952 | 1176 | 1.24 | 1211 | 1505 | 1.24 |

The ratio is 1.23 to 1.42 on the layout phase (about 1.3 for the dense views, 1.2 for the code-index shape, 1.37 for the box-only view) and 1.23 to 1.43 on the total. So a per-host calibration for WASM can be the native constants times about 1.3 to 1.4 (the larger ratio at the larger views). One engine build, one Node version (24.21.0, V8), one machine; browsers' engines are not measured.

## What did not run or looks wrong

- The third offset of 12k open-all (80 more toggles) and the second offset of the medium views were dropped to stay within the time of the block; 24k has two samples of 15 containers (29 toggles each), not offsets 1 to 3 of 30.
- The load spike of 34 during `synthetic-12k open1 off2` (the 1-minute average at its start; the cause is not known) makes the times of that sample (80 toggles) noisy; its outcomes do not depend on time.
- The higher-budget runs cover only the containers whose work-budget decline came up again in the chain (17 of 30 at 12k, 4 of 18 at 24k): the chain's state differs when an earlier toggle declines differently, so the covered share and the extrapolation carry that uncertainty.
- The 1M `auto` and `bind` views are 5 boxes and 10 routes (degenerate first view); see block B.
- The `layerweave-code` graph in the checkout is regenerated (2611 nodes) and not comparable to results of earlier dates.
- Not measured: the WASM engine in a browser, 1M `open1`, memory peaks for WASM, the third and later write of a stream (each sample is applied to the same base drawing).
