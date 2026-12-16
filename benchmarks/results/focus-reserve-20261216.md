# Focus reserve (`focusReserve`, #855 step 2, option C), measurement, 2026-12-16

> The prototype option `focusReserve` measured here is not merged: it stays on branch `focus-reserve-855` (commit 7ece3225). Option C is dropped; option B is next (ADR 0016, step 2).

Provisional prototype, opt-in, off. Option C of the owner's list: the block reserves room for growth, so a later growth fits without
moving members along the flow. Built as the simplest form that could work: `focusReserve: N` = N member slots in the block; the
slots no member fills are edgeless placeholder nodes (kind `focus-reserve`) of a member's size (labelled like the longest member
label), which a joining member replaces. Chosen over a share or a padded box because a count maps onto "how many members may
join", needs no hook into container sizing, and the single pass sizes it like any content. Past N the block grows and the
snapshot's layout diagnostics say so (never silent); `moved` of the carry answer lists what moved.

Machine and build: Apple M3, macOS, `--profile fast` test build (optimisation of release, no LTO), revision `70c4078e` plus the
uncommitted change of this branch, machine loaded by other work (the seconds are indicative, no timing claim; the drawing
numbers do not depend on load). Harness: the ignored test `focus_set::reserve_gates`
(`cargo test --profile fast -p arqlet-runtime --test all focus_set::reserve_gates -- --ignored --nocapture`, 3 min 11 s in total).
Views: `import` at limit 100 of the 19 datasets of the step-1 record (`focus-block-20261216.md`); the first set is its set (the five
best-connected top-level nodes that are not bus lines, fewer on small views); a growth adds the next best-connected ones in that
order by 1, 2 and 5 members. Reserves: 0 (step 1), 5+2 and 5+5 slots (7 and 10; views with fewer members have the same
number of slots, so more free ones). Growth is `configure` with `start: {carry: {tolerance: 0}}` on the snapshot of the first set.
Only 10 of the 19 views have enough top-level nodes at limit 100 for a growth by 1 (9 of them by 2, 6 by 5; `org-chart`,
`uml-class`, `cloud-architecture`, `bpmn-pools`, `network-vlan`, `activity-order`, `deployment-cluster`, `vehicle-zonal`,
`synthetic-2k` have none: nested views with few top-level nodes). "Moved" compares the scene boxes (absolute) of the first set's
members and the block before and after; "other nodes moved" counts the remaining non-placeholder nodes whose box changed.

## Cost of the reserve in the first drawing

Area (units, k = thousand) / crossings / bends. Gates per drawing: 0 line-node hits, 0 sibling overlaps, 0 geometry issues, edges
complete in logical direction (the scene's (source, target) pairs equal the unfocused view's).

