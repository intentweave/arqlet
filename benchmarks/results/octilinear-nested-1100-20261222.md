# Octilinear strategy on nested graphs (#1100), 2026-12-22

Machine: Apple M3, macOS 27.2.1 (heavily loaded), `--profile fast`; engine 0.20.0 on `origin/octilinear-1088` (PR #1102, #1088)
merged with `origin/main` 71056363, plus this change. Tool: `crates/runtime/examples/octilinear_nested.rs` (one import through
`dispatch`, shared metrics of `published_metrics`, geometry issues of `validate_geometry`), driven by the script below; rows in
`octilinear-nested-1100-20261222.jsonl`. One run each, the drawings are deterministic. Provisional.

Inputs: the demo's object `apps/demo/data/arqlet-object.json` (49 nodes, 74 edges, 6 groups, three levels) with
`defaultStrategy: octilinear`, `defaultDirection: auto`, `containerDirections` omitted (the request of `tour.json`, step
`strategies`, request 4), and 12 nested datasets of `benchmarks/datasets` with the same overrides (limit 1000, so whole graphs); the two
datasets that are octilinear themselves (`metro-map`, `vehicle-metro`, their own `defaultRouting`) as control. Arms: `base` (no
option), `compact` (`octilinearCompact`), `links` (`octilinearLinks`), `both`, `refine` (`octilinearRefine`, `busStyle: lines`) and
`refine+both`. `fill` = leaf box area over the extent; `=` = boxes and routes byte-identical to `base`.

## Causes (measured on the object, `base`)

1. **Uniform lattice cell.** `tree::octilinear_arrange_capped` puts the stations on a square lattice whose step is
   `max(width + 48, height + 36)` over *all* stations of the area. At the root the stations are the 6 groups, the largest (`orders`,
   2880 x 1236) sets the step to 2928, so every group sits 2928 units from the next, whatever its size (`edge` 912 x 354,
   `people` 684 x 354). The same happens at every level: inside a group of leaves (180 x 54) the step is 228, 4 times the leaf height. The
   extent of 6654 x 6651 holds leaf boxes of 0.9 % of its area (layered 6.7 %, organic 9.2 %); `octilinearRefine` makes it worse
   (9399 x 8652) because it moves stations to cells further out; `octilinearAspect` only moves the shelf width.
2. **The orthogonal router draws the links.** The strategy only places. A link whose area has no routing style (`defaultRouting`,
   the demo sets none) goes to the channel router (`styles::edge_choices`: no style gives orthogonal): 355 segments, 0 diagonal.
   With `defaultRouting: straight` the links are straight between ports (71 diagonal segments of 109, bends 35) but 62 are slanted
   (centre vectors between groups are not on the lattice, and the #1088 detour step only runs on links between children of one area).
   `defaultRouting: octilinear` only cuts the corners in the scene; the metrics keep the corners.

## The options built

* `octilinearCompact` (`tree::octilinear_arrange_capped`, argument `compact`): in an area with a container among its stations
  each lattice column is as wide as its widest box and each row as high as its highest, a gap (48 and 36) between neighbours;
  the cells keep their order. Only for areas with groups: on leaves the square cell is what makes the diagonals 45 degrees.
* `octilinearLinks` (`styles::edge_choices`, `styles::apply_straight_edges`): a link of an octilinear area with no routing style set
  is straight between its ports; a clear but slanted segment becomes a 45 degree plus axis-parallel part, the way (diagonal first, last,
  or after a quarter, half, three quarters of the run) with fewest crossings against the routes drawn, chosen again after all are
  drawn; a blocked one uses the #1088 detour step (`octilinearize`), now also between nodes of different groups.
  The #1088 port placement is not changed (it needs the centres of two boxes in one frame; between groups the centre line is
  mostly not on the 45 degree grid, so the bend is made in the route).

## Results

Object, `base` against the options (crossings before bends):

| arm | extent | area (M) | fill % | crossings | bends | length | slanted | hits | geometry issues |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| base | 6654 x 6651 | 44.26 | 0.9 | 135 | 171 | 165512 | 0 | 0 | 0 | = |
| compact | 3840 x 1752 | 6.73 | 5.8 | 124 | 191 | 61532 | 0 | 0 | 0 |  |
| links | 6654 x 6651 | 44.26 | 0.9 | 138 | 78 | 144599 | 2 | 0 | 0 |  |
| both | 3840 x 1752 | 6.73 | 5.8 | 129 | 82 | 54528 | 3 | 0 | 0 |  |
| refine | 9399 x 8652 | 81.32 | 0.5 | 147 | 183 | 228376 | 0 | 0 | 0 |  |
| refine+both | 4572 x 2700 | 12.34 | 3.1 | 147 | 92 | 81638 | 3 | 0 | 0 |  |

Layered 5.76 M (fill 6.7 %, crossings 120, bends 267, length 61,422), organic 4.24 M (9.2 %, 117, 303, 41,760), same graph.

All views (`slanted` = `slantedSegments`):

| view | arm | extent | area (M) | fill % | crossings | bends | length | slanted | hits | geometry issues | = base |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| arqlet-object | base | 6654 x 6651 | 44.26 | 0.9 | 135 | 171 | 165512 | 0 | 0 | 0 | = |
| arqlet-object | compact | 3840 x 1752 | 6.73 | 5.8 | 124 | 191 | 61532 | 0 | 0 | 0 |  |
| arqlet-object | links | 6654 x 6651 | 44.26 | 0.9 | 138 | 78 | 144599 | 2 | 0 | 0 |  |
| arqlet-object | both | 3840 x 1752 | 6.73 | 5.8 | 129 | 82 | 54528 | 3 | 0 | 0 |  |
| arqlet-object | refine | 9399 x 8652 | 81.32 | 0.5 | 147 | 183 | 228376 | 0 | 0 | 0 |  |
| arqlet-object | refine+both | 4572 x 2700 | 12.34 | 3.1 | 147 | 92 | 81638 | 3 | 0 | 0 |  |
| activity-order | base | 2490 x 1542 | 3.84 | 6.8 | 65 | 82 | 24684 | 0 | 0 | 0 | = |
| activity-order | compact | 2148 x 1200 | 2.58 | 10.2 | 63 | 88 | 18618 | 0 | 0 | 0 |  |
| activity-order | links | 2490 x 1542 | 3.84 | 6.8 | 70 | 34 | 21997 | 2 | 0 | 0 |  |
| activity-order | both | 2148 x 1200 | 2.58 | 10.2 | 71 | 39 | 16603 | 2 | 0 | 0 |  |
| activity-order | refine | 2490 x 1542 | 3.84 | 6.8 | 65 | 82 | 24684 | 0 | 0 | 0 | = |
| activity-order | refine+both | 2148 x 1200 | 2.58 | 10.2 | 71 | 39 | 16603 | 2 | 0 | 0 |  |
| arqlet-pipeline | base | 4704 x 2958 | 13.91 | 1.8 | 26 | 56 | 27196 | 0 | 0 | 0 | = |
| arqlet-pipeline | compact | 3564 x 906 | 3.23 | 7.8 | 22 | 62 | 16720 | 0 | 0 | 0 |  |
| arqlet-pipeline | links | 4704 x 2958 | 13.91 | 1.8 | 26 | 22 | 23712 | 0 | 0 | 0 |  |
| arqlet-pipeline | both | 3564 x 906 | 3.23 | 7.8 | 25 | 27 | 17037 | 0 | 0 | 0 |  |
| arqlet-pipeline | refine | 3012 x 5058 | 15.23 | 1.7 | 17 | 46 | 33622 | 0 | 0 | 0 |  |
| arqlet-pipeline | refine+both | 2784 x 1752 | 4.88 | 5.2 | 13 | 18 | 16643 | 0 | 0 | 0 |  |
| bpmn-pools | base | 7128 x 654 | 4.66 | 4.4 | 1 | 30 | 17931 | 0 | 0 | 0 | = |
| bpmn-pools | compact | 4068 x 654 | 2.66 | 7.7 | 1 | 30 | 9552 | 0 | 0 | 0 |  |
| bpmn-pools | links | 7128 x 654 | 4.66 | 4.4 | 1 | 14 | 16762 | 0 | 0 | 0 |  |
| bpmn-pools | both | 4068 x 654 | 2.66 | 7.7 | 1 | 15 | 11278 | 0 | 0 | 0 |  |
| bpmn-pools | refine | 6444 x 654 | 4.21 | 4.8 | 1 | 30 | 15612 | 0 | 0 | 0 |  |
| bpmn-pools | refine+both | 3840 x 654 | 2.51 | 8.1 | 1 | 14 | 10014 | 0 | 0 | 0 |  |
| can-bus | base | 3198 x 2089 | 6.68 | 2.6 | 3 | 34 | 18150 | 6 | 0 | 0 | = |
| can-bus | compact | 1872 x 764 | 1.43 | 12.2 | 3 | 34 | 8518 | 6 | 0 | 0 |  |
| can-bus | links | 3198 x 2095 | 6.70 | 2.6 | 4 | 12 | 14571 | 7 | 0 | 0 |  |
| can-bus | both | 1872 x 796 | 1.49 | 11.7 | 6 | 14 | 6799 | 6 | 0 | 0 |  |
| can-bus | refine | 2557 x 1633 | 4.18 | 4.2 | 3 | 40 | 14275 | 6 | 0 | 0 |  |
| can-bus | refine+both | 1730 x 992 | 1.72 | 10.2 | 6 | 13 | 6792 | 7 | 0 | 0 |  |
| cloud-architecture | base | 31734 x 8898 | 282.37 | 0.1 | 22 | 86 | 137228 | 0 | 0 | 0 | = |
| cloud-architecture | compact | 4500 x 612 | 2.75 | 7.1 | 14 | 124 | 33222 | 0 | 0 | 0 |  |
| cloud-architecture | links | 31734 x 8898 | 282.37 | 0.1 | 26 | 34 | 120360 | 0 | 0 | 0 |  |
| cloud-architecture | both | 4500 x 612 | 2.75 | 7.1 | 26 | 51 | 31501 | 0 | 0 | 0 |  |
| cloud-architecture | refine | 31734 x 5307 | 168.41 | 0.1 | 10 | 90 | 130934 | 0 | 0 | 0 |  |
| cloud-architecture | refine+both | 4500 x 522 | 2.35 | 8.3 | 11 | 54 | 31360 | 0 | 0 | 0 |  |
| deployment-cluster | base | 17190 x 7293 | 125.37 | 0.2 | 156 | 196 | 158265 | 0 | 0 | 0 | = |
| deployment-cluster | compact | 4212 x 774 | 3.26 | 7.2 | 160 | 230 | 52163 | 0 | 0 | 0 |  |
| deployment-cluster | links | 17190 x 7293 | 125.37 | 0.2 | 161 | 65 | 154827 | 4 | 0 | 0 |  |
| deployment-cluster | both | 4212 x 774 | 3.26 | 7.2 | 170 | 90 | 55726 | 4 | 0 | 0 |  |
| deployment-cluster | refine | 18090 x 7851 | 142.02 | 0.2 | 136 | 166 | 165975 | 0 | 0 | 0 |  |
| deployment-cluster | refine+both | 3480 x 936 | 3.26 | 7.2 | 162 | 95 | 40783 | 1 | 0 | 0 |  |
| er-diagram | base | 4962 x 2322 | 11.52 | 2.7 | 0 | 7 | 5747 | 0 | 0 | 0 | = |
| er-diagram | compact | 4620 x 840 | 3.88 | 8.0 | 0 | 7 | 2801 | 0 | 0 | 0 |  |
| er-diagram | links | 4962 x 2322 | 11.52 | 2.7 | 0 | 3 | 4969 | 0 | 0 | 0 |  |
| er-diagram | both | 4620 x 840 | 3.88 | 8.0 | 0 | 5 | 2550 | 0 | 0 | 0 |  |
| er-diagram | refine | 4962 x 2322 | 11.52 | 2.7 | 0 | 7 | 5747 | 0 | 0 | 0 | = |
| er-diagram | refine+both | 4620 x 840 | 3.88 | 8.0 | 0 | 5 | 2550 | 0 | 0 | 0 |  |
| network-vlan | base | 5628 x 2118 | 11.92 | 2.6 | 20 | 88 | 42245 | 0 | 0 | 0 | = |
| network-vlan | compact | 2880 x 1362 | 3.92 | 7.9 | 27 | 86 | 28481 | 0 | 0 | 0 |  |
| network-vlan | links | 5628 x 2118 | 11.92 | 2.6 | 30 | 33 | 37700 | 2 | 0 | 0 |  |
| network-vlan | both | 2880 x 1362 | 3.92 | 7.9 | 31 | 38 | 25944 | 2 | 0 | 0 |  |
| network-vlan | refine | 10524 x 4314 | 45.40 | 0.7 | 23 | 90 | 84341 | 0 | 0 | 0 |  |
| network-vlan | refine+both | 3708 x 2178 | 8.08 | 3.9 | 30 | 45 | 39358 | 0 | 0 | 0 |  |
| org-chart | base | 18588 x 14810 | 275.28 | 0.3 | 55 | 326 | 183748 | 0 | 0 | 0 | = |
| org-chart | compact | 11688 x 2676 | 31.28 | 2.2 | 60 | 354 | 92707 | 0 | 0 | 0 |  |
| org-chart | links | 18588 x 14810 | 275.28 | 0.3 | 63 | 118 | 171108 | 0 | 0 | 0 |  |
| org-chart | both | 11688 x 2676 | 31.28 | 2.2 | 58 | 161 | 87201 | 0 | 0 | 0 |  |
| org-chart | refine | 15786 x 14810 | 233.78 | 0.3 | 57 | 334 | 197743 | 0 | 0 | 0 |  |
| org-chart | refine+both | 9348 x 2676 | 25.02 | 2.8 | 60 | 165 | 84341 | 1 | 0 | 0 |  |
| uml-class | base | 8805 x 1662 | 14.63 | 1.5 | 4 | 35 | 23327 | 0 | 0 | 0 | = |
| uml-class | compact | 4044 x 522 | 2.11 | 10.6 | 4 | 49 | 6852 | 0 | 0 | 0 |  |
| uml-class | links | 8805 x 1662 | 14.63 | 1.5 | 4 | 24 | 21770 | 0 | 0 | 0 |  |
| uml-class | both | 4044 x 522 | 2.11 | 10.6 | 4 | 22 | 6269 | 0 | 0 | 0 |  |
| uml-class | refine | 8805 x 2394 | 21.08 | 1.1 | 2 | 29 | 24364 | 0 | 0 | 0 |  |
| uml-class | refine+both | 4044 x 684 | 2.77 | 8.1 | 3 | 16 | 6632 | 0 | 0 | 0 |  |
| vehicle-zonal | base | 2376 x 2046 | 4.86 | 2.8 | 0 | 0 | -0 | 0 | 0 | 0 | = |
| vehicle-zonal | compact | 1872 x 1818 | 3.40 | 4.0 | 0 | 0 | -0 | 0 | 0 | 0 |  |
| vehicle-zonal | links | 2376 x 2046 | 4.86 | 2.8 | 0 | 0 | -0 | 0 | 0 | 0 | = |
| vehicle-zonal | both | 1872 x 1818 | 3.40 | 4.0 | 0 | 0 | -0 | 0 | 0 | 0 |  |
| vehicle-zonal | refine | 1896 x 2046 | 3.88 | 3.5 | 0 | 21 | 9087 | 0 | 0 | 0 |  |
| vehicle-zonal | refine+both | 1644 x 1818 | 2.99 | 4.6 | 0 | 19 | 8265 | 0 | 0 | 0 |  |
| workflow-dag | base | 4752 x 2502 | 11.89 | 5.2 | 681 | 504 | 191097 | 0 | 0 | 0 | = |
| workflow-dag | compact | 4524 x 1818 | 8.22 | 7.6 | 640 | 508 | 162806 | 0 | 0 | 0 |  |
| workflow-dag | links | 4752 x 2502 | 11.89 | 5.2 | 908 | 247 | 174396 | 8 | 0 | 0 |  |
| workflow-dag | both | 4524 x 1818 | 8.22 | 7.6 | 901 | 255 | 150499 | 9 | 0 | 0 |  |
| workflow-dag | refine | 3792 x 2502 | 9.49 | 6.6 | 793 | 508 | 196836 | 0 | 0 | 0 |  |
| workflow-dag | refine+both | 3792 x 1818 | 6.89 | 9.0 | 950 | 264 | 132792 | 4 | 0 | 0 |  |
| metro-map | base | 2124 x 366 | 0.78 | 21.3 | 1 | 32 | 4147 | 0 | 0 | 0 | = |
| metro-map | compact | 2124 x 366 | 0.78 | 21.3 | 1 | 32 | 4147 | 0 | 0 | 0 | = |
| metro-map | links | 2124 x 366 | 0.78 | 21.3 | 1 | 32 | 4147 | 0 | 0 | 0 | = |
| metro-map | both | 2124 x 366 | 0.78 | 21.3 | 1 | 32 | 4147 | 0 | 0 | 0 | = |
| metro-map | refine | 2124 x 366 | 0.78 | 21.3 | 1 | 32 | 4147 | 0 | 0 | 0 | = |
| metro-map | refine+both | 2124 x 366 | 0.78 | 21.3 | 1 | 32 | 4147 | 0 | 0 | 0 | = |
| vehicle-metro | base | 2688 x 1650 | 4.44 | 5.5 | 0 | 0 | 3439 | 0 | 0 | 0 | = |
| vehicle-metro | compact | 2688 x 1650 | 4.44 | 5.5 | 0 | 0 | 3439 | 0 | 0 | 0 | = |
| vehicle-metro | links | 2688 x 1650 | 4.44 | 5.5 | 0 | 0 | 3439 | 0 | 0 | 0 | = |
| vehicle-metro | both | 2688 x 1650 | 4.44 | 5.5 | 0 | 0 | 3439 | 0 | 0 | 0 | = |
| vehicle-metro | refine | 2688 x 1650 | 4.44 | 5.5 | 0 | 0 | 3439 | 0 | 0 | 0 | = |
| vehicle-metro | refine+both | 2688 x 1650 | 4.44 | 5.5 | 0 | 0 | 3439 | 0 | 0 | 0 | = |

## Gates

Over the 13 nested views (object and 12 datasets), against `base` (`refine+both` against `base` too; against `refine` see the rows):

| arm | crossings up / equal | bends up | views with crossings and bends both no worse |
|---|---|---|---|
| compact | 3 / 5 | 8 | 4 |
| links | 8 / 5 | 0 | 5 |
| both | 7 / 4 | 0 | 6 |
| refine+both | 7 / 3 | 1 | 5 |

* Crossings and bends no worse on the object: `both` yes (135 to 129, 171 to 82); `compact` alone no (bends 171 to 191); `links` alone
  no (crossings 135 to 138). With `octilinearRefine` (own base 147 crossings, 183 bends) `refine+both` has 149 and 92: crossings +2.
* Not met on all views: with `both` crossings rise on 7 of 13 (activity-order 65 to 71, can-bus 3 to 6, cloud-architecture 22 to 26,
  deployment-cluster 156 to 170, network-vlan 20 to 31, org-chart 55 to 58, workflow-dag 681 to 901). Straight segments between the
  stations cross more than the channel router's tracks on dense views; choosing the way round of the bend cannot change a straight
  segment. **The options do not meet the gate on every measured view, so neither is proposed as the octilinear default**; `compact`
  gives the area gain (extent 1.4 to 103 times smaller by area (median about 4): cloud-architecture 282 to 2.75 million) and `links` the bend gain (31 to 67 % fewer where the base has bends).
* 0 line-node hits and 0 geometry issues in every row. `slanted` after `links`/`both`: object 2 and 3 of about 150 segments (a
  link the detour could not lead round the nodes in its way, so it stays straight), can-bus 6 to 7, workflow-dag 8 to 9.
* The control views `metro-map` and `vehicle-metro` and `vehicle-zonal`: byte-identical in every arm where no group is a station
  or the routing is authored (the `=` column); the other strategies (`none`, organic) and an authored routing style are byte-identical
  with the options on (`crates/runtime/tests/octilinear_nested.rs`).

## Default fingerprints

`bench --graph benchmarks/datasets/NAME.json --limit 100 --reps 1 --threads 1,4` (release, `--features benchmark-timings`) against
`fingerprints-20261221-default-0.20.0-border-order.jsonl` with `benchmarks/fingerprint_compare.py`: 14 of 15 "metadata only"
(`geometryFingerprint` equal on all 14, the full snapshot differs only in the metadata the tool names, not in boxes or routes),
`layerweave-code` "input changed" (the local input drifted). No option is read by the default path, so the geometry is unchanged by
construction as well.

## Measurement script

`python3 measure.py OUT.jsonl` from the repository root, after `cargo build --profile fast -p arqlet-runtime --example
octilinear_nested`: for each input and arm it runs `target/fast/examples/octilinear_nested GRAPH 'OPTIONS' 'GRAPH-OVERRIDES'`
with `LIMIT=1000`; arms and inputs are as listed above. The script is kept as `octilinear-nested-1100-20261222/measure.py`.
