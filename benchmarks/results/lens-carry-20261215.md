# Lens switch with carry by appending (#749, ADR 0049 addendum A5, provisional)

Machine: Apple M3 (arm64), macOS (Darwin 27.2); a heavily shared machine: load average 25 to 48 on 8 cores during the runs, other
builds and agents running beside it (read the times as orders of magnitude; the ratios within one run are the more telling).
Build: `cargo build --release -p arqlet-runtime --example lens_switch`, then `./target/release/examples/lens_switch <persons>
<institutions> <seed>` (seed 1, median of 5 runs of each request, requests through `dispatch`, tolerance 1 px for "kept").
Revision: the #749 branch `lens-carry-749` (working tree, before commit). Data: the generated views of the #726 step-2
measurement (`benchmarks/results/lens-switch-20261213.md`). Column "carried by" is the new `carriedBy` of the answer.

Mechanism: where the derived graph only grew by whole new top-level groups and edges, the drawing is the old one with the new
top-level boxes placed beyond the last rank and the new routes built around what stays (`arqlet_layout::append_in_place`); else
the places are held by pins as in step 2, and the answer says why (`appendDeclined`).

## 100 persons, 10 institutions

| switch | boxes before | fresh ms | carry ms | shared | kept with carry | kept by a fresh layout | carried by |
|---|---|---|---|---|---|---|---|
| containers: add the awards (filter) | 127 | 17.2 | 13.4 | 127 | 127 | 0 | append |
| containers: drop the knows edges (filter) | 127 | 4.0 | 23.7 | 127 | 0 | 0 | pins |
| containers: workplace, then award (grouping) | 127 | 34.4 | 63.8 | 110 | 1 | 0 | pins |
| lanes: add the awards (filter) | 117 | 142.4 | 200.0 | 117 | 3 | 0 | pins |
| lanes: workplace to kind (grouping) | 117 | 148.3 | 340.9 | 100 | 0 | 0 | pins |

## 300 persons, 20 institutions

| switch | boxes before | fresh ms | carry ms | shared | kept with carry | kept by a fresh layout | carried by |
|---|---|---|---|---|---|---|---|
| containers: add the awards (filter) | 376 | 81.4 | 243.6 | 376 | 20 | 0 | pins |
| containers: drop the knows edges (filter) | 376 | 15.2 | 37.9 | 376 | 0 | 0 | pins |
| containers: workplace, then award (grouping) | 376 | 80.8 | 164.7 | 320 | 1 | 0 | pins |
| lanes: add the awards (filter) | 356 | 275.8 | 640.1 | 356 | 6 | 6 | pins |
| lanes: workplace to kind (grouping) | 356 | 431.2 | 1117.5 | 300 | 0 | 0 | pins |

1000 persons, 40 institutions (one run at load 47 to 48, mislabelled in the first invocation, indicative only): add the awards
fresh 2609 ms, carry 9687 ms, kept 25 of 1247, pins; drop the knows edges fresh 278 ms, carry 1077 ms, pins.

## Findings

- Criterion 1 (an add-only switch keeps every shared box, tolerance 0): met at 100 persons (127 of 127, exact, also in the
  acceptance test `lens_carry::a_filter_that_only_adds_members_keeps_every_shared_box_exactly`), **not met at 300 and 1000**:
  the append declines (`appendDeclined`: the work budget of half the estimated layout cost, 2.0 million steps at 300; at 1000 the
  router alone took 8.4 million; and with the budget raised, 15 route pairs that the nudge could not separate at 300). The cause:
  every institution gets a new edge into the one new group, so every box of the root area gets a port again and every route
  there is built again, and the 20 to 40 new long routes run around the whole drawing on lanes of their own, where the router
  of the in-place path separates few.
- Criterion 2 (a removal keeps the boxes whose rank and order do not change): **not built**; a removal goes the pins way as in step 2.
- Criterion 3 (cost no more than a fresh request): met where the append applies (13.4 against 17.2 ms at 100 persons), **not met
  elsewhere**; and the declined append adds to the cost of the pins carry (300 persons: 243.6 ms against 81.4 ms, about 3 times,
  it was about 2 times). A cheaper decline (an estimate before the attempt) is open.
- Default answers without `start` are unchanged (the append is reached only through `start.carry`; the in-place machinery's
  other callers pass through the same code with the new parameters off).
- The routes of an appended drawing are not those of a fresh layout (the router draws the new ones and those at boxes whose ports
  changed; no share of repairs is asked of an append); the plan of the root area is dropped from the snapshot, so a later toggle
  with carry lays out in full.