| dataset | members | unfocused area / cr / bends | step 1: area / cr / bends | reserve +2: area / cr / bends | reserve +5: area / cr / bends | gates (0, +2, +5) |
|---|---|---|---|---|---|---|
| org-chart | 5 | 17884k / 37 / 335 | 18594k / 37 / 335 | 18594k / 37 / 335 | 18594k / 37 / 335 | ok, ok, ok |
| workflow-dag | 5 | 11827k / 433 / 785 | 23568k / 1054 / 939 | 26353k / 974 / 925 | 24221k / 965 / 940 | ok, ok, ok |
| petri-net | 5 | 1389k / 32 / 84 | 1431k / 29 / 110 | 1908k / 32 / 108 | 1985k / 29 / 106 | ok, ok, ok |
| state-tcp | 5 | 357k / 0 / 26 | 606k / 2 / 48 | 782k / 2 / 50 | 1154k / 2 / 44 | ok, ok, ok |
| er-diagram | 5 | 1664k / 0 / 23 | 1648k / 5 / 31 | 1885k / 5 / 33 | 1998k / 5 / 29 | ok, ok, ok |
| uml-class | 3 | 3627k / 3 / 49 | 3888k / 3 / 47 | 4403k / 3 / 47 | 5176k / 3 / 47 | ok, ok, ok |
| cloud-architecture | 4 | 4308k / 22 / 108 | 4591k / 22 / 108 | 4649k / 21 / 106 | 4950k / 21 / 106 | ok, ok, ok |
| bpmn-pools | 3 | 1940k / 10 / 59 | 2133k / 10 / 59 | 2199k / 10 / 57 | 2639k / 10 / 57 | ok, ok, ok |
| network-vlan | 3 | 3043k / 23 / 106 | 3255k / 23 / 106 | 3364k / 23 / 106 | 3742k / 23 / 106 | ok, ok, ok |
| activity-order | 4 | 1935k / 69 / 79 | 2103k / 69 / 79 | 3076k / 69 / 79 | 3987k / 61 / 79 | ok, ok, ok |
| state-order | 5 | 427k / 0 / 19 | 755k / 1 / 20 | 971k / 1 / 20 | 1190k / 1 / 20 | ok, ok, ok |
| arqlet-pipeline | 5 | 3390k / 22 / 78 | 3679k / 20 / 82 | 4230k / 20 / 82 | 4721k / 29 / 79 | ok, ok, ok |
| deployment-cluster | 5 | 4711k / 95 / 227 | 5009k / 95 / 225 | 5179k / 95 / 219 | 5163k / 103 / 219 | ok, ok, ok |
| can-bus | 5 | 1207k / 0 / 32 | 1804k / 0 / 40 | 2108k / 0 / 40 | 2561k / 0 / 40 | ok, ok, ok |
| vehicle-buses | 5 | 1191k / 0 / 0 | 1448k / 0 / 0 | 1633k / 0 / 0 | 1908k / 0 / 0 | ok, ok, ok |
| vehicle-trunk | 5 | 367k / 0 / 0 | 601k / 0 / 0 | 710k / 0 / 0 | 921k / 0 / 0 | ok, ok, ok |
| vehicle-zonal | 5 | 963k / 0 / 0 | 1229k / 0 / 0 | 1450k / 0 / 0 | 1782k / 0 / 0 | ok, ok, ok |
| organic-100 | 5 | 10903k / 1 / 0 | 17959k / 102 / 16 | 6937k / 24 / 0 | 10535k / 31 / 10 | ok, ok, FAIL(h4 o56 i179 eTrue) |
| synthetic-2k | 3 | 41701k / 2107 / 1223 | 42499k / 2107 / 1223 | 44407k / 1977 / 1205 | 42499k / 2107 / 1223 | ok, ok, ok |

Reading: a reserve costs area on the single-pass views (up to +90 % over step 1: `state-tcp` 606k to 1154k, `activity-order` 2103k to 3987k) and buys nothing (below); crossings and bends move by a few
(`workflow-dag` has fewer crossings than step 1, 974 against 1054, still far above the unfocused 433). `organic-100` (not single
pass) changes drastically with placeholders (6.9M, 10.5M against 18.0M for step 1) and fails the gates with 10 slots (4 line-node
hits, 56 overlaps, 179 geometry issues): the reserve is not usable outside single pass.

## Growth

