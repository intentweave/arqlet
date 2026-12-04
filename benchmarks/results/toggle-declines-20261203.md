# Decline statistics of `localToggle` (2026-12-03)

Apple M3 (8 cores), Darwin 25.0.0, rustc 1.99.0, release build, revision fcc50b6 (branch `toggle-declines`, with `local-toggle` at
3e8885e merged: the gate for new routes included). Load 5 to 8 during the run (other agents, see
`toggle-declines-20261203.jsonl.load`); every time is a single measurement, not a minimum. Rows:
`toggle-declines-20261203.jsonl` (one line per measured toggle, plus a `summary` line per view and variant). Driver
`crates/runtime/examples/toggle_declines.rs`; the commands are in the header of that file, the sweep was

    cargo build --release -p arqlet-runtime --example toggle_declines
    target/release/examples/toggle_declines NAME GRAPH.json|synthetic:N VARIANT MAX     # one line per toggle

with `MAX` 100 for the 13 datasets with containers (petri-net and state-tcp have none), 30 to 40 for layerweave-code,
synthetic-2k and synthetic-3k, 10 for synthetic-12k and 6 for the open-all variants of the big ones (a deterministic sample:
every k-th container by id). Views: the 15 fingerprint views of `fingerprints-20261202-default-0.13.0.jsonl`, and the synthetic
package > dir > file > symbol graph at 2 772 and 11 781 nodes (15 % of its edges join leaves of different packages).

**What is measured.** For each sampled container its closed ancestors are opened first (unmeasured), then it is toggled
(expand or collapse, whichever it is), then toggled back; both measured, once with `localToggle` on (a chain of local toggles)
and once with it off (the full layout of the same view). A toggle counts as *local* (diagnostic `Local toggle:`), *declined*
(`Local toggle declined: ...`, the reason is recorded) or *not attempted* (neither). Variants: `collapsed` (levelOfDetail depth 0),
`open1` (depth 1, top level open), `open-all` (depth 99); each with the suffix `-cross` the edges are not lifted
(`liftEdges: false`): edges between containers stay real edges, as in a view without a level of detail.

## Result in one paragraph

In views that lift their edges (the default of every view that starts abstract) 1 092 of 1 138 toggles are local (96.0 %). The
46 declines there: the ER diagram (rows as ports: 22 declined by the end check when opened from collapsed, 6 by "a quarter of the
routes repaired"), 14 by the gate (a new route would run through a box of its area: synthetic-3k 8, deployment-cluster 2, uml-class
2, er-diagram 2), 3 by more geometry issues than before, 1 by the generic edit check. In views with edges between containers
(`-cross`) 50 of 678 toggles are local, and all 622 toggles of a view that has such edges in the result are declined: 0 local. The
50 local ones are the views whose result has no edge across containers. A decline costs little (median 1.12x of the full layout
alone). No local result is worse than the full toggle in line-node hits or geometry issues (0 of 1 142).

## Before and after the gate (3e8885e)

The run before the gate (revision 66e77e6, same driver and sample, same sweep script) against this one:

| | before the gate | with the gate |
|---|---|---|
| local toggles in lifted views | 1 104 of 1 138 (97.0 %) | 1 092 of 1 138 (96.0 %) |
| local toggles with more line-node hits or geometry issues than the full toggle | 10 (synthetic-3k open-all 7, org-chart 3; 3 with a geometry issue) | 0 |
| toggles without any local diagnostic | 4 (deployment-cluster `ns-obs`, uml-class `cls:CustomerRepository`, `OrderRepository`, `ProductRepository`) | 0 |
| `-cross` views | 50 of 678 local | 50 of 678 local |

The 12 toggles that left the local count are the gate declining toggles that were wrong (the new route ran through a box); the 4
without a diagnostic were the generic edit check taking the complete layout silently, and now say so or are declined by the gate.

## Tables
### All measured toggles (1816)

