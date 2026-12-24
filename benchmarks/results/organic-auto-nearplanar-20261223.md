# `organicMethod: auto` on near-planar areas: lattice plus chords, other planar graphs, large planar areas (#398, ADR 0056, ADR 0062), 2026-12-23

**Verdict: the planarity rule fails the gate on 12 of 27 held-out views.** The failures are all of one kind: a planar area plus a few
links (1 to 20 random chords). Plain planarity flips the branch from the stress (as the default draws it) to the constructive placement, and
the constructive placement has many more crossings than the default (+51 % to +6,883 %), and on 3 views also more bends. `auto` is not
fit to become the default on this rule as it stands. The default was not switched; `organicMethod` stays `none`; no engine change.

Machine: Apple M3 (8 cores), macOS 27.2.1, rustc 1.99.0, Node v24.21.0. Revision: origin/main `1fdffc95` (contains #1197). Build: release
(thin LTO), `CARGO_BUILD_JOBS=3`. Load: 1-minute load 16 to 17 over the run (not idle). The firm figure is **instructions retired**
(`/usr/bin/time -l`, whole process, one run per cell); no timing claim. Driver `run.mjs` and gate `table.py` are those of
`organic-auto-default-20261223/` unchanged (copied); generator `gen.mjs` here. Raw rows: `organic-auto-nearplanar-20261223.jsonl`;
requests: `gen.mjs OUTDIR` (seeds 9801 to 9827 in order of the table, one per view; each lattice's chords come from the view's seed); the
sha256 of every request is in `organic-auto-nearplanar-20261223/manifest-requests.json`. One seed per view, so the size of the effect
(many views, all the same direction) is the evidence, not any single number.

## Corpus (27 views)

- Lattices w x h (10x10, 15x15, 20x20, 8x14) with 0, 1, 5 and 20 random extra links (distinct, not yet adjacent node pairs; edge directions
  random; 16 views). `+0` is the planar control.
- Other planar graphs: `disc-r10` (triangulated disc, 331 nodes, 930 links, plus 1 and 5 chords), `prism-150` (circular ladder, 300 nodes,
  450 links), `tree-n300+3`, `tree-n300+12`, `tree-n300+3-deep` (tree plus chords; 302 to 311 links on 300 nodes, so under 1.5 links per
  child: these never reach the planarity test, they are on the "components" branch and are identical to the default).
- Large planar areas for the cost of the embedding: `lat-25x25` (625 children) and `lat-30x30` (900), each with 0 and 1 chord.

## Per view

| view | n / links | crossings default / auto | bends default / auto | hits default / auto | branch of `auto` | verdict |
|---|---|---|---|---|---|---|
| lat-10x10+0 | 100 / 180 | 0 / 0 | 356 / 356 | 0 / 0 | stress | identical |
| lat-10x10+1 | 100 / 181 | 32 / 184 | 468 / 366 | 0 / 0 | constructive | FAIL: crossings +152 |
| lat-10x10+5 | 100 / 185 | 17 / 165 | 386 / 356 | 0 / 0 | constructive | FAIL: crossings +148 |
| lat-10x10+20 | 100 / 200 | 695 / 457 | 902 / 522 | 171 / 0 | constructive | better (default invalid: 171 hits) |
| lat-15x15+0 | 225 / 420 | 0 / 0 | 808 / 808 | 0 / 0 | stress | identical |
| lat-15x15+1 | 225 / 421 | 0 / 0 | 820 / 820 | 0 / 0 | stress | identical |
| lat-15x15+5 | 225 / 425 | 380 / 1007 | 1116 / 1036 | 0 / 0 | constructive | FAIL: crossings +627 |
| lat-15x15+20 | 225 / 440 | 855 / 1295 | 1670 / 1062 | 0 / 0 | constructive | FAIL: crossings +440 |
| lat-20x20+0 | 400 / 760 | 0 / 0 | 1118 / 1118 | 0 / 0 | stress | identical |
| lat-20x20+1 | 400 / 761 | 113 / 851 | 1318 / 1156 | 0 / 0 | constructive | FAIL: crossings +738 |
| lat-20x20+5 | 400 / 765 | 304 / 1380 | 1626 / 1572 | 0 / 0 | constructive | FAIL: crossings +1076 |
| lat-20x20+20 | 400 / 780 | 1035 / 2340 | 1980 / 2086 | 0 / 0 | constructive | FAIL: crossings +1305, bends +106 |
| lat-8x14+0 | 112 / 202 | 0 / 0 | 112 / 112 | 0 / 0 | stress | identical |
| lat-8x14+1 | 112 / 203 | 22 / 223 | 416 / 374 | 0 / 0 | constructive | FAIL: crossings +201 |
| lat-8x14+5 | 112 / 207 | 48 / 230 | 468 / 430 | 0 / 0 | constructive | FAIL: crossings +182 |
| lat-8x14+20 | 112 / 222 | 522 / 558 | 1004 / 638 | 185 / 0 | constructive | better (default invalid: 185 hits) |
| disc-r10 | 331 / 930 | 0 / 0 | 1802 / 1802 | 0 / 0 | stress | identical |
| disc-r10+1 | 331 / 931 | 236 / 236 | 1862 / 1862 | 0 / 0 | stress | identical |
| disc-r10+5 | 331 / 935 | 1157 / 3564 | 2176 / 2784 | 0 / 0 | constructive | FAIL: crossings +2407, bends +608 |
| tree-n300+3 | 300 / 302 | 46 / 46 | 636 / 636 | 0 / 0 | stress | identical |
| tree-n300+12 | 300 / 311 | 78 / 78 | 742 / 742 | 0 / 0 | stress | identical |
| tree-n300+3-deep | 300 / 302 | 3 / 3 | 558 / 558 | 0 / 0 | stress | identical |
| prism-150 | 300 / 450 | 11 / 11 | 802 / 802 | 0 / 0 | stress | identical |
| lat-25x25+0 | 625 / 1200 | 0 / 0 | 2400 / 2400 | 0 / 0 | stress | identical |
| lat-25x25+1 | 625 / 1201 | 12 / 838 | 2352 / 1884 | 0 / 0 | constructive | FAIL: crossings +826 |
| lat-30x30+0 | 900 / 1740 | 0 / 0 | 3480 / 3480 | 0 / 0 | stress | identical |
| lat-30x30+1 | 900 / 1741 | 91 / 2853 | 3502 / 4052 | 0 / 0 | constructive | FAIL: crossings +2762, bends +550 |

Totals over the 27 views (instructions e9, hits, crossings, bends): default 45.0, 356, 5,657, 34,880; `auto` 32.1, 0, 16,319, 33,814. The totals
hide the split: on the two views where the default is invalid (`lat-10x10+20` 171 hits, `lat-8x14+20` 185 hits) `auto` is valid and has
fewer crossings and bends; on the 12 failing views the default is valid with few crossings.

## Where plain planarity flips the branch

| step | what happens |
|---|---|
| planar (`+0`), all 8 views | `auto` = stress = default, identical geometry; 0 crossings on all lattices |
| lattice +1 chord, planar still (`lat-15x15+1`, `disc-r10+1`: the chord joins two nodes on one face) | stays on the stress, identical to the default (0 and 236 crossings) |
| lattice +1 chord, nonplanar (10x10, 20x20, 8x14, 25x25, 30x30) | flips to constructive: default 32, 113, 22, 12, 91 crossings against `auto` 184, 851, 223, 838, 2,853 (+475 % to +6,883 %); bends are lower on four of the five, higher on 30x30 (3,502 -> 4,052), but crossings come first |
| +5 chords | all 5 views fail on crossings (default 17 to 1,157, `auto` 165 to 3,564) |
| +20 chords | 15x15 and 20x20 fail (855 -> 1,295; 1,035 -> 2,340 and +106 bends); 10x10 and 8x14 are won by `auto`, because the default is invalid there |

So the constructive branch is worse than the default as soon as the area is "planar plus a few links": a single chord costs 10 to 70 times
the default's crossings on the 400 to 900 child areas. The stress still draws such an area almost planar (12 crossings on `lat-25x25+1`);
the grid of communities does not, because a random chord crosses the lattice's communities.

## A candidate rule, measured (not built)

Skewness upper bound `s`: the number of links rejected when the links are added one by one in input order and kept while the graph stays
planar (an upper bound on the number of links to remove for planarity; order dependent). Measured with a throwaway test (not committed; per
view 0.0 to 13 s in release, because it runs the planarity test once per link, so it is **not** a candidate implementation as it stands).
Views whose density test passes (at least 1.5 links per child):

| views | s (greedy bound) | s / links | `auto` against default |
|---|---|---|---|
| lattices +1, +5, +20 (n 100 to 900), `disc-r10+5` | 1 to 19 (`disc+5`: 4) | 0.2 % to 9 % | fail on 12; won on the 2 where the default is invalid |
| corpus `dense-n100-d1.5` | 32 | 21 % | `auto` better (1,359 -> 373 crossings, 106 -> 0 hits) |
| corpus `dense-n100-d2`, `dense-n150-d1.7`, `pinned-dense-n150`, `dense-n200-d2.5`, `warm-dense-n200` | 74 to 263 | 15 % to 49 % | `auto` better or default invalid |
| corpus `nested-*`, `comp-mixed`, `comp-3x80`, `dense-n400-d2`, `dense-n500-d1.6` | 118 to 330 | 25 % to 51 % | `auto` better, or identical (nested) |
| corpus views over `3n - 6` links (`dense-n99-d3`, `n160-d8`, `n250-d4`, `n300-d3`, `n500-d5`) | not computed (refused at once as nonplanar) | | `auto` better or identical |

On this data a threshold separates the two groups: every failing view has `s <= 19` or `s / links <= 9 %`; every corpus view where `auto`
wins has `s >= 32` or `s / links >= 15 %`. The gap (19 to 32 absolute, 9 % to 15 % relative) is narrow and rests on 27 plus 38 views with
one seed each; it would be a new constant (a knob) fitted on this family. Two things argue against building it now: the greedy bound needs a
planarity test per link (quadratic times m: 13 s on the 900-child lattice against 4 s for the whole import), so a usable version needs an
incremental or cheaper test (for example to stop after `k + 1` rejections, `k` at most about 25, which costs about `k` extra full tests
plus the passes over the accepted prefix; not measured); and the two views where `auto` wins with `s = 18` and `19` (default invalid) would
be given up. The "planar after removing at most `k` links" form is therefore the smallest rule I can state with data, with `k` between 19
and 31, but it is not one small deterministic change. A second candidate, a crossing estimate of the stress path (run the stress, count its
hits and crossings, switch only if it is invalid or worse than a budget), needs the stress run first and costs more than any gate here.
Neither is built.

## Cost of the embedding on large planar areas

Instructions retired of `auto` minus default on the planar views (the only difference is the planarity test, then the same stress):

| view | children | links | default e9 | `auto` e9 | test e9 | share of the default |
|---|---|---|---|---|---|---|
| lat-10x10+0 | 100 | 180 | 0.379 | 0.363 | -0.016 | noise |
| lat-8x14+0 | 112 | 202 | 0.488 | 0.495 | 0.007 | 1 % |
| lat-15x15+0 | 225 | 420 | 0.923 | 0.948 | 0.025 | 3 % |
| prism-150 | 300 | 450 | 2.504 | 2.528 | 0.024 | 1 % |
| disc-r10 | 331 | 930 | 1.468 | 1.704 | 0.236 | 16 % |
| lat-20x20+0 | 400 | 760 | 1.396 | 1.483 | 0.088 | 6 % |
| lat-25x25+0 | 625 | 1,200 | 2.410 | 2.649 | 0.239 | 10 % |
| lat-30x30+0 | 900 | 1,740 | 3.665 | 4.090 | 0.424 | 12 % |

The planar case is the embedding's worst case (it runs to the end). The test grows faster than the stress but stays at 0.2 to 0.4 e9
instructions at 625 to 900 children: no cost problem at these sizes; the disc (many links per node) is the most expensive per child.

## Checks

The default's fingerprints are untouched (no engine change on this branch). Not run: the quality gate on more than one seed per view; a
real implementation of either candidate.
