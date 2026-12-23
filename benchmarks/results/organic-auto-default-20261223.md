# Held-out check of `organicMethod: auto` as the default (#398, ADR 0056, ADR 0062), 2026-12-23

**Verdict: do not switch.** On 44 held-out organic views, `auto` fails on four (all the near-planar ones): the default draws them with 0 to 19
crossings, `auto` with 157 to 1,128. The default stays `none`. Nothing in the engine, docs or fingerprints was changed.

Machine: Apple M3 (8 cores), macOS 27.2.1, rustc 1.99.0, Node v24.21.0. Revision: origin/main `788ffce0`. Build: release (thin LTO),
`cargo build --release --locked -p arqlet-runtime --bin layout-command`, `CARGO_BUILD_JOBS=3`. The machine was **not idle**: 1-minute
load 7 to 17 over the run (column `load` of the rows). The firm figure is **instructions retired** (`/usr/bin/time -l`, whole process,
summed over both processes of a two-step view; one run per cell). No timing claim. One seed per view, so a view is a sample, not a rate.

Files: `organic-auto-default-20261223/gen.mjs` (the seeded generator; mulberry32, seeds 9101 to 9703, none of them the seed 722 LCG of the
corpus `auto` was fitted on), `run.mjs` (driver), `table.py` (verdict), `manifest-requests.json` (per request: seed, nodes, edges, sha256
of the request; for the fingerprint-set views the sha256 of the input dataset), `organic-auto-default-20261223.jsonl` (raw rows).
Reproduce: `ARQLET_ROOT=<folder with benchmarks/datasets and benchmarks/eval> node gen.mjs OUT; node run.mjs target/release/layout-command OUT > rows.jsonl; python3 table.py rows.jsonl`.

## Corpus (44 views, requests are `import`, `defaultStrategy: organic`, `scene: false`, default options vs `{"organicMethod": "auto"}`)

- sparse random, 0.5 to 1.2 links per node, 60 to 450 nodes (5); near-planar lattices 8x14 to 20x20 with dropped edges and diagonals (4);
  random trees, one deep, one with 15 chords, 100 to 500 nodes (4); dense random, 99 to 500 nodes, 1.3 to 8 links per node, straddling
  the thresholds (100 children, 1.5 links per child), with self-loops, parallel and reversed edges on every other one (13);
  several components, 3 to 40 (5, one with 13 mixed sizes); nested groups, 3 to 10 containers, one with two levels (4);
  pinned (`pin` after the import, two views) and warm start (a drag, one view), which must take the default path (3);
  fingerprint-set datasets that were not in the 76-request corpus, `defaultStrategy: organic`, limit 400: tree-200, tree-300,
  synthetic-2k, synthetic-5k, full-1000, layerweave-code (a drifting local input; hash in the manifest) (6).
- elk-rs: the harness (`benchmarks/eval/compare.mjs`, `area-budget.mjs`) runs it as a layered engine only; it has no organic
  placement, so there is no like-for-like column. Not run.

## Gates (CLAUDE.md "Benchmarks", ADR 0056 section 2)

Per view, lexicographically: error, then geometry issues + overlaps + line-node hits, then crossings, then bends (never traded for
area or length). FAIL: `auto` worse than a **valid** default on crossings or bends, or invalid where the default is valid.

## Result

Totals over the 44 views (instructions e9, geometry issues, overlaps, hits, crossings, bends): default 878.5, 1,381, 334, 61,450,
964,124, 138,615; `auto` 350.8, 165, 17, 3,118, 545,379, 109,885. In the totals `auto` is far ahead, because the default is invalid
on 22 views. The totals hide the failures.

- Identical to the default (same geometry): 22 views: the 4 trees, 3 of 4 nested, `pinned-nested`, the six fingerprint-set datasets,
  and nine others that `auto` leaves on the stress path (`sparse-n60`, `sparse-n150-d1.2`, `dense-n99-d3`, `dense-n100-d1.3`,
  `dense-n120-d1.4`, `comp-5x40`, `comp-20x15`, ...). Eight of these keep the default's own issues (hits or geometry issues; for
  example `dense-n99-d3` 1,101 hits, `comp-20x15` 156 issues, 17 overlaps, 1,668 hits): `auto` does not help below its thresholds.
- `auto` valid where the default is not: 14 views. `auto` not worse (both valid, fewer crossings and bends): 4 (`sparse-n450`,
  `dense-n400-d2`, `dense-n500-d1.6`, `comp-40x8`).
- **FAIL: 4 views**, all `near-planar`, all placed by the constructive branch (the diagnostic: `1 organic areas placed
  constructively, 0 with the stress`), default valid (0 issues, 0 overlaps, 0 hits):