| outcome | count | share |
|---|---|---|
| local | 1142 | 62.9 % |
| an edge between containers | 622 | 34.3 % |
| a route end is off its box's border, or does not leave it (end check) | 22 | 1.2 % |
| a new route runs through a box of its area (gate) | 14 | 0.8 % |
| more than a quarter of the routes repaired | 12 | 0.7 % |
| more geometry issues than before (gate) | 3 | 0.2 % |
| more routes through nodes than before (generic edit check, complete layout taken) | 1 | 0.1 % |

### Variant `collapsed` (440 toggles)

| outcome | count | share |
|---|---|---|
| local | 416 | 94.5 % |
| a route end is off its box's border, or does not leave it (end check) | 22 | 5.0 % |
| a new route runs through a box of its area (gate) | 2 | 0.5 % |

### Variant `open1` (440 toggles)

| outcome | count | share |
|---|---|---|
| local | 436 | 99.1 % |
| more than a quarter of the routes repaired | 3 | 0.7 % |
| more geometry issues than before (gate) | 1 | 0.2 % |

### Variant `open1-cross` (420 toggles)

| outcome | count | share |
|---|---|---|
| an edge between containers | 392 | 93.3 % |
| local | 25 | 6.0 % |
| more than a quarter of the routes repaired | 3 | 0.7 % |

### Variant `open-all` (258 toggles)

| outcome | count | share |
|---|---|---|
| local | 240 | 93.0 % |
| a new route runs through a box of its area (gate) | 12 | 4.7 % |
| more than a quarter of the routes repaired | 3 | 1.2 % |
| more geometry issues than before (gate) | 2 | 0.8 % |
| more routes through nodes than before (generic edit check, complete layout taken) | 1 | 0.4 % |

### Variant `open-all-cross` (258 toggles)

| outcome | count | share |
|---|---|---|
| an edge between containers | 230 | 89.1 % |
| local | 25 | 9.7 % |
| more than a quarter of the routes repaired | 3 | 1.2 % |

### By kind of toggle (all variants)

| kind | toggles | local | declined |
|---|---|---|---|
| expand | 908 | 573 | 335 |
| collapse | 908 | 569 | 339 |

### Per view and variant: toggles, local share, declined by reason

