# Octilinear links on dense nested views (#1100 follow-up), 2026-12-22

Machine: Apple M3, macOS 27.2.1 (heavily loaded), `--profile fast`; engine 0.20.0 on `origin/octilinear-nested-1100` (PR #1112, ff08f017) plus this change. Tool, inputs and arms as in `octilinear-nested-1100-20261222.md` (`octilinear_nested` example, `measure.py` here with `ARMS=base,compact,links,both,refine,refine+both`, rows in `octilinear-dense-1100-20261222.jsonl`). One run each, the drawings are deterministic. Provisional.

## Change

With `octilinearLinks` the links of an octilinear area are no longer all straight: `edge_choices` gives them the constraint `auto`, so `plan_straight_edges` chooses (ties keep the orthogonal route):

1. per area, straight against orthogonal (existing mechanism);
2. new: each link alone is flipped, in id order, two rounds at most, from the area's result and from every link straight (for at most 150 links with a choice); a flip is kept when the whole drawing scores better;
3. `score` scores a drawing with `octilinearLinks` as finished (the detours of #1088 stay on) and by line-node hits, crossings, bends, then the conflict key (before: the conflict key with detours off, in which sharedRoutePairs etc. come before crossings, so a choice could raise the crossings).

Not tried or not needed: a port order by approach angle (lever 1) and a station order on the lattice (lever 3), since the choice of lever 2 reached the gate on its own except for one view; the passes of #1072 are not changed.

## Results (crossings / bends, 0 line-node hits and 0 geometry issues in every row)

Before = the table of the #1112 results file; after = this change. `base` is the same drawing both times.

| view | base | both before | both after | links before | links after |
|---|---|---|---|---|---|
| arqlet-object | 135 / 171 | 129 / 82 | 109 / 108 | 138 / 78 | 107 / 100 |
| activity-order | 65 / 82 | 71 / 39 | 30 / 58 | 70 / 34 | 30 / 55 |
| arqlet-pipeline | 26 / 56 | 25 / 27 | 10 / 39 | 26 / 22 | 11 / 30 |
| bpmn-pools | 1 / 30 | 1 / 15 | 1 / 15 | 1 / 14 | 1 / 14 |
| can-bus | 3 / 34 | 6 / 14 | 3 / 23 | 4 / 12 | 2 / 18 |
| cloud-architecture | 22 / 86 | 26 / 51 | 14 / 124 | 26 / 34 | 19 / 40 |
| deployment-cluster | 156 / 196 | 170 / 90 | 118 / 126 | 161 / 65 | 99 / 94 |
| er-diagram | 0 / 7 | 0 / 5 | 0 / 5 | 0 / 3 | 0 / 3 |
| network-vlan | 20 / 88 | 31 / 38 | 6 / 50 | 30 / 33 | 7 / 45 |
| org-chart | 55 / 326 | 58 / 161 | 41 / 170 | 63 / 118 | 43 / 131 |
| uml-class | 4 / 35 | 4 / 22 | 1 / 25 | 4 / 24 | 1 / 26 |
| vehicle-zonal | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |
| workflow-dag | 681 / 504 | 901 / 255 | 640 / 336 | 908 / 247 | 652 / 341 |
| metro-map | 1 / 32 | 1 / 32 | 1 / 32 | 1 / 32 | 1 / 32 |
| vehicle-metro | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 | 0 / 0 |

Gate (13 nested views = the first 13 rows; crossings and bends no worse than `base`):

* `links` alone: crossings no worse on 13 of 13, bends no worse on 13 of 13.
* `both` (`octilinearCompact` + `octilinearLinks`): crossings no worse on 13 of 13 (workflow-dag 681 to 640, deployment-cluster 156 to 118, network-vlan 20 to 6, org-chart 55 to 41, object 135 to 109), bends no worse on 12 of 13. The exception is cloud-architecture: 22 / 86 to 14 / 124: `octilinearCompact` alone already gives 14 / 124 and no single link flip beats that by (crossings, bends); crossings first, the objectives prefer it, but the bends are not "no worse". `links` alone gives 19 / 40 there.
* `refine+both` against `refine` (own base): can-bus 3 to 4 crossings (bends 40 to 18); other views no worse in crossings; bends no worse on all.
* Controls `metro-map`, `vehicle-metro`, `vehicle-zonal`: metro-map byte-identical in all arms; vehicle-metro byte-identical in all arms; vehicle-zonal links = base.

## Cost

`plan_straight_edges` routes the drawing once per trial: with `octilinearLinks` on the 13 views the whole sweep of 6 arms takes about 40 s on this loaded machine (one view at most a few seconds); the flips run only for at most 150 links with a choice, larger drawings keep the area choice. Not a performance measurement.

## Default fingerprints

`bench --graph benchmarks/datasets/NAME.json --limit 100 --reps 1 --threads 1,4` (`--profile fast`, `--features benchmark-timings`) against `fingerprints-20261221-default-0.20.0-border-order.jsonl` with `fingerprint_compare.py`: 14 "metadata only" (geometry equal), `layerweave-code` "input changed" (the local input drifted). The choice code reads `octilinearLinks` only.
