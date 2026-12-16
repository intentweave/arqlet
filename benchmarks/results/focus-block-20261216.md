# Focus block (`focusBlock`, #855, ADR 0016 amendment), quality gates, 2026-12-16

Provisional, opt-in. The set as one container of the root area, laid out by single pass with the others, against the
unfocused view and against the focus path of #843 (pins written over the layout).

Machine and build: Apple M3, macOS, `--profile fast` test build (optimisation of release, no LTO), revision `d6d54cb3` plus
the uncommitted change of this branch, machine loaded by other builds (no timing is claimed; the numbers are drawing metrics,
which do not depend on load). Harness: the ignored test `focus_set::gates`
(`cargo test --profile fast -p arqlet-runtime --test all focus_set::gates -- --ignored --nocapture`, one process per dataset,
120 s limit each, `GATE_DATASETS`, `GATE_SKIP=focusPath`). Views: `import` at limit 100 of the datasets in
`benchmarks/datasets`. Set: the five best-connected top-level nodes that are not bus lines (degree lifted to the top level;
bus taps count as links), fewer than five when the view has fewer; a view with fewer than three is skipped. "Not computed" for the
focus path: it ran longer than 120 s (a repair search of the earlier pipeline on a nested view; not investigated).
"Non-members in the set's area" counts nodes that are neither members nor below one and overlap the bounding rectangle of the
members (the block's box for `focusBlock`, which is the same area). "Tap hits": (tap, leaf node) pairs with a segment through
the box shrunk by half a unit.

Gates of the plan: valid geometry (geometry issues, sibling overlaps), complete edges in logical direction (`ends` of the
scene equal to the unfocused view's, as (source, target) pairs; asserted in the tests), 0 line-node hits, 0 non-members in the
area, crossings and bends against both.

| dataset | members | drawing | single pass | line-node hits | tap hits (taps) | crossings | bends | area (k) | non-members in the set's area | geometry issues | sibling overlaps |
|---|---|---|---|---|---|---|---|---|---|---|---|
| org-chart | 5 | unfocused | yes | 0 | - | 37 | 335 | 17884 | 0 | 0 | 0 |
| org-chart | 5 | focus path (#843) | no | 278 | - | 311 | 190 | 3230 | 0 | 566 | 6 |
| org-chart | 5 | `focusBlock` | yes | 0 | - | 37 | 335 | 18594 | 0 | 0 | 0 |
| workflow-dag | 5 | unfocused | yes | 0 | - | 433 | 785 | 11827 | 9 | 0 | 0 |
| workflow-dag | 5 | focus path (#843) | no | 1 | - | 1347 | 549 | 7894 | 0 | 64 | 4 |
| workflow-dag | 5 | `focusBlock` | yes | 0 | - | 1054 | 939 | 23568 | 0 | 0 | 0 |
| petri-net | 5 | unfocused | yes | 0 | - | 32 | 84 | 1389 | 8 | 0 | 0 |
| petri-net | 5 | focus path (#843) | no | 0 | - | 116 | 145 | 700 | 1 | 0 | 0 |
| petri-net | 5 | `focusBlock` | yes | 0 | - | 29 | 110 | 1431 | 0 | 0 | 0 |
| state-tcp | 5 | unfocused | yes | 0 | - | 0 | 26 | 357 | 2 | 0 | 0 |
| state-tcp | 5 | focus path (#843) | no | 0 | - | 3 | 62 | 436 | 1 | 0 | 0 |
| state-tcp | 5 | `focusBlock` | yes | 0 | - | 2 | 48 | 606 | 0 | 0 | 0 |
| er-diagram | 5 | unfocused | yes | 0 | - | 0 | 23 | 1664 | 17 | 0 | 0 |
| er-diagram | 5 | focus path (#843) | no | 11 | - | 1 | 33 | 2962 | 0 | 61 | 10 |
| er-diagram | 5 | `focusBlock` | yes | 0 | - | 5 | 31 | 1648 | 0 | 0 | 0 |
| uml-class | 3 | unfocused | yes | 0 | - | 3 | 49 | 3627 | 0 | 0 | 0 |
| uml-class | 3 | focus path (#843) | no | 10 | - | 7 | 49 | 1418 | 0 | 104 | 3 |
| uml-class | 3 | `focusBlock` | yes | 0 | - | 3 | 47 | 3888 | 0 | 0 | 0 |
| activity-order | 4 | unfocused | yes | 0 | - | 69 | 79 | 1935 | 0 | 0 | 0 |
| activity-order | 4 | focus path (#843) | no | 30 | - | 31 | 81 | 668 | 0 | 50 | 5 |
| activity-order | 4 | `focusBlock` | yes | 0 | - | 69 | 79 | 2103 | 0 | 0 | 0 |
| cloud-architecture | 4 | unfocused | yes | 0 | - | 22 | 108 | 4308 | 0 | 0 | 0 |
| cloud-architecture | 4 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| cloud-architecture | 4 | `focusBlock` | yes | 0 | - | 22 | 108 | 4591 | 0 | 0 | 0 |
| bpmn-pools | 3 | unfocused | yes | 0 | - | 10 | 59 | 1940 | 0 | 0 | 0 |
| bpmn-pools | 3 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| bpmn-pools | 3 | `focusBlock` | yes | 0 | - | 10 | 59 | 2133 | 0 | 0 | 0 |
| network-vlan | 3 | unfocused | yes | 0 | - | 23 | 106 | 3043 | 0 | 0 | 0 |
| network-vlan | 3 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| network-vlan | 3 | `focusBlock` | yes | 0 | - | 23 | 106 | 3255 | 0 | 0 | 0 |
| state-order | 5 | unfocused | yes | 0 | - | 0 | 19 | 427 | 2 | 0 | 0 |
| state-order | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| state-order | 5 | `focusBlock` | yes | 0 | - | 1 | 20 | 755 | 0 | 0 | 0 |
| arqlet-pipeline | 5 | unfocused | yes | 0 | - | 22 | 78 | 3390 | 2 | 0 | 0 |
| arqlet-pipeline | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| arqlet-pipeline | 5 | `focusBlock` | yes | 0 | - | 20 | 82 | 3679 | 0 | 0 | 0 |
| deployment-cluster | 5 | unfocused | yes | 0 | - | 95 | 227 | 4711 | 0 | 0 | 0 |
| deployment-cluster | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| deployment-cluster | 5 | `focusBlock` | yes | 0 | - | 95 | 225 | 5009 | 0 | 0 | 0 |
| can-bus | 5 | unfocused | no | 0 | 0 (0) | 0 | 32 | 1207 | 1 | 0 | 0 |
| can-bus | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| can-bus | 5 | `focusBlock` | no | 0 | 0 (0) | 0 | 40 | 1804 | 0 | 0 | 0 |
| organic-100 | 5 | unfocused | no | 0 | - | 1 | 0 | 10903 | 32 | 0 | 0 |
| organic-100 | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| organic-100 | 5 | `focusBlock` | no | 0 | - | 102 | 16 | 17959 | 0 | 0 | 0 |
| synthetic-2k | 3 | unfocused | yes | 0 | - | 2107 | 1223 | 41701 | 0 | 0 | 0 |
| synthetic-2k | 3 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| synthetic-2k | 3 | `focusBlock` | yes | 0 | - | 2107 | 1223 | 42499 | 0 | 0 | 0 |
| vehicle-buses | 5 | unfocused | yes | 0 | 0 (21) | 0 | 0 | 1191 | 6 | 0 | 0 |
| vehicle-buses | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| vehicle-buses | 5 | `focusBlock` | yes | 0 | 0 (21) | 0 | 0 | 1448 | 0 | 0 | 0 |
| vehicle-trunk | 5 | unfocused | yes | 0 | 0 (16) | 0 | 0 | 367 | 2 | 0 | 0 |
| vehicle-trunk | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| vehicle-trunk | 5 | `focusBlock` | yes | 0 | 0 (16) | 0 | 0 | 601 | 0 | 0 | 0 |
| vehicle-zonal | 5 | unfocused | yes | 0 | 0 (18) | 0 | 0 | 963 | 0 | 0 | 0 |
| vehicle-zonal | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| vehicle-zonal | 5 | `focusBlock` | yes | 0 | 0 (18) | 0 | 0 | 1229 | 0 | 0 | 0 |
| vehicle-buses-organic | 5 | unfocused | no | 0 | 0 (21) | 0 | 0 | 674 | 9 | 0 | 0 |
| vehicle-buses-organic | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| vehicle-buses-organic | 5 | `focusBlock` | no | 0 | 1 (21) | 0 | 0 | 806 | 0 | 0 | 0 |
| vehicle-metro | 5 | unfocused | no | 0 | 0 (0) | 0 | 0 | 4435 | 5 | 0 | 0 |
| vehicle-metro | 5 | focus path (#843) | not computed (no answer in 120 s) | | | | | | | | |
| vehicle-metro | 5 | `focusBlock` | no | 0 | 0 (0) | 10 | 13 | 22365 | 0 | 0 | 0 |

## Reading

- Every `focusBlock` row has 0 line-node hits, 0 geometry issues, 0 sibling overlaps and 0 non-members in the set's area, on
  single-pass views (all but `can-bus`, `organic-100`, `vehicle-metro`, `vehicle-buses-organic`, which the unfocused view
  draws on another pipeline too). The focus path of #843 has hits and overlaps on the nested views (`org-chart` 278 hits,
  566 geometry issues; `er-diagram` 11 and 61; `uml-class` 10 and 104; `workflow-dag` 1 and 64) and leaves the single pass.
- Against the unfocused view the block costs area on every view (+4 % on `org-chart`, `petri-net`, `synthetic-2k` to +77 % on
  `state-order`, +99 % on `workflow-dag`) and, on views with crossings of their own, changes crossings and bends:
  `workflow-dag` has 1054 crossings against 433 and 939 bends against 785; `petri-net` 29 against 32 crossings and 110 against 84
  bends. Everything else is equal or within a few bends. The focus path has fewer bends on `org-chart`, `workflow-dag` but
  with 278 and 1 line-node hits, overlaps and issues, so it is no gate-passing alternative.
- Bus lines on single pass (`vehicle-buses`, `vehicle-trunk`, `vehicle-zonal`): the same number of taps as the unfocused view
  (21, 16, 18) and 0 tap hits. `vehicle-buses-organic` (not single pass) has 1 tap hit through a node with the block against 0
  unfocused: the organic case is #398 (not built). `can-bus` has no drawn bus-line taps (it falls back from single pass).
- The block is wide on organic views (`organic-100` 10.9 M against 18.0 M area units, `vehicle-metro` 4.4 M against 22.4 M):
  the non-single-pass strategies lay the container out as a region; #398 is the work that plans that space.

## Growth

`focus_set::growing_the_block_keeps_the_places_of_its_members`: the members keep their places across the flow exactly and
their sizes; along the flow the members can move (the rank bands are the single pass's), reported in `moved` of the
`start: {carry}` answer. Example (`graph()` of the test, set of 6 plus 3, lr): block x from 660 to 678, `n3` 720 to 738, `n4` by
78. Tolerance 0 stays with the focus path of #843.

## Default path

The 13 views at limit 100, threads 1 and 4, `target/release/bench` (`--features benchmark-timings`), against
`fingerprints-20261216-default-0.18.0.jsonl` with `benchmarks/fingerprint_compare.py`: 13 of 13 identical (the two views of the
file that are not among the 13, `layerweave-code` and `synthetic-2k`, were not run).