| view | variant | containers (sampled) | toggles | local | an edge between containers | a route end is off its box's border, or does not leave it (end check) | a new route runs through a box of its area (gate) | more than a quarter of the routes repaired | more geometry issues than before (gate) | more routes through nodes than before (generic edit check, complete layout taken) |
|---|---|---|---|---|---|---|---|---|---|---|
| cloud-architecture | collapsed | 14 (14) | 28 | 28 (100 %) |  |  |  |  |  |  |
| cloud-architecture | open1 | 14 (14) | 28 | 28 (100 %) |  |  |  |  |  |  |
| cloud-architecture | open1-cross | 14 (14) | 28 | 1 (4 %) | 27 (96 %) |  |  |  |  |  |
| cloud-architecture | open-all | 14 (14) | 28 | 28 (100 %) |  |  |  |  |  |  |
| cloud-architecture | open-all-cross | 14 (14) | 28 | 1 (4 %) | 27 (96 %) |  |  |  |  |  |
| activity-order | collapsed | 4 (4) | 8 | 8 (100 %) |  |  |  |  |  |  |
| activity-order | open1 | 4 (4) | 8 | 8 (100 %) |  |  |  |  |  |  |
| activity-order | open1-cross | 4 (4) | 8 | 0 (0 %) | 8 (100 %) |  |  |  |  |  |
| activity-order | open-all | 4 (4) | 8 | 8 (100 %) |  |  |  |  |  |  |
| activity-order | open-all-cross | 4 (4) | 8 | 0 (0 %) | 8 (100 %) |  |  |  |  |  |
| deployment-cluster | collapsed | 9 (9) | 18 | 18 (100 %) |  |  |  |  |  |  |
| deployment-cluster | open1 | 9 (9) | 18 | 18 (100 %) |  |  |  |  |  |  |
| deployment-cluster | open1-cross | 9 (9) | 18 | 1 (6 %) | 17 (94 %) |  |  |  |  |  |
| deployment-cluster | open-all | 9 (9) | 18 | 16 (89 %) |  |  | 2 (11 %) |  |  |  |
| deployment-cluster | open-all-cross | 9 (9) | 18 | 1 (6 %) | 17 (94 %) |  |  |  |  |  |
| state-order | collapsed | 1 (1) | 2 | 2 (100 %) |  |  |  |  |  |  |
| state-order | open1 | 1 (1) | 2 | 2 (100 %) |  |  |  |  |  |  |
| state-order | open1-cross | 1 (1) | 2 | 1 (50 %) | 1 (50 %) |  |  |  |  |  |
| state-order | open-all | 1 (1) | 2 | 2 (100 %) |  |  |  |  |  |  |
| state-order | open-all-cross | 1 (1) | 2 | 1 (50 %) | 1 (50 %) |  |  |  |  |  |
| workflow-dag | collapsed | 8 (8) | 16 | 16 (100 %) |  |  |  |  |  |  |
| workflow-dag | open1 | 8 (8) | 16 | 16 (100 %) |  |  |  |  |  |  |
| workflow-dag | open1-cross | 8 (8) | 16 | 0 (0 %) | 16 (100 %) |  |  |  |  |  |
| workflow-dag | open-all | 8 (8) | 16 | 16 (100 %) |  |  |  |  |  |  |
| workflow-dag | open-all-cross | 8 (8) | 16 | 0 (0 %) | 16 (100 %) |  |  |  |  |  |
| arqlet-pipeline | collapsed | 6 (6) | 12 | 12 (100 %) |  |  |  |  |  |  |
| arqlet-pipeline | open1 | 6 (6) | 12 | 12 (100 %) |  |  |  |  |  |  |
| arqlet-pipeline | open1-cross | 6 (6) | 12 | 0 (0 %) | 12 (100 %) |  |  |  |  |  |
| arqlet-pipeline | open-all | 6 (6) | 12 | 12 (100 %) |  |  |  |  |  |  |
| arqlet-pipeline | open-all-cross | 6 (6) | 12 | 0 (0 %) | 12 (100 %) |  |  |  |  |  |
| org-chart | collapsed | 33 (33) | 66 | 66 (100 %) |  |  |  |  |  |  |
| org-chart | open1 | 33 (33) | 66 | 65 (98 %) |  |  |  |  | 1 (2 %) |  |
| org-chart | open1-cross | 33 (33) | 66 | 0 (0 %) | 66 (100 %) |  |  |  |  |  |
| org-chart | open-all | 33 (33) | 66 | 64 (97 %) |  |  |  |  | 2 (3 %) |  |
| org-chart | open-all-cross | 33 (33) | 66 | 0 (0 %) | 66 (100 %) |  |  |  |  |  |
| uml-class | collapsed | 20 (20) | 40 | 40 (100 %) |  |  |  |  |  |  |
| uml-class | open1 | 20 (20) | 40 | 40 (100 %) |  |  |  |  |  |  |
| uml-class | open1-cross | 20 (20) | 40 | 0 (0 %) | 40 (100 %) |  |  |  |  |  |
| uml-class | open-all | 20 (20) | 40 | 37 (92 %) |  |  | 2 (5 %) |  |  | 1 (2 %) |
| uml-class | open-all-cross | 20 (20) | 40 | 0 (0 %) | 40 (100 %) |  |  |  |  |  |
| er-diagram | collapsed | 12 (12) | 24 | 0 (0 %) |  | 22 (92 %) | 2 (8 %) |  |  |  |
| er-diagram | open1 | 12 (12) | 24 | 21 (88 %) |  |  |  | 3 (12 %) |  |  |
| er-diagram | open1-cross | 12 (12) | 24 | 21 (88 %) |  |  |  | 3 (12 %) |  |  |
| er-diagram | open-all | 12 (12) | 24 | 21 (88 %) |  |  |  | 3 (12 %) |  |  |
| er-diagram | open-all-cross | 12 (12) | 24 | 21 (88 %) |  |  |  | 3 (12 %) |  |  |
| bpmn-pools | collapsed | 5 (5) | 10 | 10 (100 %) |  |  |  |  |  |  |
| bpmn-pools | open1 | 5 (5) | 10 | 10 (100 %) |  |  |  |  |  |  |
| bpmn-pools | open1-cross | 5 (5) | 10 | 0 (0 %) | 10 (100 %) |  |  |  |  |  |
| bpmn-pools | open-all | 5 (5) | 10 | 10 (100 %) |  |  |  |  |  |  |
| bpmn-pools | open-all-cross | 5 (5) | 10 | 0 (0 %) | 10 (100 %) |  |  |  |  |  |
| network-vlan | collapsed | 5 (5) | 10 | 10 (100 %) |  |  |  |  |  |  |
| network-vlan | open1 | 5 (5) | 10 | 10 (100 %) |  |  |  |  |  |  |
| network-vlan | open1-cross | 5 (5) | 10 | 1 (10 %) | 9 (90 %) |  |  |  |  |  |
| network-vlan | open-all | 5 (5) | 10 | 10 (100 %) |  |  |  |  |  |  |
| network-vlan | open-all-cross | 5 (5) | 10 | 1 (10 %) | 9 (90 %) |  |  |  |  |  |
| layerweave-code | collapsed | 156 (26) | 52 | 52 (100 %) |  |  |  |  |  |  |
| synthetic-2k | collapsed | 286 (29) | 58 | 58 (100 %) |  |  |  |  |  |  |
| synthetic-3k | collapsed | 372 (38) | 76 | 76 (100 %) |  |  |  |  |  |  |
| layerweave-code | open1 | 156 (26) | 52 | 52 (100 %) |  |  |  |  |  |  |
| synthetic-2k | open1 | 286 (29) | 58 | 58 (100 %) |  |  |  |  |  |  |
| synthetic-3k | open1 | 372 (38) | 76 | 76 (100 %) |  |  |  |  |  |  |
| layerweave-code | open1-cross | 156 (26) | 52 | 0 (0 %) | 52 (100 %) |  |  |  |  |  |
| synthetic-2k | open1-cross | 286 (29) | 58 | 0 (0 %) | 58 (100 %) |  |  |  |  |  |
| synthetic-3k | open1-cross | 372 (38) | 76 | 0 (0 %) | 76 (100 %) |  |  |  |  |  |
| synthetic-12k | collapsed | 1581 (10) | 20 | 20 (100 %) |  |  |  |  |  |  |
| synthetic-12k | open1 | 1581 (10) | 20 | 20 (100 %) |  |  |  |  |  |  |
| layerweave-code | open-all | 156 (6) | 12 | 12 (100 %) |  |  |  |  |  |  |
| synthetic-3k | open-all | 372 (6) | 12 | 4 (33 %) |  |  | 8 (67 %) |  |  |  |
| layerweave-code | open-all-cross | 156 (6) | 12 | 0 (0 %) | 12 (100 %) |  |  |  |  |  |
| synthetic-3k | open-all-cross | 372 (6) | 12 | 0 (0 %) | 12 (100 %) |  |  |  |  |  |