| view | n / e | links per node | crossings default -> auto | bends default -> auto | area per box d / a |
|---|---|---:|---|---|---|
| planar-10x10-s9201 | 100 / 172 | 1.7 | 0 -> 164 | 328 -> 348 (+6.1 %) | 6.6 / 7.8 |
| planar-15x15-s9202 | 225 / 513 | 2.3 | 2 -> 391 | 966 -> 972 (+0.6 %) | 8.4 / 7.4 |
| planar-20x20-s9203 | 400 / 816 | 2.0 | 19 -> 1,128 | 1,540 -> 1,582 (+2.7 %) | 21.7 / 6.3 |
| planar-8x14-s9204 | 112 / 293 | 2.6 | 4 -> 157 | 514 -> 476 (-7.4 %) | 4.4 / 7.9 |

- **Not a failure by the gate (the default is invalid there) but worse in bends, to be read as a warning:** `dense-n250-d4`
  bends 3,814 -> 5,310 (+39 %), `dense-n300-d3` 2,491 -> 5,457 (+119 %), `dense-n200-d2.5` 1,961 -> 1,995 (+1.7 %); crossings are
  lower on all three (64,348 -> 41,648; 48,775 -> 19,078; 14,410 -> 7,802). The default has 4,486 to 16,105 hits there. Bends
  before crossings is the wrong order for these, but the gate order is crossings first and the validity of the default decides.
- Instructions: 878.5e9 against 350.8e9; the default path views (20 identical) cost the same in both variants.

## Why `auto` fails on near-planar input

`auto` selects by size and density only (at least 100 children and at least 1.5 links per child, or one component per 10 children).
A planar or near-planar graph at 1.7 to 2.6 links per node passes the density test, so the constructive placement runs: communities
on grid cells, boxes packed. The stress placement of the default embeds a planar graph with almost no crossings (0 to 19 on all
four); the community grid does not keep the planar structure, and the router around the grid of boxes then makes 157 to 1,128
crossings. The bends are not the problem there (-7 % to +6 %), the crossings are, and crossings come before bends in
`DEFAULT_OBJECTIVES`. What D does worse is therefore a property of the cell grid, not of the threshold: moving 1.5 would not help
(`planar-8x14` has 2.6 links per node, as dense inputs have). The rule has no test for "the stress already draws this without
crossings", which would be what separates these from the dense random graphs where the default is invalid.

## What would be needed to switch (not done; no option or rule was added)

A rule that keeps near-planar areas on the stress path (for example a planarity test or the crossing count of the stress result
before choosing: topology has a planarity embedding, `crates/topology`), or a straightening of D that preserves the stress's
crossings; then a new held-out run with the same gate, including the lattice family, and a check of the three dense views whose
bends are higher than the default's. The generator and driver here are the gate.

## Checks

Not switched, so no fmt, test, fingerprint or parity run (no code changed). Not measured: threads, WASM, an idle machine, repeats,
elk-rs (no organic placement in it), several seeds per category.

## Per-view table

