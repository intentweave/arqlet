# Port bundles: a guard so that no view is drawn worse (#1026)

Follow-up of `port-bundles-1018-20261220.md`. Geometry measurement: `node benchmarks/eval/nets.mjs --arms off,sourcePort,targetPort,ports [--set reference]`
(`LAYOUT_COMMAND=target/fast/layout-command`, `fast` profile; the layout is deterministic). Apple M3 (8 cores), macOS, rustc 1.99.0,
no seed, default options except `trunks`; base `origin/main` (`7bbfd7ee`) plus the change of #1026. Single runs on a machine under
heavy, varying load (load average 30 to 300): no timing claim is made from this file.

## Causes

- **Lane read from a route with a redundant point** (nested-tree-radial, `sourcePort` and `ports`, +23 bends). The bus pass reads
  the lane of a member from the third point of its route, and the corner from the second. Routes there hold a point in the middle
  of a straight run, so the lane was read from the wrong point and the shared way was drawn as a diagonal that the bend count
  charged: 23 nets, one extra bend each. Not the net choice, the ride or the side order. Fix: the paths are tidied first.
- **The shared way itself** (the other views: `targetPort` +2 bends on uml-class, +crossings on petri-net, cloud-architecture,
  state-tcp; `sourcePort` +crossings on layerweave-code, network-vlan, org-chart, petri-net, state-tcp, workflow-dag +1 bend).
  Merging members onto one port moves their ends and lanes; for these nets the new way adds a bend, or crosses an edge outside the
  net that the members' own routes did not. Not diagnosed per net beyond that: the guard decides per net by the measured result,
  with and without the rides, and the cases are all drawn no worse (the guard's second form, without rides, was not counted
  separately).

## Fix

In `crates/layout/src/bus.rs`, for every net the option infers (ids `net:` and `netin:`; explicit buses are untouched), after the
shared ways and the rides are drawn, the members' routes are measured before and after against the edges outside the net (bends
by tidied points, crossings by the routes). The net is kept with the rides if neither rises, else without them if neither
rises, else not drawn (`Bus <id>: drawn apart (the shared way would add a bend or a crossing)`). The decision is local to one net
and costs one pass of the members' routes against the routes whose box touches them. The members' crossings with each other are
not counted: the metrics let the edges of one net share lines. Default output unchanged.

## Verdict per arm

On both sets, in every arm, no view has more bends or more crossings than with the option off, 0 line-node hits, every edge in
its logical direction (same edge list as off), no geometry issue (checked per view from the result JSON).

| arm | frozen: crossings | frozen: bends | frozen: ink | frozen: sum of routes | reference: crossings | reference: bends | reference: ink | reference: sum of routes | verdict |
|---|---|---|---|---|---|---|---|---|---|
| off | 2299 | 2787 | 1170543 | 1170909 | 335 | 1239 | 657083 | 657083 | |
| sourcePort | 2143 | 2731 | 1131198 | 1169882 | 320 | 1239 | 647957 | 657983 | meets "no worse" on every view |
| targetPort | 2039 | 2761 | 1123209 | 1171915 | 289 | 1239 | 622273 | 671903 | meets "no worse" on every view |
| ports | 1941 | 2711 | 1104338 | 1171801 | 275 | 1239 | 627114 | 668597 | meets "no worse" on every view |

Against the 1018 results: `targetPort` crossings 2133 to 2039 (frozen) and 314 to 289 (reference), bends 2729 to 2761 on the frozen
inputs (the 1018 file's synthetic-2k, 485, is now 519 because nets that added crossings are drawn apart; every view is still at or
below off), `ports` 2061 to 1941 crossings. The guard costs part of the earlier gain on views where a net had added a crossing
(synthetic-2k, petri-net, cloud-architecture), and `apart` rises accordingly. The sum of routes of `targetPort` on the reference
set is +2.1 % (layerweave-code, unchanged from 1018). Time: not measured cleanly; the machine was loaded, the import times in the
result JSON of one run per arm are within the noise (frozen sum 343 to 363 ms per arm, off 942 ms including a cold first call).

## Gates

- Acceptance through `dispatch`: `crates/runtime/tests/port_bundles.rs`
  (`no_arm_draws_a_frozen_view_with_more_bends_or_crossings_than_off`, `..._reference_view_...`; the frozen test skips
  synthetic-2k, layerweave-code and workflow-dag for the debug build, they are in the tables here). Written first; they failed
  before the change on network-vlan, state-tcp, org-chart, uml-class (frozen) and petri-net, cloud-architecture (reference).