| dataset | reserve (slots) | growth by | members and block moved (of 6 at most) | max shift x | max shift y | other nodes moved | exceeded (reported) | area after (units) | gates | seconds grown / fresh |
|---|---|---|---|---|---|---|---|---|---|---|
| workflow-dag | 0 (step 1) | 1 | 3 | 3744 | 0 | 63 | False | 27304900 | ok | 0.043/0.025 |
| workflow-dag | 0 (step 1) | 2 | 3 | 3708 | 0 | 63 | False | 25486946 | ok | 0.04/0.027 |
| workflow-dag | 7 | 1 | 4 | 3798 | 0 | 61 | False | 26710746 | ok | 0.077/0.09 |
| workflow-dag | 7 | 2 | 4 | 3642 | 0 | 61 | False | 25229834 | ok | 0.08/0.045 |
| workflow-dag | 10 | 1 | 4 | 3696 | 0 | 61 | False | 23885239 | ok | 0.09/0.086 |
| workflow-dag | 10 | 2 | 4 | 3696 | 0 | 61 | False | 29801777 | ok | 0.077/0.041 |
| petri-net | 0 (step 1) | 1 | 6 | 32 | 0 | 18 | False | 2432694 | ok | 0.006/0.005 |
| petri-net | 0 (step 1) | 2 | 6 | 438 | 0 | 18 | False | 1649928 | ok | 0.01/0.013 |
| petri-net | 0 (step 1) | 5 | 6 | 392 | 0 | 19 | False | 1592886 | ok | 0.021/0.008 |
| petri-net | 7 | 1 | 6 | 46 | 0 | 19 | False | 2493954 | ok | 0.006/0.005 |
| petri-net | 7 | 2 | 6 | 432 | 0 | 19 | False | 2035376 | ok | 0.017/0.006 |
| petri-net | 7 | 5 | 6 | 448 | 0 | 18 | True | 2125305 | ok | 0.01/0.004 |
| petri-net | 10 | 1 | 6 | 26 | 0 | 18 | False | 2683044 | ok | 0.007/0.005 |
| petri-net | 10 | 2 | 6 | 432 | 0 | 18 | False | 1594498 | ok | 0.006/0.008 |
| petri-net | 10 | 5 | 6 | 378 | 0 | 19 | False | 1549710 | ok | 0.012/0.012 |
| state-tcp | 0 (step 1) | 1 | 6 | 234 | 0 | 6 | False | 519840 | ok | 0.002/0.002 |
| state-tcp | 0 (step 1) | 2 | 6 | 484 | 0 | 6 | False | 538203 | ok | 0.002/0.008 |
| state-tcp | 0 (step 1) | 5 | 5 | 228 | 0 | 6 | False | 648585 | ok | 0.005/0.003 |
| state-tcp | 7 | 1 | 6 | 290 | 0 | 6 | False | 668340 | ok | 0.003/0.002 |
| state-tcp | 7 | 2 | 6 | 508 | 0 | 6 | False | 645135 | ok | 0.002/0.002 |
| state-tcp | 7 | 5 | 6 | 228 | 0 | 6 | True | 693225 | ok | 0.002/0.001 |
| state-tcp | 10 | 1 | 5 | 292 | 0 | 6 | False | 1021926 | ok | 0.004/0.002 |
| state-tcp | 10 | 2 | 4 | 520 | 0 | 6 | False | 1095090 | ok | 0.004/0.009 |
| state-tcp | 10 | 5 | 6 | 228 | 0 | 6 | False | 963480 | ok | 0.003/0.002 |
| er-diagram | 0 (step 1) | 1 | 0 | 0 | 0 | 25 | False | 1861704 | ok | 0.003/0.005 |
| er-diagram | 0 (step 1) | 2 | 6 | 472 | 0 | 39 | False | 1806444 | ok | 0.015/0.003 |
| er-diagram | 0 (step 1) | 5 | 6 | 472 | 0 | 39 | False | 1989456 | ok | 0.003/0.002 |
| er-diagram | 7 | 1 | 0 | 0 | 0 | 25 | False | 1977372 | ok | 0.01/0.003 |
| er-diagram | 7 | 2 | 6 | 472 | 0 | 39 | False | 1806444 | ok | 0.004/0.002 |
| er-diagram | 7 | 5 | 6 | 472 | 0 | 39 | True | 1989456 | ok | 0.003/0.002 |
| er-diagram | 10 | 1 | 0 | 0 | 0 | 25 | False | 2248308 | ok | 0.005/0.003 |
| er-diagram | 10 | 2 | 6 | 0 | 456 | 39 | False | 2091375 | ok | 0.003/0.006 |
| er-diagram | 10 | 5 | 6 | 0 | 456 | 39 | False | 2027520 | ok | 0.016/0.003 |
| state-order | 0 (step 1) | 1 | 4 | 708 | 0 | 3 | False | 1057995 | ok | 0.003/0.002 |
| state-order | 0 (step 1) | 2 | 4 | 708 | 0 | 3 | False | 1056848 | ok | 0.002/0.001 |
| state-order | 7 | 1 | 4 | 702 | 0 | 3 | False | 1286140 | ok | 0.005/0.003 |
| state-order | 7 | 2 | 4 | 702 | 0 | 3 | False | 1288940 | ok | 0.004/0.003 |
| state-order | 10 | 1 | 4 | 696 | 0 | 3 | False | 1416976 | ok | 0.003/0.012 |
| state-order | 10 | 2 | 4 | 696 | 0 | 3 | False | 1420080 | ok | 0.003/0.001 |
| arqlet-pipeline | 0 (step 1) | 1 | 6 | 0 | 704 | 27 | False | 6002424 | ok | 0.006/0.005 |
| arqlet-pipeline | 7 | 1 | 6 | 0 | 704 | 27 | False | 6002424 | ok | 0.014/0.008 |
| arqlet-pipeline | 10 | 1 | 6 | 0 | 672 | 27 | False | 5188400 | ok | 0.02/0.011 |
| can-bus | 0 (step 1) | 1 | 6 | 0 | 100 | 16 | False | 1880580 | ok | 0.012/0.016 |
| can-bus | 0 (step 1) | 2 | 6 | 0 | 100 | 16 | False | 2025624 | ok | 0.008/0.009 |
| can-bus | 7 | 1 | 6 | 0 | 94 | 16 | False | 2155257 | ok | 0.009/0.023 |
| can-bus | 7 | 2 | 6 | 0 | 106 | 16 | False | 2338210 | ok | 0.027/0.018 |
| can-bus | 10 | 1 | 6 | 0 | 94 | 16 | False | 2586717 | ok | 0.012/0.037 |
| can-bus | 10 | 2 | 6 | 0 | 94 | 16 | False | 2730537 | ok | 0.009/0.008 |
| vehicle-buses | 0 (step 1) | 1 | 6 | 0 | 18 | 12 | False | 1505880 | ok | 0.002/0.002 |
| vehicle-buses | 0 (step 1) | 2 | 6 | 0 | 18 | 12 | False | 1505880 | ok | 0.003/0.002 |
| vehicle-buses | 0 (step 1) | 5 | 6 | 0 | 30 | 13 | False | 1274592 | ok | 0.002/0.012 |
| vehicle-buses | 7 | 1 | 6 | 0 | 10 | 12 | False | 1668744 | ok | 0.006/0.004 |
| vehicle-buses | 7 | 2 | 5 | 0 | 12 | 10 | False | 1581312 | ok | 0.005/0.008 |
| vehicle-buses | 7 | 5 | 6 | 0 | 18 | 13 | True | 1233696 | ok | 0.003/0.002 |
| vehicle-buses | 10 | 1 | 6 | 0 | 10 | 12 | False | 1950102 | ok | 0.005/0.003 |
| vehicle-buses | 10 | 2 | 6 | 0 | 12 | 12 | False | 1863888 | ok | 0.003/0.002 |
| vehicle-buses | 10 | 5 | 6 | 0 | 36 | 13 | False | 1371420 | ok | 0.007/0.004 |
| vehicle-trunk | 0 (step 1) | 1 | 0 | 0 | 0 | 9 | False | 662160 | ok | 0.002/0.001 |
| vehicle-trunk | 0 (step 1) | 2 | 0 | 0 | 0 | 9 | False | 747168 | ok | 0.002/0.003 |
| vehicle-trunk | 0 (step 1) | 5 | 5 | 0 | 18 | 9 | False | 848232 | ok | 0.004/0.006 |
| vehicle-trunk | 7 | 1 | 0 | 0 | 0 | 9 | False | 807408 | ok | 0.003/0.002 |
| vehicle-trunk | 7 | 2 | 5 | 0 | 6 | 9 | False | 821016 | ok | 0.002/0.001 |
| vehicle-trunk | 7 | 5 | 5 | 0 | 6 | 9 | True | 821016 | ok | 0.002/0.005 |
| vehicle-trunk | 10 | 1 | 0 | 0 | 0 | 9 | False | 1025280 | ok | 0.009/0.002 |
| vehicle-trunk | 10 | 2 | 0 | 0 | 0 | 9 | False | 1025280 | ok | 0.002/0.002 |
| vehicle-trunk | 10 | 5 | 5 | 0 | 6 | 9 | False | 821016 | ok | 0.002/0.002 |
| organic-100 | 0 (step 1) | 1 | 0 | 0 | 0 | 49 | False | 17999675 | ok | 3.3/9.461 |
| organic-100 | 0 (step 1) | 2 | 0 | 0 | 0 | 51 | False | 18872659 | ok | 3.84/4.951 |
| organic-100 | 0 (step 1) | 5 | 0 | 0 | 0 | 52 | False | 18937533 | ok | 5.277/2.679 |
| organic-100 | 7 | 1 | 0 | 0 | 0 | 57 | False | 13202957 | FAIL | 5.952/13.264 |
| organic-100 | 7 | 2 | 0 | 0 | 0 | 54 | False | 14513546 | ok | 12.68/11.887 |
| organic-100 | 7 | 5 | 0 | 0 | 0 | 52 | True | 14941816 | ok | 9.85/1.982 |
| organic-100 | 10 | 1 | 0 | 0 | 0 | 86 | False | 16199232 | FAIL | 8.329/20.048 |
| organic-100 | 10 | 2 | 0 | 0 | 0 | 86 | False | 15868640 | FAIL | 13.706/20.599 |
| organic-100 | 10 | 5 | 0 | 0 | 0 | 86 | False | 14639878 | FAIL | 10.655/3.681 |