Views with no container to toggle: petri-net, state-tcp.

### Local toggles against the full toggle (1142)

| group | n | median ms local | median ms full | median factor | median crossings local/full | max | median bends local/full | max | line-node hits local / full | geometry issues local / full |
|---|---|---|---|---|---|---|---|---|---|---|
| datasets | 946 | 0.46 | 1.11 | 2.7x | 1.000 | 4.00 | 1.015 | 2.38 | 0 / 0 | 0 / 0 |
| synthetic-3k | 156 | 2.54 | 15.39 | 5.7x | 1.006 | 1.13 | 1.013 | 1.06 | 0 / 0 | 0 / 0 |
| synthetic-12k | 40 | 35.30 | 513.59 | 16.6x | 1.000 | 1.06 | 1.001 | 1.06 | 0 / 0 | 0 / 0 |

Declined toggles (674): time with the attempt over the full layout alone, median 1.11x (the cost of a decline).

### Edges across containers (share of the edges of the resulting view)

| view | variant | toggles | mean share | max share |
|---|---|---|---|---|
| cloud-architecture | open1-cross | 28 | 56.9 % | 68.0 % |
| cloud-architecture | open-all-cross | 28 | 70.2 % | 77.4 % |
| activity-order | open1-cross | 8 | 51.5 % | 56.2 % |
| activity-order | open-all-cross | 8 | 51.5 % | 56.2 % |
| deployment-cluster | open1-cross | 18 | 52.3 % | 78.6 % |
| deployment-cluster | open-all-cross | 18 | 81.2 % | 90.7 % |
| state-order | open1-cross | 2 | 3.6 % | 7.1 % |
| state-order | open-all-cross | 2 | 3.6 % | 7.1 % |
| workflow-dag | open1-cross | 16 | 100.0 % | 100.0 % |
| workflow-dag | open-all-cross | 16 | 100.0 % | 100.0 % |
| arqlet-pipeline | open1-cross | 12 | 41.8 % | 58.8 % |
| arqlet-pipeline | open-all-cross | 12 | 41.8 % | 58.8 % |
| org-chart | open1-cross | 66 | 46.6 % | 58.1 % |
| org-chart | open-all-cross | 66 | 99.3 % | 100.0 % |
| uml-class | open1-cross | 40 | 21.5 % | 35.7 % |
| uml-class | open-all-cross | 40 | 21.5 % | 35.7 % |
| er-diagram | open1-cross | 24 | 0.0 % | 0.0 % |
| er-diagram | open-all-cross | 24 | 0.0 % | 0.0 % |
| bpmn-pools | open1-cross | 10 | 46.8 % | 58.3 % |
| bpmn-pools | open-all-cross | 10 | 37.4 % | 58.3 % |
| network-vlan | open1-cross | 10 | 16.7 % | 29.6 % |
| network-vlan | open-all-cross | 10 | 38.6 % | 44.7 % |
| layerweave-code | open1-cross | 52 | 68.5 % | 69.4 % |
| synthetic-2k | open1-cross | 58 | 69.4 % | 72.2 % |
| synthetic-3k | open1-cross | 76 | 79.5 % | 80.2 % |
| layerweave-code | open-all-cross | 12 | 50.3 % | 50.5 % |
| synthetic-3k | open-all-cross | 12 | 32.0 % | 32.9 % |