| view | cat | n/e | instr e9 d/a | g/o/h default | g/o/h auto | x default | x auto | b default | b auto | area d/a | same geometry | verdict |
|---|---|---|---|---|---|---:|---:|---:|---:|---|---|---|
| sparse-n60-d0.6-s9101 | sparse | 60/36 | 0.14 / 0.14 | 0/0/0 | 0/0/0 | 1 | 1 | 62 | 62 | 6.7 / 6.7 | yes | identical |
| sparse-n150-d0.9-s9102 | sparse | 150/135 | 1.09 / 0.13 | 0/0/6 | 0/0/0 | 149 | 55 | 616 | 244 | 8.2 / 5 | no | better (default invalid) |
| sparse-n300-d1.1-s9103 | sparse | 300/330 | 18.70 / 0.40 | 58/7/780 | 0/0/0 | 1313 | 498 | 1438 | 940 | 4.7 / 4.6 | no | better (default invalid) |
| sparse-n450-d0.5-s9104 | sparse | 450/225 | 1.50 / 0.19 | 0/0/0 | 0/0/0 | 43 | 14 | 464 | 110 | 26 / 4.5 | no | not worse |
| sparse-n150-d1.2-s9105 | sparse | 150/180 | 2.49 / 2.49 | 0/0/136 | 0/0/136 | 345 | 345 | 797 | 797 | 5.2 / 5.2 | yes | identical |
| planar-10x10-s9201 | near-planar | 100/172 | 0.34 / 0.11 | 0/0/0 | 0/0/0 | 0 | 164 | 328 | 348 | 6.6 / 7.8 | no | FAIL: crossings 0->164 (+16300.0%); bends 328->348 (+6.1%) |
| planar-15x15-s9202 | near-planar | 225/513 | 0.99 / 0.28 | 0/0/0 | 0/0/0 | 2 | 391 | 966 | 972 | 8.4 / 7.4 | no | FAIL: crossings 2->391 (+19450.0%); bends 966->972 (+0.6%) |
| planar-20x20-s9203 | near-planar | 400/816 | 1.39 / 0.54 | 0/0/0 | 0/0/0 | 19 | 1128 | 1540 | 1582 | 21.7 / 6.3 | no | FAIL: crossings 19->1128 (+5836.8%); bends 1540->1582 (+2.7%) |
| planar-8x14-s9204 | near-planar | 112/293 | 0.55 / 0.13 | 0/0/0 | 0/0/0 | 4 | 157 | 514 | 476 | 4.4 / 7.9 | no | FAIL: crossings 4->157 (+3825.0%) |
| tree-n100-x0-s9301 | tree | 100/99 | 0.50 / 0.50 | 0/0/0 | 0/0/0 | 2 | 2 | 198 | 198 | 6.3 / 6.3 | yes | identical |
| tree-n300-x0-s9302 | tree | 300/299 | 2.49 / 2.49 | 0/0/0 | 0/0/0 | 46 | 46 | 702 | 702 | 7.4 / 7.4 | yes | identical |
| tree-n500-x0-s9303 | tree | 500/499 | 1.82 / 1.82 | 0/0/0 | 0/0/0 | 36 | 36 | 876 | 876 | 33.7 / 33.7 | yes | identical |
| tree-n200-x15-s9304 | tree | 200/213 | 1.14 / 1.14 | 0/0/0 | 0/0/0 | 55 | 55 | 482 | 482 | 6.5 / 6.5 | yes | identical |
| dense-n100-d1.3-s9401 | dense | 100/143 | 0.90 / 0.90 | 0/0/30 | 0/0/30 | 191 | 191 | 687 | 687 | 6.5 / 6.5 | yes | identical |
| dense-n100-d1.5-s9402 | dense | 100/150 | 1.72 / 0.11 | 0/0/106 | 0/0/0 | 1359 | 373 | 1082 | 428 | 4.5 / 7.9 | no | better (default invalid) |
| dense-n99-d3-s9403 | dense | 99/310 | 6.74 / 6.74 | 0/0/1101 | 0/0/1101 | 4051 | 4051 | 2105 | 2105 | 3.2 / 3.2 | yes | identical |
| dense-n100-d2-s9404 | dense | 100/200 | 5.86 / 0.15 | 0/0/118 | 0/0/0 | 4160 | 1088 | 2324 | 746 | 4.4 / 7.9 | no | better (default invalid) |
| dense-n120-d1.4-s9405 | dense | 120/181 | 2.20 / 2.20 | 0/0/175 | 0/0/175 | 402 | 402 | 871 | 871 | 5.7 / 5.7 | yes | identical |
| dense-n150-d1.7-s9406 | dense | 150/255 | 16.92 / 0.22 | 0/0/171 | 0/0/0 | 6367 | 1424 | 3356 | 1102 | 4.4 / 7.8 | no | better (default invalid) |
| dense-n200-d2.5-s9407 | dense | 200/513 | 30.98 / 0.43 | 136/26/4486 | 0/0/0 | 14410 | 7802 | 1961 | 1995 | 3.6 / 8.1 | no | better (default invalid) |
| dense-n250-d4-s9408 | dense | 250/1000 | 57.48 / 0.97 | 228/83/13817 | 0/0/0 | 64348 | 41648 | 3814 | 5310 | 2.7 / 9.2 | no | better (default invalid) |
| dense-n300-d3-s9409 | dense | 300/913 | 41.76 / 1.22 | 382/139/16105 | 0/0/0 | 48775 | 19078 | 2491 | 5457 | 2.8 / 7.6 | no | better (default invalid) |
| dense-n400-d2-s9410 | dense | 400/800 | 3.89 / 1.22 | 0/0/0 | 0/0/0 | 19292 | 10984 | 7586 | 5172 | 14.3 / 8.6 | no | not worse |
| dense-n500-d1.6-s9411 | dense | 500/813 | 3.76 / 1.23 | 0/0/0 | 0/0/0 | 9667 | 8386 | 6143 | 3651 | 19 / 7.9 | no | not worse |
| dense-n500-d5-s9412 | dense | 500/2500 | 28.06 / 5.96 | 0/0/600 | 0/0/0 | 552540 | 247439 | 35332 | 20082 | 19.1 / 7.8 | no | better (default invalid) |
| dense-n160-d8-s9413 | dense | 160/1293 | 156.94 / 1.12 | 150/36/14613 | 0/0/0 | 108115 | 97460 | 6929 | 6833 | 2.7 / 7.6 | no | better (default invalid) |
| comp-5x40-d1.0 | components | 200/195 | 1.01 / 1.01 | 0/0/1 | 0/0/1 | 4 | 4 | 428 | 428 | 4.3 / 4.3 | yes | identical |
| comp-20x15-d1.5 | components | 300/435 | 18.07 / 18.07 | 156/17/1668 | 156/17/1668 | 1709 | 1709 | 1246 | 1246 | 2.4 / 2.4 | yes | identical |
| comp-mixed-d2.0 | components | 260/496 | 23.67 / 0.39 | 102/10/1521 | 0/0/0 | 4652 | 1735 | 2376 | 1468 | 2.8 / 12.5 | no | better (default invalid) |
| comp-40x8-d1.0 | components | 320/280 | 0.97 / 0.21 | 0/0/0 | 0/0/0 | 31 | 14 | 558 | 134 | 22.6 / 1.8 | no | not worse |
| comp-3x80-d2.5 | components | 240/593 | 28.68 / 0.52 | 88/6/2400 | 0/0/0 | 7677 | 3185 | 2754 | 2588 | 3.3 / 10.1 | no | better (default invalid) |
| nested-6x40-d2.0 | nested | 240/486 | 1.73 / 1.72 | 0/0/0 | 0/0/0 | 1435 | 1435 | 2488 | 2488 | 5.3 / 5.3 | yes | identical |
| nested-4x60-d3.0 | nested | 240/739 | 2.90 / 2.90 | 0/0/0 | 0/0/0 | 9572 | 9572 | 7434 | 7434 | 5.6 / 5.6 | yes | identical |
| nested-10x15-d1.2 | nested | 150/192 | 0.53 / 0.53 | 0/0/0 | 0/0/0 | 78 | 78 | 704 | 704 | 10.4 / 10.4 | yes | identical |
| nested-3x2x50-d2.2 | nested | 300/668 | 2.12 / 2.13 | 0/0/0 | 0/0/0 | 9780 | 9780 | 5528 | 5528 | 25.9 / 25.9 | yes | identical |
| pinned-dense-n150 | pinned | 150/400 | 27.07 / 0.61 | 0/0/807 | 0/0/0 | 9044 | 4454 | 5716 | 1774 | 3.2 / 8 | no | better (default invalid) |
| pinned-nested | pinned | 210/529 | 3.38 / 3.37 | 0/0/0 | 0/0/0 | 5293 | 5293 | 5042 | 5042 | 6.3 / 6.3 | yes | identical |
| warm-dense-n200-drag | warm-start | 200/520 | 92.45 / 1.06 | 72/10/2802 | 0/0/0 | 22851 | 8596 | 4624 | 2770 | 3.2 / 8.1 | no | better (default invalid) |
| ds-tree-200 | fingerprint-set | 200/199 | 41.29 / 41.29 | 4/0/2 | 4/0/2 | 20 | 20 | 0 | 0 | 6.3 / 6.3 | yes | identical |
| ds-tree-300 | fingerprint-set | 300/299 | 57.38 / 57.38 | 5/0/5 | 5/0/5 | 48 | 48 | 37 | 37 | 5.5 / 5.5 | yes | identical |
| ds-synthetic-2k | fingerprint-set | 400/801 | 75.82 / 75.76 | 0/0/0 | 0/0/0 | 9772 | 9772 | 4020 | 4020 | 71.9 / 71.9 | yes | identical |
| ds-synthetic-5k | fingerprint-set | 400/720 | 14.84 / 14.81 | 0/0/0 | 0/0/0 | 4520 | 4520 | 3377 | 3377 | 47.7 / 47.7 | yes | identical |
| ds-full-1000 | fingerprint-set | 400/548 | 7.28 / 7.28 | 0/0/0 | 0/0/0 | 11194 | 11194 | 4352 | 4352 | 10.6 / 10.6 | yes | identical |
| ds-layerweave-code | fingerprint-set | 400/810 | 88.96 / 88.95 | 0/0/0 | 0/0/0 | 30752 | 30752 | 4267 | 4267 | 68.2 / 68.2 | yes | identical |

| totals | instr e9 | geometry issues | overlaps | hits | crossings | bends |
|---|---:|---:|---:|---:|---:|---:|
| default | 878.5 | 1381 | 334 | 61450 | 964124 | 138615 |
| auto | 350.8 | 165 | 17 | 3118 | 545379 | 109885 |

views: 44, failures: 4
- planar-10x10-s9201: FAIL: crossings 0->164 (+16300.0%); bends 328->348 (+6.1%)
- planar-15x15-s9202: FAIL: crossings 2->391 (+19450.0%); bends 966->972 (+0.6%)
- planar-20x20-s9203: FAIL: crossings 19->1128 (+5836.8%); bends 1540->1582 (+2.7%)
- planar-8x14-s9204: FAIL: crossings 4->157 (+3825.0%)