## Reading

- Goal "exactly 0 moves along and across": reached in 17 of 75 growths (6 of 25 with no reserve, 5 of 25 with 7 slots, 6 of 25
  with 10). They are the views where step 1 already held (`vehicle-trunk` by 1 and 2, `er-diagram` by 1, the organic view) and
  none is a case the reserve created. The reserve does not hold members: the moves that remain (up to 3744 units on
  `workflow-dag`, 400 to 700 on `petri-net`, `state-tcp`, `er-diagram`, `state-order`, `arqlet-pipeline`) come with and without it.
- On `petri-net`, growth by 1, the shift of the members along the flow fell from 12 units (step 1) to 2 (10 slots), the only
  case read in detail (`RESERVE_DEBUG=1`): the residue is the new member leaving its place outside the block, which changes
  the bands before the block. The shifts come from the ranks and channels outside the block (the member that joins comes from
  elsewhere and its edges change the channels), which room inside the block does not touch. The placeholders themselves
  also move inside the block (`petri-net`, 4 of 4 shifted).
- Reserve exceeded: 6 of the 6 growths by 5 on 7 slots (`petri-net`, `state-tcp`, `er-diagram`, `vehicle-buses`, `vehicle-trunk`,
  `organic-100`), all reported in the snapshot's layout diagnostics and listed in `moved`; none was silent. The block then grows
  like step 1.