### Decline texts (first example per category)

- an edge between containers: `an edge between nodes of different containers`
- other: `the new route of e44 runs through the box of ns-app`
- more than a quarter of the routes repaired: `5 of 12 routes had to be repaired`
Medians of the local toggles in lifted views, local against full, single runs: synthetic-2k 2.1 against 11.2 ms (5x),
synthetic-3k 2.5 against 15.4 ms (6x), layerweave-code 10.3 against 64.0 ms (6x), synthetic-12k 35.3 against 513.6 ms (15x; the
minimum-of-5 numbers of toggle-local-20261203.md are the speed figures).

## Findings

1. **Quality of local results: fixed by the gate.** The first run found 10 local toggles with more line-node hits than the full toggle
   and 3 with a geometry issue; `complete` now checks every new or changed route against the boxes of its area and declines on more
   geometry issues than before (see the section above). 0 remain. Crossings: the median is equal (1.000), single toggles of small
   views reach 4 against 1, synthetic-2k up to 1.65x on a single toggle.
2. **ER diagrams (rows as ports).** `er-diagram` opened from collapsed: all declined by the end check (a port on an entity row lies
   off the border of its box), and 3 toggles per variant by "a quarter of the routes repaired" (small view: 3 of 5 routes). Not built;
   needs the row ports (`node_rows`) in the changed-node set.
