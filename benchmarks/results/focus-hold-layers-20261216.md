# Hold the layers (`focusHoldLayers`, #855 step 2, option A), measurement, 2026-12-16

Result: the option does not reach the goal and is dropped. Measured with a prototype, then removed; only this record stays.
The prototype is commit `0374d281` on branch `focus-hold-layers-855` (the next commit reverts it); the harness is the ignored
test `focus_set::hold_layers_gates` in that commit (the harness of `focus-hold-ranks-20261216.md`, with the option renamed).

## What was built

`focusHoldLayers: true` (with `focusBlock`, on a continuation): the layer (rank) of every node that stands in the same
container as in the drawing being continued is fixed, counted from the first layer that holds a node of its area (`layeredPlans`
of the earlier snapshot). It is applied inside `area_ranks`, after the ordinary assignment (cycle break, longest path, packing)
and before the pins. A new node takes the layer, among the layers that exist or one before the first or after the last, that
is not the layer of a node it links to, with the fewest links against the flow, then the least span, then the earliest; the
nodes are placed in waves from the old ones. No old layer is renumbered relative to another. A link that then runs against
the flow is turned for the layout by the existing derivation of the area's reversed links (`reversed_links` come from
`ranks[b] < ranks[a]`) and keeps its logical direction in the output (the gates check it). Two old nodes that held one layer
and are now linked cannot both keep it: the later one in id order is released. A member that ends in another layer than before
is named in the layout diagnostics (`focusHoldLayers: <id> of <area> could not keep its layer k: it stands in layer j`; a
shift of all old layers of an area together, a layer added before the first, is not a move). Without the option the output is
unchanged (the map of held layers is empty); a first drawing has no earlier drawing, so it equals step 1.

## Method

