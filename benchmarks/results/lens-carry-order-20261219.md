# Lens switch with carry: laid out from the order of the old drawing (#749, criteria 2 and 3, provisional)

Machine: Apple M3 (arm64), macOS (Darwin 27.2); a shared machine at load average 150 to 900 on 8 cores during the whole session:
the wall times below are noise (read none as a result); the instruction counts (`/usr/bin/time -l`, "instructions retired") are
the figures that count. Build: `cargo build --release -p arqlet-runtime --example lens_switch`; seed 1; requests through `dispatch`.
Revision: branch `lens-carry2-749`, based on `5f8875f3` (working tree before the commit).
Instruction counts: `REQ=none|fresh|plain|carry ONLY=<case> /usr/bin/time -l lens_switch <persons> <institutions> 1`: the first
layout plus five requests of one kind; per request = (count of the kind minus count of `none`) / 5. "fresh": the bare request;
"plain": the same request with the old snapshot beside it and without `start` (it parses the same input as the carry).

Mechanism: where neither the append nor the removal applies, and the derived graph has more than 60 nodes (below it the pins keep
every place, and still carry), the target lens is laid out whole by `arqlet_layout::compute` with the old snapshot and
`stableOrder` (the plans of the old drawing give the start of the order). `carriedBy: "order"`; the answer has `keptInOrder`.
The routes are those of a complete layout, so the routing problem of the 2026-12-17 note (full channels, new routes sharing
lines) does not arise; the channels widen as the layout needs. The default margin of `stableOrder` (2 %) was kept: a frozen order
(margin 100) keeps every box in order at 300 persons but draws 19 % more bends and 7 % more crossings than a fresh layout; 2 %
draws 2 % fewer bends and 2 % more crossings.

## Instructions per request (millions)

| size | switch | fresh | plain | carry | carry / fresh | carry / plain | carried by |
|---|---|---|---|---|---|---|---|
| 300 / 20 | add the awards | 624 | 716 | 786 | 1.26 | 1.10 | order |
| 300 / 20 | add the awards, drop the knows edges | 110 | 203 | 239 | 2.2 | 1.18 | order |
| 100 / 10 | add the awards | 149 | 175 | 190 | 1.28 | 1.09 | order (see note) |
| 100 / 10 | add the awards, drop the knows edges | 40 | 66 | 77 | 1.9 | 1.17 | order |

(The 100 / 10 add-awards row was taken with a build that tried an early decline of the append, later removed; it sent that case to the order path. With the committed code that case is carried by the append, as in `lens-carry-20261215.md`.)

## Quality (published metric, line-node hits / shared line pairs / crossings / bends)

| size | switch | fresh | carried | boxes in rank and order (of shared) |
|---|---|---|---|---|
| 300 / 20 | add the awards | 0 / 0 / 1812 / 648 | 0 / 0 / 1848 / 636 | 374 of 376 |
| 300 / 20 | add the awards, drop the knows edges | 0 / 0 / 0 / 30 | 0 / 0 / 0 / 30 | 173 of 376 |
| 100 / 10 | add the awards, drop the knows edges | 0 / 0 / 0 / 14 | 0 / 0 / 0 / 14 | 40 of 127 |
| 300 / 20 | workplace, then award (grouping) | 0 / 0 / 1482 / 576 | 0 / 0 / 1482 / 576 | 20 of 320 |
| 300 / 20 | regroup kind to workplace | 0 / 0 / 1812 / 648 | 0 / 0 / 1909 / 658 | 0 of 325 (the groups differ) |

Line-node hits and shared lines are 0 in every row, fresh and carried.

## Findings

- Criterion 2 for the removals is met and was before (`lens-carry-removals-20261216.md`: every shared box keeps its place).
- Criterion 2 for additions beyond the append (300 persons, add the awards): the order path keeps 374 of 376 shared boxes in rank
  and order. Of the 59 boxes that a fresh layout of the target also leaves in rank and order, 58 stay (one institution swaps
  with a neighbour: the order sweep wins more than the 2 % margin). The test allows one in twenty plus one.
- Criterion 2 for a switch that adds and removes: **not met**. At 100 persons 10 of the 39 boxes that a fresh layout leaves in rank
  and order change them (all ten institutions); the margin is not the cause (the same at margins 10, 25 and 100). Open.
- Criterion 3: **not met**. The order path costs 1.1 to 1.2 times the like-for-like fresh request (the one that parses the same
  snapshot) and 1.3 to 2.2 times the bare fresh request. The append attempt that precedes it (a prepare and a small import of the
  new group) is part of the extra; an early decline on the derived graph was tried and removed (the derived graph has many more
  edges than the drawn one, so it declined the 100 persons append that applies).
- The pins carry keeps 0 to 20 of 376 boxes at 300 persons; the order path replaces it above 60 derived nodes. A small view keeps
  the pins (they hold 12 of 12).
- Default answers without `start` are unchanged (the layout crate is not touched). Not run here: the fingerprint comparison.