- The 15 default fingerprints against `fingerprints-20261218-default-0.19.0.jsonl` (`fast` build of `bench`, threads 1,4):
  14 identical; layerweave-code "input changed" (the drifted local input, as before). The default never reaches the net code.
- Two tests of `nets.rs` (sourcePort) expected a net that the guard now draws apart; they accept that and count that enough views
  keep their nets.

## The ten frozen inputs (`benchmarks/inputs`, their `viewLimit` where in the manifest, else 150)

| input | `trunks` | crossings | hits | bends | ink | sum of routes | shared segments | apart |
|---|---|---|---|---|---|---|---|---|
| bpmn-pools | off | 12 | 0 | 59 | 14449 | 14449 | 0 | 0 |
| bpmn-pools | sourcePort | 12 | 0 | 59 | 14419 | 14455 | 1 | 3 |
| bpmn-pools | targetPort | 11 | 0 | 59 | 13927 | 14455 | 1 | 3 |
| bpmn-pools | ports | 11 | 0 | 59 | 13897 | 14461 | 2 | 6 |
| layerweave-code | off | 679 | 0 | 751 | 489992 | 489992 | 0 | 0 |
| layerweave-code | sourcePort | 663 | 0 | 751 | 474158 | 490910 | 83 | 22 |
| layerweave-code | targetPort | 590 | 0 | 751 | 475438 | 490736 | 48 | 51 |
| layerweave-code | ports | 583 | 0 | 751 | 465610 | 491651 | 93 | 167 |
| nested-tree-radial | off | 0 | 0 | 112 | 21051 | 21051 | 0 | 0 |
| nested-tree-radial | sourcePort | 0 | 0 | 112 | 22015 | 22751 | 23 | 8 |
| nested-tree-radial | targetPort | 0 | 0 | 112 | 21051 | 21051 | 0 | 0 |
| nested-tree-radial | ports | 0 | 0 | 112 | 22015 | 22751 | 23 | 8 |
| network-vlan | off | 43 | 0 | 106 | 31751 | 31751 | 0 | 0 |
| network-vlan | sourcePort | 43 | 0 | 106 | 29689 | 32003 | 20 | 3 |
| network-vlan | targetPort | 24 | 0 | 106 | 25261 | 31757 | 12 | 2 |
| network-vlan | ports | 24 | 0 | 106 | 25750 | 32577 | 25 | 17 |
| org-chart | off | 48 | 0 | 335 | 88170 | 88170 | 0 | 0 |
| org-chart | sourcePort | 47 | 0 | 335 | 87714 | 88178 | 5 | 8 |
| org-chart | targetPort | 38 | 0 | 335 | 79616 | 90110 | 44 | 12 |
| org-chart | ports | 37 | 0 | 335 | 79691 | 90082 | 45 | 29 |
| state-order | off | 0 | 0 | 19 | 2374 | 2374 | 0 | 0 |
| state-order | sourcePort | 0 | 0 | 19 | 2210 | 2305 | 3 | 0 |
| state-order | targetPort | 0 | 0 | 19 | 2297 | 2392 | 3 | 0 |
| state-order | ports | 0 | 0 | 19 | 2168 | 2317 | 5 | 1 |
| state-tcp | off | 0 | 0 | 26 | 5286 | 5286 | 0 | 0 |
| state-tcp | sourcePort | 0 | 0 | 26 | 5226 | 5316 | 5 | 1 |
| state-tcp | targetPort | 0 | 0 | 26 | 5226 | 5316 | 5 | 1 |
| state-tcp | ports | 0 | 0 | 26 | 5214 | 5322 | 6 | 13 |
| synthetic-2k | off | 958 | 0 | 545 | 198142 | 198490 | 0 | 0 |
| synthetic-2k | sourcePort | 880 | 0 | 489 | 180434 | 194126 | 23 | 17 |
| synthetic-2k | targetPort | 856 | 0 | 519 | 187670 | 196362 | 19 | 33 |
| synthetic-2k | ports | 827 | 0 | 469 | 180821 | 192568 | 31 | 89 |
| uml-class | off | 6 | 0 | 49 | 13873 | 13873 | 0 | 0 |
| uml-class | sourcePort | 6 | 0 | 49 | 13729 | 13921 | 3 | 4 |
| uml-class | targetPort | 6 | 0 | 49 | 13519 | 13969 | 6 | 2 |
| uml-class | ports | 6 | 0 | 49 | 13555 | 13969 | 6 | 11 |
| workflow-dag | off | 553 | 0 | 785 | 305455 | 305473 | 0 | 0 |
| workflow-dag | sourcePort | 492 | 0 | 785 | 301604 | 305917 | 54 | 6 |
| workflow-dag | targetPort | 514 | 0 | 785 | 299204 | 305767 | 32 | 46 |
| workflow-dag | ports | 453 | 0 | 785 | 295617 | 306103 | 44 | 139 |
| **sum** | off | 2299 | 0 | 2787 | 1170543 | 1170909 | 0 | 0 |
| **sum** | sourcePort | 2143 | 0 | 2731 | 1131198 | 1169882 | 220 | 72 |
| **sum** | targetPort | 2039 | 0 | 2761 | 1123209 | 1171915 | 170 | 150 |
| **sum** | ports | 1941 | 0 | 2711 | 1104338 | 1171801 | 280 | 480 |

