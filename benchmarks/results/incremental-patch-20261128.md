# Incremental patch (#257, ADR 0029 B): measurements

Date: 2026-11-28. Machine: Apple M3, 16 GB, macOS (Darwin 25.0.0). Build: `cargo build --release --locked`, code of commit
0e0230d (`layout-command`, native, one process per request, `timings: true`). Raw rows: `incremental-patch-20261128.jsonl`
(one line per case, patch size, label and request; the `load` field is the 1-minute load average when the row was written:
1.7 to 13.9 over the run, as another agent used the machine). Driver: `benchmarks/experiments/bus-patch.mjs` with
`--small K`, `--partial 1` or neither (the issue's patch: every child with every edge), labels `incremental-on` (option
`incrementalPatch`) and `incremental-off` (today's patch); table: `benchmarks/experiments/incremental-patch-table.py`.
Times are medians of 3 runs of the whole request (`totalsMs`, ms); `layout / rest` splits it into the layout and everything
else (validation, projection, structure, the checks of the local path), medians of the same run.

Requests per row: import of the overview, the patch (option on and off), a fresh import of the patched graph (the
reference). "hits" are line-node hits as the `metrics` operation counts them plus bus taps through boxes (the driver's
`tapsThroughBoxes`). Generated views: `bus-mesh.mjs UNITS BUSES STRATEGY STYLE CHILDREN EDGES`; BUSES 0 gives views
without buses (the children go under the first 11 units).

## Table

| patch | view (units/buses/strategy/style/children/edges) | nodes+edges | fresh ms | today ms | incr ms | incr/fresh | layout / rest, today (ms) | layout / rest, incr (ms) | path | hits before / fresh / today / incr | crossings fresh / incr | bends fresh / incr | area fresh / incr (M) | load |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| small 4 | 100/0/layered/lines/240/1000 | 4+20 | 170 | 245 | 246 | 1.45 | 223 / 22 | 223 / 23 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 70470 / 70684 | 3628 / 3658 | 396.6 / 357.7 | 4.56 |
| small 4 | 100/0/organic/lines/240/1000 | 4+20 | 874 | 485 | 302 | 0.35 | 460 / 25 | 272 / 30 | local | 1356 / 1296 / 1506 / 820 | 107899 / 100211 | 8806 / 10376 | 24.7 / 21.8 | 4.52 |
| small 4 | 100/30/layered/lines/240/1000 | 4+20 | 229 | 249 | 244 | 1.07 | 225 / 24 | 221 / 23 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 108387 / 107975 | 3580 / 3602 | 753.0 / 674.1 | 4.92 |
| small 4 | 100/30/organic/bar/240/1000 | 4+20 | 5107 | 5254 | 571 | 0.11 | 5063 / 191 | 349 / 222 | local | 117 / 48 / 48 / 136 | 140895 / 76497 | 9118 / 8998 | 16.6 / 17.7 | 4.48 |
| small 4 | 100/30/organic/lines/240/1000 | 4+20 | 5045 | 5213 | 634 | 0.13 | 5186 / 27 | 605 / 29 | local | 198 / 109 / 109 / 167 | 150739 / 85311 | 10047 / 10170 | 16.6 / 17.7 | 7.76 |
| small 4 | 280/107/layered/lines/480/2100 | 4+20 | 930 | 961 | 1006 | 1.08 | 906 / 55 | 945 / 61 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 504366 / 556273 | 8704 / 8722 | 2494.6 / 2996.7 | 4.5 |
| small 4 | 280/107/organic/lines/480/2100 | 4+20 | 3337 | 3376 | 5238 | 1.57 | 3315 / 60 | 5173 / 66 | full layout: the local result runs 1229 routes and bus taps  | 1209 / 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 4.92 |
| small 12 | 100/0/layered/lines/240/1000 | 12+52 | 200 | 168 | 176 | 0.88 | 146 / 23 | 151 / 25 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 70470 / 71341 | 3628 / 3670 | 396.6 / 337.4 | 4.44 |
| small 12 | 100/0/organic/lines/240/1000 | 12+52 | 895 | 492 | 589 | 0.66 | 465 / 26 | 561 / 28 | local | 1195 / 1296 / 1367 / 194 | 107899 / 82657 | 8806 / 11732 | 24.7 / 27.2 | 4.56 |
| small 12 | 100/30/layered/lines/240/1000 | 12+53 | 254 | 275 | 271 | 1.07 | 250 / 25 | 246 / 25 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 108387 / 107848 | 3580 / 3610 | 753.0 / 678.7 | 4.44 |
| small 12 | 100/30/organic/bar/240/1000 | 12+53 | 5341 | 5373 | 923 | 0.17 | 5178 / 196 | 691 / 232 | local | 55 / 48 / 48 / 78 | 140895 / 110143 | 9118 / 9758 | 16.6 / 20.8 | 4.58 |
| small 12 | 100/30/organic/lines/240/1000 | 12+53 | 5103 | 5301 | 5954 | 1.17 | 5273 / 28 | 5923 / 31 | full layout: the local result runs 119 routes and bus taps t | 107 / 109 / 109 / 109 | 150739 / 148469 | 10047 / 10042 | 16.6 / 16.6 | 4.29 |
| small 12 | 280/107/layered/lines/480/2100 | 12+60 | 995 | 970 | 1006 | 1.01 | 911 / 59 | 944 / 62 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 504366 / 510933 | 8704 / 8680 | 2494.6 / 2988.3 | 4.91 |
| small 12 | 280/107/organic/lines/480/2100 | 12+60 | 3637 | 3858 | 6507 | 1.79 | 3790 / 68 | 6424 / 84 | full layout: the local result runs 1146 routes and bus taps  | 1136 / 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 4.13 |
| partial | 100/0/layered/lines/240/1000 | 22+92 | 172 | 155 | 164 | 0.95 | 133 / 21 | 141 / 23 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 70470 / 73340 | 3628 / 3638 | 396.6 / 376.3 | 7.63 |
| partial | 100/0/organic/lines/240/1000 | 22+92 | 954 | 441 | 1095 | 1.15 | 417 / 25 | 1060 / 34 | local | 846 / 1296 / 1118 / 174 | 107899 / 112401 | 8806 / 11634 | 24.7 / 26.1 | 7.63 |
| partial | 100/30/layered/lines/240/1000 | 30+125 | 263 | 342 | 321 | 1.22 | 316 / 26 | 297 / 25 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 108387 / 118814 | 3580 / 3478 | 753.0 / 716.4 | 5.23 |
| partial | 100/30/organic/bar/240/1000 | 30+125 | 5416 | 5872 | 7434 | 1.37 | 5666 / 206 | 7194 / 240 | full layout: the local result runs 30 routes and bus taps th | 6 / 48 / 48 / 48 | 140895 / 139965 | 9118 / 9109 | 16.6 / 16.6 | 8.64 |
| partial | 100/30/organic/lines/240/1000 | 30+125 | 5775 | 5442 | 6967 | 1.21 | 5416 / 26 | 6936 / 31 | full layout: the local result runs 43 routes and bus taps th | 11 / 109 / 109 / 109 | 150739 / 149825 | 10047 / 10038 | 16.6 / 16.6 | 5.22 |
| partial | 280/107/layered/lines/480/2100 | 54+236 | 1053 | 3086 | 3044 | 2.89 | 3024 / 62 | 2981 / 63 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 / 0 | 504366 / 508094 | 8704 / 8654 | 2494.6 / 3060.1 | 5.34 |
| partial | 280/107/organic/lines/480/2100 | 54+236 | 3696 | 3927 | 7464 | 2.02 | 3864 / 64 | 7390 / 74 | full layout: the local result runs 296 routes and bus taps t | 99 / 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 4.98 |
| large | 100/0/layered/lines/240/1000 | 240+1000 | 183 | 105 | 112 | 0.61 | 91 / 14 | 97 / 15 | full layout: the patch changes 240 of 340 nodes (limit 20 %) | 0 / 0 / 1263 / 1263 | 70470 / 113790 | 3628 / 2814 | 396.6 / 310.0 | 4.98 |
| large | 100/0/organic/lines/240/1000 | 240+1000 | 967 | 623 | 678 | 0.70 | 610 / 14 | 664 / 14 | full layout: the patch changes 240 of 340 nodes (limit 20 %) | 0 / 1296 / 2022 / 2022 | 107899 / 83402 | 8806 / 9992 | 24.7 / 14.1 | 4.98 |
| large | 100/30/layered/lines/240/1000 | 240+1000 | 265 | 255 | 265 | 1.00 | 239 / 15 | 248 / 17 | full layout: the patch changes 241 of 340 nodes (limit 20 %) | 0 / 0 / 0 / 0 | 108387 / 108387 | 3580 / 3580 | 753.0 / 753.0 | 4.75 |
| large | 100/30/organic/bar/240/1000 | 240+1000 | 5909 | 5241 | 5830 | 0.99 | 5058 / 183 | 5638 / 192 | full layout: the patch changes 270 of 340 nodes (limit 20 %) | 0 / 48 / 48 / 48 | 140895 / 140895 | 9118 / 9118 | 16.6 / 16.6 | 4.98 |
| large | 100/30/organic/lines/240/1000 | 240+1000 | 5157 | 5391 | 5033 | 0.98 | 5372 / 19 | 5016 / 17 | full layout: the patch changes 241 of 340 nodes (limit 20 %) | 4 / 109 / 109 / 109 | 150739 / 150739 | 10047 / 10047 | 16.6 / 16.6 | 4.87 |
| large | 280/107/layered/lines/480/2100 | 480+2100 | 1010 | 975 | 1028 | 1.02 | 942 / 33 | 993 / 36 | full layout: the patch changes 484 of 760 nodes (limit 20 %) | 0 / 0 / 0 / 0 | 504366 / 504366 | 8704 / 8704 | 2494.6 / 2494.6 | 4.69 |
| large | 280/107/organic/lines/480/2100 | 480+2100 | 3769 | 3539 | 3832 | 1.02 | 3501 / 38 | 3792 / 41 | full layout: the patch changes 484 of 760 nodes (limit 20 %) | 43 / 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 4.91 |

## What it says

Hits are written "before / fresh / today / incremental": the drawing before the patch (the overview import, the metric of
the driver), a fresh import of the patched graph, today's patch (option off), the incremental patch. For the rows that fall
back the last two are the same drawing.

- Gate of the issue (hits never above a fresh import, time at most a third of it): **not met**.
- **On the organic bus meshes the option is worse than today's patch.** Today's patch is a fresh import there (#228), so
  today and fresh have the same hits. The incremental result for 4 nodes has 167 hits against 109 (lines) and 136 against 48
  (bar), and 78 against 48 (bar, 12 nodes). The drawing before the patch had 198, 117 and 55 hits, so these hits are not
  inherited from it: the post-check admitted them because it counts hits as `leaf_hits` plus bus taps through boxes, which
  does not agree with the `lineNodeHits` plus `tapsThroughBoxes` of the `metrics` operation the table uses.
  The time of these rows is 0.11 to 0.17 of a fresh import; crossings are lower (85 311 against 150 739 on the lines mesh).
- Organic view without buses: 0.35 (4 nodes) and 0.66 (12 nodes) of a fresh import, with 820 and 194 hits against 1 296 for
  the import and 1 506 and 1 367 for today's patch (which warm-starts here, #234), but more bends (10 376 against 8 806)
  and fewer crossings for 4 and 12 nodes (100 211 and 82 657 against 107 899).
- Layered views always take the full layout (root layered): 1.0 to 1.5 of a fresh import including the cost of the
  pre-checks. An import of those views is already cheap (150 to 1 000 ms). Continuing a layered area, tried in the first
  version, took 5 to 14 times an import.
- Large patches (the issue's, 240 to 484 nodes) fall back before any work: the incremental time equals today's.
- A failed local attempt costs the attempt on top of the full layout: the 280/107 mesh with 4 nodes takes 1.57 times a
  fresh import, `small 12` and `partial` on the bus meshes 1.2 to 2.0 times. Nothing predicts the failure before the local
  layout has run.
- Today's patch into the views without buses (warm start) is faster than a fresh import (485 against 874 ms) and has more
  hits (1 506 against 1 296): the #234 finding stands.

## Phase split and what the incremental path does not avoid

The `layout / rest` columns are the split of one patch request (median of three) into the layout (`timings.layout`) and
everything else (`timings.total` minus it): validation of the patched graph, the structure and projection of the view,
and for the incremental path the checks after the local layout (hit counts, overlaps). On these views the rest is 13 to
270 ms for today's patch and 22 to 230 ms for the incremental one (largest on the bus bars, where the checks count taps).
The incremental path still validates the whole patched graph (`patch_snapshot` and `compute`) and projects the whole
view; it only continues the layout. A coordinator measurement at 1M nodes (an abstracting levelOfDetail view, 5 nodes
patched: 10.9 s, of which layout 1.5 s) puts the cost in rebuilding the structure (4.5 s), validation (2.0 s), import
bookkeeping (1.7 s), index (0.7 s) and projection (0.3 s). Abstracting views are not covered by `incrementalPatch`, and
that win needs an incremental structure and validation, a separate issue.
