# Incremental patch (#257, ADR 0029 B): measurements

Date: 2026-11-28. Machine: Apple M3, 16 GB, macOS (Darwin 25.0.0). Build: `cargo build --release --locked`, code of commit
71f813a (`layout-command`, native, one process per request, `timings: true`). Raw rows: `incremental-patch-20261128.jsonl`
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

| patch | view (units/buses/strategy/style/children/edges) | nodes+edges | fresh ms | today ms | incr ms | incr/fresh | layout / rest, today (ms) | layout / rest, incr (ms) | path | hits fresh / today / incr | crossings fresh / incr | bends fresh / incr | area fresh / incr (M) | load |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| small 4 | 100/0/layered/lines/240/1000 | 4+20 | 153 | 223 | 226 | 1.48 | 203 / 20 | 203 / 22 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 70470 / 70684 | 3628 / 3658 | 396.6 / 357.7 | 4.72 |
| small 4 | 100/0/organic/lines/240/1000 | 4+20 | 805 | 443 | 273 | 0.34 | 420 / 23 | 247 / 27 | local | 1296 / 1506 / 820 | 107899 / 100211 | 8806 / 10376 | 24.7 / 21.8 | 4.78 |
| small 4 | 100/30/layered/lines/240/1000 | 4+20 | 248 | 244 | 285 | 1.15 | 220 / 24 | 257 / 28 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 108387 / 107975 | 3580 / 3602 | 753.0 / 674.1 | 6.13 |
| small 4 | 100/30/organic/bar/240/1000 | 4+20 | 4842 | 4947 | 534 | 0.11 | 4768 / 179 | 326 / 209 | local | 48 / 48 / 136 | 140895 / 76497 | 9118 / 8998 | 16.6 / 17.7 | 4.94 |
| small 4 | 100/30/organic/lines/240/1000 | 4+20 | 4849 | 4801 | 633 | 0.13 | 4776 / 25 | 600 / 33 | local | 109 / 109 / 167 | 150739 / 85311 | 10047 / 10170 | 16.6 / 17.7 | 4.99 |
| small 4 | 280/107/layered/lines/480/2100 | 4+20 | 894 | 963 | 963 | 1.08 | 908 / 56 | 907 / 57 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 504366 / 556273 | 8704 / 8722 | 2494.6 / 2996.7 | 5.44 |
| small 4 | 280/107/organic/lines/480/2100 | 4+20 | 3825 | 3348 | 5771 | 1.51 | 3293 / 55 | 5693 / 78 | full layout: the local result runs 1229 routes and bus taps  | 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 6.05 |
| small 12 | 100/0/layered/lines/240/1000 | 12+52 | 154 | 148 | 147 | 0.95 | 128 / 20 | 127 / 20 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 70470 / 71341 | 3628 / 3670 | 396.6 / 337.4 | 3.21 |
| small 12 | 100/0/organic/lines/240/1000 | 12+52 | 808 | 440 | 541 | 0.67 | 417 / 24 | 513 / 27 | local | 1296 / 1367 / 194 | 107899 / 82657 | 8806 / 11732 | 24.7 / 27.2 | 3.14 |
| small 12 | 100/30/layered/lines/240/1000 | 12+53 | 233 | 247 | 248 | 1.06 | 224 / 23 | 225 / 23 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 108387 / 107848 | 3580 / 3610 | 753.0 / 678.7 | 3.21 |
| small 12 | 100/30/organic/bar/240/1000 | 12+53 | 4839 | 4882 | 853 | 0.18 | 4704 / 178 | 633 / 219 | local | 48 / 48 / 78 | 140895 / 110143 | 9118 / 9758 | 16.6 / 20.8 | 3.24 |
| small 12 | 100/30/organic/lines/240/1000 | 12+53 | 4675 | 4716 | 5445 | 1.16 | 4691 / 25 | 5415 / 30 | full layout: the local result runs 119 routes and bus taps t | 109 / 109 / 109 | 150739 / 148469 | 10047 / 10042 | 16.6 / 16.6 | 3.22 |
| small 12 | 280/107/layered/lines/480/2100 | 12+60 | 891 | 915 | 911 | 1.02 | 861 / 54 | 856 / 55 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 504366 / 510933 | 8704 / 8680 | 2494.6 / 2988.3 | 3.49 |
| small 12 | 280/107/organic/lines/480/2100 | 12+60 | 3327 | 3360 | 6000 | 1.80 | 3302 / 57 | 5930 / 70 | full layout: the local result runs 1146 routes and bus taps  | 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 3.21 |
| partial | 100/0/layered/lines/240/1000 | 22+92 | 154 | 146 | 147 | 0.95 | 126 / 20 | 127 / 20 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 70470 / 73340 | 3628 / 3638 | 396.6 / 376.3 | 1.69 |
| partial | 100/0/organic/lines/240/1000 | 22+92 | 808 | 412 | 943 | 1.17 | 389 / 23 | 918 / 25 | local | 1296 / 1118 / 174 | 107899 / 112401 | 8806 / 11634 | 24.7 / 26.1 | 1.69 |
| partial | 100/30/layered/lines/240/1000 | 30+125 | 231 | 308 | 283 | 1.23 | 284 / 24 | 261 / 22 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 108387 / 118814 | 3580 / 3478 | 753.0 / 716.4 | 2.15 |
| partial | 100/30/organic/bar/240/1000 | 30+125 | 4842 | 5597 | 6561 | 1.36 | 5395 / 202 | 6381 / 180 | full layout: the local result runs 35 routes and bus taps th | 48 / 48 / 48 | 140895 / 139965 | 9118 / 9109 | 16.6 / 16.6 | 1.82 |
| partial | 100/30/organic/lines/240/1000 | 30+125 | 4686 | 4757 | 5972 | 1.27 | 4733 / 24 | 5946 / 27 | full layout: the local result runs 43 routes and bus taps th | 109 / 109 / 109 | 150739 / 149825 | 10047 / 10038 | 16.6 / 16.6 | 2.45 |
| partial | 280/107/layered/lines/480/2100 | 54+236 | 895 | 2769 | 2601 | 2.91 | 2711 / 58 | 2548 / 53 | full layout: the area <root> is layered; an import is cheape | 0 / 0 / 0 | 504366 / 508094 | 8704 / 8654 | 2494.6 / 3060.1 | 2.05 |
| partial | 280/107/organic/lines/480/2100 | 54+236 | 3326 | 3489 | 6694 | 2.01 | 3432 / 58 | 6632 / 63 | full layout: the local result runs 296 routes and bus taps t | 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 2.16 |
| large | 100/0/layered/lines/240/1000 | 240+1000 | 155 | 95 | 97 | 0.63 | 82 / 13 | 83 / 13 | full layout: the patch changes 240 of 340 nodes (limit 20 %) | 0 / 1263 / 1263 | 70470 / 113790 | 3628 / 2814 | 396.6 / 310.0 | 5.21 |
| large | 100/0/organic/lines/240/1000 | 240+1000 | 825 | 582 | 588 | 0.71 | 569 / 13 | 575 / 13 | full layout: the patch changes 240 of 340 nodes (limit 20 %) | 1296 / 2022 / 2022 | 107899 / 83402 | 8806 / 9992 | 24.7 / 14.1 | 5.21 |
| large | 100/30/layered/lines/240/1000 | 240+1000 | 230 | 258 | 233 | 1.01 | 241 / 17 | 219 / 13 | full layout: the patch changes 241 of 340 nodes (limit 20 %) | 0 / 0 / 0 | 108387 / 108387 | 3580 / 3580 | 753.0 / 753.0 | 7.01 |
| large | 100/30/organic/bar/240/1000 | 240+1000 | 4890 | 4971 | 4887 | 1.00 | 4802 / 168 | 4718 / 169 | full layout: the patch changes 270 of 340 nodes (limit 20 %) | 48 / 48 / 48 | 140895 / 140895 | 9118 / 9118 | 16.6 / 16.6 | 5.49 |
| large | 100/30/organic/lines/240/1000 | 240+1000 | 4692 | 4779 | 4699 | 1.00 | 4762 / 17 | 4683 / 16 | full layout: the patch changes 241 of 340 nodes (limit 20 %) | 109 / 109 / 109 | 150739 / 150739 | 10047 / 10047 | 16.6 / 16.6 | 9.39 |
| large | 280/107/layered/lines/480/2100 | 480+2100 | 894 | 937 | 901 | 1.01 | 906 / 31 | 869 / 32 | full layout: the patch changes 484 of 760 nodes (limit 20 %) | 0 / 0 / 0 | 504366 / 504366 | 8704 / 8704 | 2494.6 / 2494.6 | 6.69 |
| large | 280/107/organic/lines/480/2100 | 480+2100 | 3323 | 3433 | 3333 | 1.00 | 3397 / 36 | 3298 / 34 | full layout: the patch changes 484 of 760 nodes (limit 20 %) | 1408 / 1408 / 1408 | 642826 / 642826 | 16331 / 16331 | 820.5 / 820.5 | 7.36 |