## The reference set (`benchmarks/datasets`, limit 100)

| input | `trunks` | crossings | hits | bends | ink | sum of routes | shared segments | apart |
|---|---|---|---|---|---|---|---|---|
| network-vlan | off | 43 | 0 | 106 | 31751 | 31751 | 0 | 0 |
| network-vlan | sourcePort | 43 | 0 | 106 | 29689 | 32003 | 20 | 3 |
| network-vlan | targetPort | 24 | 0 | 106 | 25261 | 31757 | 12 | 2 |
| network-vlan | ports | 24 | 0 | 106 | 25750 | 32577 | 25 | 17 |
| activity-order | off | 92 | 0 | 79 | 21858 | 21858 | 0 | 0 |
| activity-order | sourcePort | 82 | 0 | 79 | 18992 | 21828 | 7 | 7 |
| activity-order | targetPort | 82 | 0 | 79 | 19844 | 21888 | 7 | 6 |
| activity-order | ports | 72 | 0 | 79 | 16362 | 22160 | 13 | 21 |
| petri-net | off | 32 | 0 | 84 | 24174 | 24174 | 0 | 0 |
| petri-net | sourcePort | 32 | 0 | 84 | 23963 | 24216 | 5 | 6 |
| petri-net | targetPort | 32 | 0 | 84 | 24042 | 24216 | 5 | 4 |
| petri-net | ports | 32 | 0 | 84 | 23111 | 24270 | 6 | 24 |
| arqlet-pipeline | off | 25 | 0 | 78 | 18242 | 18242 | 0 | 0 |
| arqlet-pipeline | sourcePort | 25 | 0 | 78 | 17716 | 18308 | 7 | 0 |
| arqlet-pipeline | targetPort | 22 | 0 | 78 | 16707 | 18254 | 6 | 1 |
| arqlet-pipeline | ports | 22 | 0 | 78 | 16870 | 18314 | 8 | 12 |
| cloud-architecture | off | 31 | 0 | 108 | 33958 | 33958 | 0 | 0 |
| cloud-architecture | sourcePort | 28 | 0 | 108 | 33805 | 34000 | 6 | 6 |
| cloud-architecture | targetPort | 29 | 0 | 108 | 33236 | 33970 | 3 | 7 |
| cloud-architecture | ports | 27 | 0 | 108 | 33119 | 34000 | 8 | 17 |
| bpmn-pools | off | 12 | 0 | 59 | 14449 | 14449 | 0 | 0 |
| bpmn-pools | sourcePort | 12 | 0 | 59 | 14419 | 14455 | 1 | 3 |
| bpmn-pools | targetPort | 11 | 0 | 59 | 13927 | 14455 | 1 | 3 |
| bpmn-pools | ports | 11 | 0 | 59 | 13897 | 14461 | 2 | 6 |
| uml-class | off | 6 | 0 | 49 | 13873 | 13873 | 0 | 0 |
| uml-class | sourcePort | 6 | 0 | 49 | 13729 | 13921 | 3 | 4 |
| uml-class | targetPort | 6 | 0 | 49 | 13519 | 13969 | 6 | 2 |
| uml-class | ports | 6 | 0 | 49 | 13555 | 13969 | 6 | 11 |
| layerweave-code | off | 94 | 0 | 676 | 498778 | 498778 | 0 | 0 |
| layerweave-code | sourcePort | 92 | 0 | 676 | 495644 | 499252 | 50 | 13 |
| layerweave-code | targetPort | 83 | 0 | 676 | 475737 | 513394 | 122 | 3 |
| layerweave-code | ports | 81 | 0 | 676 | 484450 | 508846 | 115 | 103 |
| **sum** | off | 335 | 0 | 1239 | 657083 | 657083 | 0 | 0 |
| **sum** | sourcePort | 320 | 0 | 1239 | 647957 | 657983 | 99 | 42 |
| **sum** | targetPort | 289 | 0 | 1239 | 622273 | 671903 | 162 | 28 |
| **sum** | ports | 275 | 0 | 1239 | 627114 | 668597 | 183 | 211 |