Same as `focus-hold-ranks-20261216.md` and `focus-reserve-20261216.md`: `import` at limit 100, first set the five
best-connected top-level nodes that are not bus lines, growth by 1, 2 and 5 of the next ones, `configure` with
`start: {carry: {tolerance: 0}}`. Only 10 of the 19 views have enough top-level nodes (25 growths; the other nine have none).
Each growth was run with and without the option on the same first drawing, so the first drawings (the 19-view set of the
step-1 record, in the reserve record's table: area, crossings and bends against step 1 and the unfocused view) are identical
by construction and in the numbers below. Machine: Apple M3, macOS, `--profile fast` test build, revision `5aad42dd` plus
the prototype; the machine was heavily loaded by other work (load average 26, 18, 25 at the start, above 100 while the
build ran), so the seconds are indicative only (no timing claim). Gates per drawing: 0 line-node hits, 0 sibling overlaps,
0 geometry issues, edges complete in logical direction (scene (source, target) pairs equal the unfocused view's): all 100
drawings (first and grown, with and without) pass.

Columns: members+block moved = of the first set (5) and the block, scene boxes compared before and after (goal 0); max dx,
dy = largest shift of those along each axis; others moved = other nodes whose box changed; root ranks moved = ranks of the root
area that start elsewhere than before (matched by a shared node), with the largest distance; reported = lines
`focusHoldLayers` in the diagnostics; area, crossings and bends are those after the growth; seconds are the growth by
`configure` and a fresh `import` of the grown set.

| dataset | variant | initial area/cr/bends | growth | members+block moved (of 6) | max dx | max dy | others moved | root ranks moved (by) | reported | area after/cr/bends | gates | s grown/fresh |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| workflow-dag | step1 | 23568k/1054/939 | 1 | 3 | 3744.0 | 0.0 | 63 | 1 (3558.0) | 0 | 27305k/2370/963 | ok | 0.053/0.027 |
| workflow-dag | step1 | 23568k/1054/939 | 2 | 3 | 3708.0 | 0.0 | 63 | 1 (5394.0) | 0 | 25487k/1374/784 | ok | 0.047/0.034 |
| workflow-dag | hold | 23568k/1054/939 | 1 | 4 | 18.0 | 0.0 | 63 | 1 (102.0) | 0 | 14872k/1099/887 | ok | 0.044/0.035 |
| workflow-dag | hold | 23568k/1054/939 | 2 | 4 | 150.0 | 0.0 | 63 | 1 (108.0) | 0 | 17164k/997/744 | ok | 0.055/0.037 |
| petri-net | step1 | 1431k/29/110 | 1 | 6 | 32.0 | 0.0 | 18 | 6 (62.0) | 0 | 2433k/56/120 | ok | 0.012/0.007 |
| petri-net | step1 | 1431k/29/110 | 2 | 6 | 438.0 | 0.0 | 18 | 6 (438.0) | 0 | 1650k/71/118 | ok | 0.006/0.009 |
| petri-net | step1 | 1431k/29/110 | 5 | 6 | 392.0 | 0.0 | 19 | 5 (1878.0) | 0 | 1593k/166/112 | ok | 0.015/0.005 |
| petri-net | hold | 1431k/29/110 | 1 | 6 | 32.0 | 0.0 | 18 | 6 (62.0) | 0 | 2433k/56/120 | ok | 0.008/0.008 |
| petri-net | hold | 1431k/29/110 | 2 | 6 | 216.0 | 0.0 | 19 | 6 (222.0) | 6 | 1699k/77/120 | ok | 0.007/0.005 |
| petri-net | hold | 1431k/29/110 | 5 | 6 | 426.0 | 0.0 | 19 | 5 (426.0) | 7 | 2351k/124/122 | ok | 0.011/0.008 |
| state-tcp | step1 | 606k/2/48 | 1 | 6 | 234.0 | 0.0 | 6 | 1 (6.0) | 0 | 520k/2/56 | ok | 0.003/0.002 |
| state-tcp | step1 | 606k/2/48 | 2 | 6 | 484.0 | 0.0 | 6 | 1 (16.0) | 0 | 538k/10/50 | ok | 0.004/0.003 |
| state-tcp | step1 | 606k/2/48 | 5 | 5 | 228.0 | 0.0 | 6 | 2 (228.0) | 0 | 649k/1/40 | ok | 0.004/0.002 |
| state-tcp | hold | 606k/2/48 | 1 | 4 | 52.0 | 0.0 | 6 | 0 (0.0) | 0 | 569k/3/58 | ok | 0.004/0.002 |
| state-tcp | hold | 606k/2/48 | 2 | 5 | 268.0 | 0.0 | 6 | 0 (0.0) | 0 | 649k/14/54 | ok | 0.003/0.005 |
| state-tcp | hold | 606k/2/48 | 5 | 6 | 228.0 | 0.0 | 6 | 2 (228.0) | 0 | 671k/8/48 | ok | 0.003/0.002 |
| er-diagram | step1 | 1648k/5/31 | 1 | 0 | 0.0 | 0.0 | 25 | 2 (724.0) | 0 | 1862k/7/33 | ok | 0.006/0.003 |
| er-diagram | step1 | 1648k/5/31 | 2 | 6 | 472.0 | 0.0 | 39 | 3 (900.0) | 0 | 1806k/9/35 | ok | 0.006/0.004 |
| er-diagram | step1 | 1648k/5/31 | 5 | 6 | 472.0 | 0.0 | 39 | 3 (1192.0) | 0 | 1989k/9/35 | ok | 0.004/0.003 |
| er-diagram | hold | 1648k/5/31 | 1 | 0 | 0.0 | 0.0 | 25 | 0 (0.0) | 1 | 1613k/7/35 | ok | 0.007/0.005 |
| er-diagram | hold | 1648k/5/31 | 2 | 6 | 472.0 | 0.0 | 39 | 2 (176.0) | 1 | 1555k/7/39 | ok | 0.004/0.003 |
| er-diagram | hold | 1648k/5/31 | 5 | 6 | 472.0 | 0.0 | 39 | 2 (468.0) | 1 | 1655k/4/31 | ok | 0.003/0.004 |
| state-order | step1 | 755k/1/20 | 1 | 4 | 708.0 | 0.0 | 3 | 1 (456.0) | 0 | 1058k/5/30 | ok | 0.002/0.001 |
| state-order | step1 | 755k/1/20 | 2 | 4 | 708.0 | 0.0 | 3 | 0 (0.0) | 0 | 1057k/5/30 | ok | 0.002/0.001 |
| state-order | hold | 755k/1/20 | 1 | 5 | 234.0 | 0.0 | 6 | 1 (228.0) | 0 | 879k/1/26 | ok | 0.002/0.001 |
| state-order | hold | 755k/1/20 | 2 | 5 | 240.0 | 0.0 | 6 | 0 (0.0) | 0 | 873k/2/26 | ok | 0.002/0.001 |
| arqlet-pipeline | step1 | 3679k/20/82 | 1 | 6 | 0.0 | 704.5 | 27 | 1 (222.0) | 0 | 6002k/41/90 | ok | 0.011/0.015 |
| arqlet-pipeline | hold | 3679k/20/82 | 1 | 6 | 0.0 | 258.0 | 27 | 1 (222.0) | 0 | 3560k/26/82 | ok | 0.014/0.005 |
| can-bus | step1 | 1804k/0/40 | 1 | 6 | 0.0 | 100.0 | 16 | 2 (589.0) | 0 | 1881k/14/56 | ok | 0.013/0.01 |
| can-bus | step1 | 1804k/0/40 | 2 | 6 | 0.0 | 100.0 | 16 | 2 (595.0) | 0 | 2026k/7/46 | ok | 0.013/0.015 |
| can-bus | hold | 1804k/0/40 | 1 | 0 | 0.0 | 0.0 | 4 | 1 (12.0) | 0 | 1986k/0/42 | ok | 0.006/0.016 |
| can-bus | hold | 1804k/0/40 | 2 | 0 | 0.0 | 0.0 | 4 | 1 (6.0) | 0 | 2122k/2/40 | ok | 0.008/0.012 |
| vehicle-buses | step1 | 1448k/0/0 | 1 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 0 | 1506k/0/0 | ok | 0.004/0.002 |
| vehicle-buses | step1 | 1448k/0/0 | 2 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 0 | 1506k/0/0 | ok | 0.003/0.002 |
| vehicle-buses | step1 | 1448k/0/0 | 5 | 6 | 0.0 | 30.0 | 13 | 2 (36.0) | 0 | 1275k/0/0 | ok | 0.003/0.002 |
| vehicle-buses | hold | 1448k/0/0 | 1 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 0 | 1506k/0/0 | ok | 0.003/0.003 |
| vehicle-buses | hold | 1448k/0/0 | 2 | 6 | 0.0 | 18.0 | 12 | 2 (18.0) | 0 | 1506k/0/0 | ok | 0.005/0.004 |
| vehicle-buses | hold | 1448k/0/0 | 5 | 6 | 0.0 | 30.0 | 13 | 2 (36.0) | 0 | 1275k/0/0 | ok | 0.003/0.002 |
| vehicle-trunk | step1 | 601k/0/0 | 1 | 0 | 0.0 | 0.0 | 9 | 1 (12.0) | 0 | 662k/0/0 | ok | 0.004/0.003 |
| vehicle-trunk | step1 | 601k/0/0 | 2 | 0 | 0.0 | 0.0 | 9 | 1 (18.0) | 0 | 747k/0/0 | ok | 0.004/0.003 |
| vehicle-trunk | step1 | 601k/0/0 | 5 | 5 | 0.0 | 18.0 | 9 | 1 (30.0) | 0 | 848k/0/0 | ok | 0.004/0.003 |
| vehicle-trunk | hold | 601k/0/0 | 1 | 0 | 0.0 | 0.0 | 9 | 1 (12.0) | 0 | 662k/0/0 | ok | 0.003/0.004 |
| vehicle-trunk | hold | 601k/0/0 | 2 | 0 | 0.0 | 0.0 | 9 | 1 (18.0) | 0 | 747k/0/0 | ok | 0.008/0.002 |
| vehicle-trunk | hold | 601k/0/0 | 5 | 5 | 0.0 | 18.0 | 9 | 1 (30.0) | 0 | 848k/0/0 | ok | 0.002/0.002 |
| organic-100 | step1 | 17959k/102/16 | 1 | 0 | 0.0 | 0.0 | 49 | 0 (0.0) | 0 | 18000k/111/2 | ok | 7.09/10.723 |
| organic-100 | step1 | 17959k/102/16 | 2 | 0 | 0.0 | 0.0 | 51 | 0 (0.0) | 0 | 18873k/116/2 | ok | 7.516/9.24 |
| organic-100 | step1 | 17959k/102/16 | 5 | 0 | 0.0 | 0.0 | 52 | 0 (0.0) | 0 | 18938k/151/2 | ok | 7.386/2.916 |
| organic-100 | hold | 17959k/102/16 | 1 | 0 | 0.0 | 0.0 | 49 | 0 (0.0) | 0 | 18000k/111/2 | ok | 5.813/10.041 |
| organic-100 | hold | 17959k/102/16 | 2 | 0 | 0.0 | 0.0 | 51 | 0 (0.0) | 0 | 18873k/116/2 | ok | 3.506/2.512 |
| organic-100 | hold | 17959k/102/16 | 5 | 0 | 0.0 | 0.0 | 52 | 0 (0.0) | 0 | 18938k/151/2 | ok | 2.924/1.308 |

## Reading

- Members moved, goal 0: reached in 8 of 25 growths with the option and 6 of 25 without. The two new ones are `can-bus` by 1
  and 2. The other six are those that already held (`er-diagram` by 1, `vehicle-trunk` by 1 and 2, the three growths of the
  non-single-pass `organic-100`). Not "clearly more".
- The shifts get smaller where they stay: the largest shift of a member or the block is smaller than without the option in 10
  of 25 growths and larger in 1 (`workflow-dag` 3744 and 3708 units to 18 and 150; `state-order` 708 to 234 and 240; `state-tcp`
  by 1 and 2, 234 to 52 and 484 to 268; `petri-net` by 2, 438 to 216; `arqlet-pipeline` across the flow 705 to 258). The counts
  of moved members do not show it (zero in 8, otherwise 4 to 6 of 6 moved by a few units).
- Why the rest moves: the layers hold (the report names a member in only 5 of 25 growths: `petri-net` by 2 and 5, `er-diagram`
  by 1, 2 and 5), but the distance between two held layers is the width of their channel, which follows from the tracks
  of the edges between them, and a new member adds edges and tracks (`state-tcp` by 1: no layer of the old members changed, the block is 52 units longer and
  `ESTABLISHED`, `FIN_WAIT_1`, `LISTEN`, `SYN_SENT` stand 22 to 52 units later). In 13 growths no member is reported and members still move: that is channel width and the order across the flow (which
  this option does not hold), not the layer assignment. A new member can also take an extra layer in an area (before the first or
  after the last), which moves the area's box inside its parent.
- Quality against step 1 on the same growth (area, crossings, bends): area better by more than 2 % in 8 growths, worse by more
  than 2 % in 7, within 2 % in 10; crossings fewer in 10, more in 4; bends fewer in 8, more in 7. Large gains: `workflow-dag`
  27.3M and 25.5M to 14.9M and 17.2M (crossings 2370 and 1374 to 1099 and 997), `arqlet-pipeline` 6.00M to 3.56M, `state-order` and
  `er-diagram` -13 to -17 %. Losses: `petri-net` by 5 1.59M to 2.35M (+48 %), `state-tcp` by 1 and 2 +9 % and +21 %,
  `can-bus` +5 to +6 % (but crossings and bends fall: 14 to 0 crossings, 56 to 42 bends).
- Reversed edges: no gate failed, so every link against the flow was drawn in its logical direction; the number of reversed
  links per area is in the layered plans and was not tabulated.
- Time of the growth against fresh: no difference beyond the load (the assignment is one pass over the links and the layers).

## Recommendation

Do not keep the option: it does not meet "clearly more zero-move growths without quality loss" (8 of 25 against 6 of 25, and
losses of up to +48 % area). Step 1 stays the answer for a growing set. The finding is that the layer assignment is not the
main cause once it is held: the width of the channels between held layers (tracks of the new edges) and the order across the
flow move the members. Two things follow, to be decided before any build: holding the order across the flow as well (a hint of
the old order, `orderHints` are the existing mechanism), and accepting the shift and reporting it (`moved`, as step 1 does).
Holding the channel widths cannot be done without overlap or routes through boxes, so it is not offered. The unexpected
result worth a separate look is the quality: on `workflow-dag` and `arqlet-pipeline` the continued layers give a drawing about
half the area of step 1 with fewer crossings, which suggests that step 1's carried positions cost area on those views.