## What it says

- Gate of the issue (hits never above a fresh import, time at most a third of it): **not met** as a whole.
- Where the local path runs and wins on time: organic views, small patches. Dense bus mesh 100/30 (lines): 0.13 of a
  fresh import for 4 nodes, bar: 0.11 and 0.18; no buses, 4 nodes: 0.34; crossings are lower than the import's on those views.
- Where it runs and hits are above the import's: the bus meshes (lines 167 against 109, bar 136 against 48, 78 against
  48). The check compares with the drawing before the patch, not with an import, and the earlier drawing already had more
  hits than the import of the whole graph has. Views without buses: fewer hits than the import (820 and 194 against 1 296),
  more bends (10 376 against 8 806), time 0.34 (4 nodes) and 0.67 (12 nodes), so the third is met only for 4 nodes.
- Layered views always take the full layout (root layered): continuing a layered area took 5 to 14 times an import and drew
  more crossings and bends in the first version (not kept in the table). An import of those views is already cheap (150 to
  900 ms), so there is nothing to win there.
- Large patches (the issue's, 240 to 484 nodes) fall back before any work (share of changed nodes above 20 %): the
  incremental time equals today's.
- The fallback after a failed local attempt costs the attempt: the dense and the 280/107 bus meshes take 1.2 to 2.0 times
  a fresh import for patches that fail the hits check (`partial`, `small 12`). The cheap check (hits counted as the metric
  does, bus taps, sibling overlaps) is run after the local layout; nothing predicts it before.
- The 280/107 mesh: the local result for 4 nodes runs 1 229 routes and bus taps through nodes, more than the drawing before
  the patch, and falls back (1.5 times a fresh import). The first version, whose check was looser, kept the local result
  there: 0.57 of a fresh import with 1 229 routes through nodes against 1 408 for the import.
- Today's patch into the `100/0` views without buses (warm start, not an import) is faster than a fresh import in this
  table (443 against 805 ms) and has more hits (1 506 against 1 296): the #234 finding stands; the incremental path
  reduces the hits (820) but does not fix the bends.
- The non-layout part of a patch at these sizes is 13 to 270 ms; at 1M nodes the coordinator's baseline measured 10.9 s of
  which 1.5 s layout: validation, structure and projection of the whole graph dominate there, and the incremental path does
  not change them (abstracting views are not covered at all).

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