3. **The four toggles without a local diagnostic** were the generic edit check of `compute_counted` taking the complete layout when
   the local result ran more routes through nodes than the drawing before; the toggle now says so, and the gate declines these first.
4. **A route built from a stale channel** (fuzz finding, ADR 0035 addendum) is repaired instead of declined; the end check
   declines only when a port itself is off the border.

## Recommended order of the next exceptions

| # | exception | share of the toggles | effort | note |
|---|---|---|---|---|
| 0 | gate for line-node hits and geometry issues of built routes | done (3e8885e) | - | the 10 wrong local results are declined now |
| 1 | four toggles without a local diagnostic | done (3e8885e) | - | declined with a message |
| 2 | ER diagram rows | 2.5 % of lifted toggles, 100 % of one notation | small to medium | rows as ports in the changed-node set |
| 3 | small views: threshold of repaired routes | 0.8 % | trivial, and worth nothing: a full layout of a small view costs about 1 ms | leave |
| 4 | edges between containers | 0 % local today; 622 of 678 toggles of `-cross` views | large | see below |

Edges between containers are by far the largest remaining class, but only where the view does not lift its edges. A view that
starts abstract lifts (`liftEdges` unset means on), so a `levelOfDetail` or `communities` view never has such an edge unless the
user turns lifting off; a view without a level of detail is not attempted at all (`localToggle` needs `abstracts(options)`), and
it is exactly that view, expanded, in which edges between containers are the normal case. How often they occur in an expanded view
(share of the edges of the resulting view, `-cross` rows): 4 to 100 % per view, around half in the typical ones (cloud-architecture
57 to 70 %, org-chart 47 to 99 %, uml-class 22 %, bpmn-pools 37 to 47 %, network-vlan 17 to 39 %, layerweave-code 50 to 69 %,
synthetic 32 to 80 %; the ER diagram has none). Nearly every toggle of such a view touches a container with such an edge.

What making them local would take, with ports from the order of the abstract plan fixed at the border:

- The inner layout of the opened container has to be laid out with border nodes (an extra rank at the border for each edge that
  crosses it, `AreaPlan::borders`) whose order is given from outside, not decided inside: the order of the crossing edges on the
  container's frame in the earlier drawing (the resolved ports of the collapsed box, which follow the plan's keys,
  `layered_plan::port_keys`). `fixed_borders` exists for the hierarchical order of all plans; it would have to be fed from the
  previous snapshot for one container. Mixed flow axes (side nodes, legs, ADR 0017) would be declined.
- The ports at the frame are the earlier ports of the collapsed box (ordinal lanes, moved by the push) once the box has grown;
  the part of the route outside stays (re-attached at its end as now), the part inside is built from the container's plan
  sections (`construct_planned_subset` with `through_borders`) from the crossing point to the inner end. A port that does not keep
  its place after the growth is re-spread in the same order, never reordered.
- `complete` has to leave the "siblings only" assumption: the area of a route is the lowest common container, the shift map is
  per area, a route that crosses borders needs its points mapped by the area each lies in, and the box checks have to cover the
  subtree. The end check and the hit gate extend naturally.
- Not needed: straight lines through the border (the post-pass, optional).

Effort: several days, mainly the inner layout with a given border order and the piecewise map; the construction and port code
exist. The gain: every toggle in views without lifted edges (the non-abstract default import included, once `abstracts` no longer
gates the attempt).

## Raw data and reproduction

`toggle-declines-20261203.jsonl` (rows), `.load` (load at start and end). The sweep script is a loop over the views as written
above; the 15 views and the variants are in the per-view table. Not measured: toggles of a plain view without a level of detail
(not attempted by design; the `-cross` rows stand for their edges), `synthetic-12k` with edges not lifted or fully open (a full
layout takes minutes), threads (a toggle does not use them).
