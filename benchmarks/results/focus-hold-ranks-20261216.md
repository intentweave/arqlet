# Hold the ranks (`focusHoldRanks`, #855 step 2, option B), measurement, 2026-12-16

Result: option B does not reach the goal and is dropped. Measured with a prototype, then removed; only this record stays.
The prototype is commit `a3d01b50` on branch `focus-hold-ranks-855` (the next commit reverts it); the harness is the ignored test
`focus_set::hold_gates` in that commit.

## What was built

`focusHoldRanks: true` (with `focusBlock`, on a continuation): the start along the flow of every node of the drawing being
continued (same parent, area not reversed) is a lower bound for the rank that holds the node in the new arrangement. It is
applied inside the arrangement of each layered area, after the channels have their widths (the last step before the area's
size is fixed): a rank that starts before its bound moves on to it, and the ranks after it with it. No placed box is moved
afterwards, the routes are built from the result (the lesson of the packing in rank space). A rank that still starts
later than its bound (a new rank, or a channel that needs more tracks) is named in the layout diagnostics (area, rank, by how
much: `focusHoldRanks: rank k of <area> starts d further along the flow than the bound it held`). Without the option the
output is unchanged (the bound is empty); a first drawing has no earlier drawing, so it equals step 1.

## Method

Same as `focus-reserve-20261216.md`: `import` at limit 100, first set the five best-connected top-level nodes that are not
bus lines, growth by 1, 2 and 5 of the next ones, `configure` with `start: {carry: {tolerance: 0}}`. Only 10 of the 19 views have
enough top-level nodes (25 growths; the other nine have none). Each growth was run with and without the option on the same
first drawing, so the first drawing is identical (its area, crossings and bends against step 1 and the unfocused view are
in the reserve record's table). Machine: Apple M3, macOS, `--profile fast` test build, revision `70c4078e` plus the
prototype; the machine was loaded by other work (load average 45, 36, 39 at the start), so the seconds are indicative only (no
timing claim). Gates per drawing: 0 line-node hits, 0 sibling overlaps, 0 geometry issues, edges complete in logical
direction: all 100 drawings (first and grown, with and without) pass.

Columns: members+block moved = of the first set (5) and the block, scene boxes compared before and after (goal 0); max dx, dy =
largest shift of those along each axis; others moved = other nodes whose box changed; root ranks moved = ranks of the root area
that start elsewhere than before (matched by a shared node), with the largest distance; reported = lines
`focusHoldRanks` in the diagnostics; area, crossings and bends are those after the growth; seconds are the growth by
`configure` and a fresh `import` of the grown set.

| dataset | hold | initial area/cr/bends | gates | growth | members+block moved (of 6) | max dx | max dy | others moved | root ranks moved (by) | reported | area after/cr/bends | gates | s grown/fresh |
| workflow-dag | step1 | 23568k/1054/939 | ok | 1 | 3 | 3744.0 | 0.0 | 63 | 1 (3558.0) | 0 | 27304k/2370/963 | ok | 0.034/0.02 |
| workflow-dag | step1 | 23568k/1054/939 | ok | 2 | 3 | 3708.0 | 0.0 | 63 | 1 (5394.0) | 0 | 25486k/1374/784 | ok | 0.032/0.021 |
| workflow-dag | B | 23568k/1054/939 | ok | 1 | 3 | 3732.0 | 0.0 | 63 | 1 (3546.0) | 8 | 28270k/2381/967 | ok | 0.033/0.02 |
| workflow-dag | B | 23568k/1054/939 | ok | 2 | 4 | 3732.0 | 0.0 | 63 | 1 (5430.0) | 10 | 26657k/1403/790 | ok | 0.036/0.021 |
| petri-net | step1 | 1431k/29/110 | ok | 1 | 6 | 32.0 | 0.0 | 18 | 6 (62.0) | 0 | 2432k/56/120 | ok | 0.005/0.004 |
| petri-net | step1 | 1431k/29/110 | ok | 2 | 6 | 438.0 | 0.0 | 18 | 6 (438.0) | 0 | 1649k/71/118 | ok | 0.005/0.003 |
| petri-net | step1 | 1431k/29/110 | ok | 5 | 6 | 392.0 | 0.0 | 19 | 5 (1878.0) | 0 | 1592k/166/112 | ok | 0.008/0.003 |
| petri-net | B | 1431k/29/110 | ok | 1 | 6 | 38.0 | 0.0 | 18 | 4 (68.0) | 5 | 2438k/56/120 | ok | 0.005/0.004 |
| petri-net | B | 1431k/29/110 | ok | 2 | 5 | 38.0 | 0.0 | 19 | 3 (74.0) | 6 | 1649k/71/118 | ok | 0.004/0.003 |
| petri-net | B | 1431k/29/110 | ok | 5 | 6 | 2270.0 | 0.0 | 19 | 3 (1992.0) | 6 | 2703k/166/112 | ok | 0.008/0.003 |
| state-tcp | step1 | 605k/2/48 | ok | 1 | 6 | 234.0 | 0.0 | 6 | 1 (6.0) | 0 | 519k/2/56 | ok | 0.002/0.001 |
| state-tcp | step1 | 605k/2/48 | ok | 2 | 6 | 484.0 | 0.0 | 6 | 1 (16.0) | 0 | 538k/10/50 | ok | 0.002/0.001 |
| state-tcp | step1 | 605k/2/48 | ok | 5 | 5 | 228.0 | 0.0 | 6 | 2 (228.0) | 0 | 648k/1/40 | ok | 0.002/0.001 |
| state-tcp | B | 605k/2/48 | ok | 1 | 6 | 234.0 | 0.0 | 6 | 1 (6.0) | 3 | 519k/2/56 | ok | 0.002/0.001 |
| state-tcp | B | 605k/2/48 | ok | 2 | 6 | 484.0 | 0.0 | 6 | 1 (16.0) | 6 | 538k/10/50 | ok | 0.002/0.001 |
| state-tcp | B | 605k/2/48 | ok | 5 | 4 | 228.0 | 0.0 | 6 | 0 (0.0) | 4 | 652k/1/40 | ok | 0.002/0.001 |
| er-diagram | step1 | 1647k/5/31 | ok | 1 | 0 | 0.0 | 0.0 | 25 | 2 (724.0) | 0 | 1861k/7/33 | ok | 0.003/0.002 |
| er-diagram | step1 | 1647k/5/31 | ok | 2 | 6 | 472.0 | 0.0 | 39 | 3 (900.0) | 0 | 1806k/9/35 | ok | 0.003/0.002 |
| er-diagram | step1 | 1647k/5/31 | ok | 5 | 6 | 472.0 | 0.0 | 39 | 3 (1192.0) | 0 | 1989k/9/35 | ok | 0.002/0.002 |
| er-diagram | B | 1647k/5/31 | ok | 1 | 0 | 0.0 | 0.0 | 25 | 2 (724.0) | 2 | 1861k/7/33 | ok | 0.003/0.002 |
| er-diagram | B | 1647k/5/31 | ok | 2 | 6 | 472.0 | 0.0 | 39 | 3 (900.0) | 0 | 1806k/9/35 | ok | 0.003/0.002 |
| er-diagram | B | 1647k/5/31 | ok | 5 | 6 | 472.0 | 0.0 | 39 | 3 (1192.0) | 0 | 1989k/9/35 | ok | 0.002/0.002 |
| state-order | step1 | 754k/1/20 | ok | 1 | 4 | 708.0 | 0.0 | 3 | 1 (456.0) | 0 | 1057k/5/30 | ok | 0.001/0.001 |
| state-order | step1 | 754k/1/20 | ok | 2 | 4 | 708.0 | 0.0 | 3 | 0 (0.0) | 0 | 1056k/5/30 | ok | 0.001/0.001 |
| state-order | B | 754k/1/20 | ok | 1 | 4 | 708.0 | 0.0 | 3 | 1 (456.0) | 4 | 1057k/5/30 | ok | 0.001/0.001 |
| state-order | B | 754k/1/20 | ok | 2 | 4 | 708.0 | 0.0 | 3 | 0 (0.0) | 3 | 1056k/5/30 | ok | 0.001/0.001 |
| arqlet-pipeline | step1 | 3679k/20/82 | ok | 1 | 6 | 0.0 | 704.5 | 27 | 1 (222.0) | 0 | 6002k/41/90 | ok | 0.004/0.003 |
| arqlet-pipeline | B | 3679k/20/82 | ok | 1 | 3 | 0.0 | 968.5 | 12 | 0 (0.0) | 3 | 6131k/41/90 | ok | 0.004/0.003 |
| can-bus | step1 | 1803k/0/40 | ok | 1 | 6 | 0.0 | 100.0 | 16 | 2 (589.0) | 0 | 1880k/14/56 | ok | 0.006/0.007 |
| can-bus | step1 | 1803k/0/40 | ok | 2 | 6 | 0.0 | 100.0 | 16 | 2 (595.0) | 0 | 2025k/7/46 | ok | 0.006/0.007 |
| can-bus | B | 1803k/0/40 | ok | 1 | 6 | 0.0 | 1372.0 | 16 | 3 (741.0) | 2 | 3549k/14/56 | ok | 0.006/0.007 |
| can-bus | B | 1803k/0/40 | ok | 2 | 6 | 0.0 | 1372.0 | 16 | 3 (741.0) | 2 | 3823k/7/46 | ok | 0.006/0.007 |
| vehicle-buses | step1 | 1448k/0/0 | ok | 1 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 0 | 1505k/0/0 | ok | 0.002/0.002 |
| vehicle-buses | step1 | 1448k/0/0 | ok | 2 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 0 | 1505k/0/0 | ok | 0.002/0.002 |
| vehicle-buses | step1 | 1448k/0/0 | ok | 5 | 6 | 0.0 | 30.0 | 13 | 2 (36.0) | 0 | 1274k/0/0 | ok | 0.002/0.002 |
| vehicle-buses | B | 1448k/0/0 | ok | 1 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 4 | 1505k/0/0 | ok | 0.002/0.001 |
| vehicle-buses | B | 1448k/0/0 | ok | 2 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 4 | 1505k/0/0 | ok | 0.002/0.001 |
| vehicle-buses | B | 1448k/0/0 | ok | 5 | 6 | 0.0 | 30.0 | 13 | 2 (36.0) | 4 | 1274k/0/0 | ok | 0.002/0.002 |
| vehicle-trunk | step1 | 600k/0/0 | ok | 1 | 0 | 0.0 | 0.0 | 9 | 1 (12.0) | 0 | 662k/0/0 | ok | 0.001/0.001 |
| vehicle-trunk | step1 | 600k/0/0 | ok | 2 | 0 | 0.0 | 0.0 | 9 | 1 (18.0) | 0 | 747k/0/0 | ok | 0.001/0.001 |
| vehicle-trunk | step1 | 600k/0/0 | ok | 5 | 5 | 0.0 | 18.0 | 9 | 1 (30.0) | 0 | 848k/0/0 | ok | 0.001/0.001 |
| vehicle-trunk | B | 600k/0/0 | ok | 1 | 0 | 0.0 | 0.0 | 9 | 1 (12.0) | 2 | 662k/0/0 | ok | 0.001/0.001 |
| vehicle-trunk | B | 600k/0/0 | ok | 2 | 0 | 0.0 | 0.0 | 9 | 1 (18.0) | 2 | 747k/0/0 | ok | 0.001/0.001 |
| vehicle-trunk | B | 600k/0/0 | ok | 5 | 5 | 0.0 | 18.0 | 9 | 1 (30.0) | 3 | 848k/0/0 | ok | 0.001/0.001 |
| organic-100 | step1 | 17958k/102/16 | ok | 1 | 0 | 0.0 | 0.0 | 49 | 0 (0.0) | 0 | 17999k/111/2 | ok | 2.394/4.557 |
| organic-100 | step1 | 17958k/102/16 | ok | 2 | 0 | 0.0 | 0.0 | 51 | 0 (0.0) | 0 | 18872k/116/2 | ok | 2.336/2.264 |
| organic-100 | step1 | 17958k/102/16 | ok | 5 | 0 | 0.0 | 0.0 | 52 | 0 (0.0) | 0 | 18937k/151/2 | ok | 2.339/1.22 |
| organic-100 | B | 17958k/102/16 | ok | 1 | 0 | 0.0 | 0.0 | 49 | 0 (0.0) | 0 | 17999k/111/2 | ok | 2.499/4.55 |
| organic-100 | B | 17958k/102/16 | ok | 2 | 0 | 0.0 | 0.0 | 51 | 0 (0.0) | 0 | 18872k/116/2 | ok | 2.332/2.264 |
| organic-100 | B | 17958k/102/16 | ok | 5 | 0 | 0.0 | 0.0 | 52 | 0 (0.0) | 0 | 18937k/151/2 | ok | 2.344/1.217 |

## Reading

- Members moved, goal 0: reached in 6 of 25 growths with the option and 6 of 25 without, the same ones (`er-diagram` by 1,
  `vehicle-trunk` by 1 and 2, the three growths of the organic view). The option creates no case that holds. In 16 of 25
  growths the shifts are identical with and without it.
- Why: the ranks do not move back; they move on. In `state-tcp` by 1 the block gets a rank more (the channels inside the block
  go from 6 to 7), so the later members stand one rank later (228 units), and `SYN_RCVD` changes its rank. A new member with edges
  to the old ones changes the rank assignment inside the block (`petri-net`, `state-order`, `er-diagram` the same); a lower
  bound cannot hold a rank that the topology pushes later.
- Where the option changed the result it is mostly worse: `can-bus` by 1 and 2 shifts members 1372 units across the flow (100
  without) and the area goes from 1.88M and 2.03M to 3.55M and 3.82M; `arqlet-pipeline` by 1 shifts 968 (705 without), area
  6.00M to 6.13M; `petri-net` by 5 shifts 2270 (392), area 1.59M to 2.70M; `workflow-dag` area +3 to +5 %. Better in one:
  `petri-net` by 2 (38 against 438 units, same area).
- Crossings and bends equal those of step 1 in every growth.
- Time of the growth against fresh: no difference beyond the load (the bound is one pass over the ranks).
- Bands reported: at least one line in 20 of 25 growths with the option; the report is complete (every rank that starts
  later than its bound) and never silent, but it mostly says "the topology pushed it", which is the finding.

## Recommendation

Do not build option B further, and do not keep the option. Like option C (the reserve) it holds nothing that step 1 does not
already hold: the moves along the flow come from a new rank and a new rank assignment, which neither a reserve inside the
block nor a bound on rank positions can prevent. What could hold the arrangement is a fixed rank assignment of the old members
(a new member takes a rank, and an old member whose edges need another one is reported), or to accept the shift and report
it (`moved`, as step 1 does). Step 1 stays the answer for a growing set; a fixed rank assignment is to be decided with the
owner before any build.