- Area after the growth is mostly higher with a reserve than without (`state-tcp` growth by 1: 0.52M without, 0.67M with 7 and
  1.02M with 10 slots); the exceptions are `workflow-dag` and the bus views at growth by 5.
- Time: the growth request took a median of 1.5 times the fresh request of the same set (range 0.17 to 5.3), on a loaded machine
  and with the first run included; it is a full layout plus the carry report, so no growth is cheaper than a fresh one.
  No timing claim is made.
- Gates: 0 line-node hits, 0 overlaps, 0 geometry issues and complete edges in every growth except `organic-100` with reserves
  (the first growth on 7 slots, all on 10).

## Option B, compared (not built)

Option B takes the previous run's rank bands as lower bounds before placement (never a move of placed boxes): it fixes the
quantity that actually moves the members, the offsets along the flow, for the whole root area and not only inside the block, so a
member joining from outside no longer lets the bands before the block change, and it needs no placeholder, so it costs no area for
slots nobody fills (the cost is the slack the bands keep when a rank shrinks, which the 0.19 plan must bound). Its risks are the
ones the measurement shows for C: new members with edges change the channels (a lower bound on a channel's width holds only
while the demand stays below it), and the pins of the block remain the hold across the flow. C is inferior on the evidence: it
reserves the wrong space.

## Default path

The 13 views at limit 100, threads 1 and 4, `target/release/bench` (`--features benchmark-timings`, reps 1) against
`fingerprints-20261216-default-0.18.0.jsonl` with `benchmarks/fingerprint_compare.py`: 13 of 13 identical (`layerweave-code` and
`synthetic-2k` of the file were not run). `focusBlock` without `focusReserve`: the existing tests of `focus_set` pass unchanged;
a reserve that the members fill (`focusReserve` 3 with 3 members) gives the boxes and routes of step 1
(`a_reserve_keeps_the_block_while_it_lasts_and_says_so_when_it_is_exceeded`).
