# Organic with groups: routes around the contents of other containers (#1146), 2026-12-23

Machine: Apple M3 (arm64, macOS), loaded by other jobs (load average 40 to 140 during the runs), so the import times are
indicative only (best of 3, wall time of the whole `layout-command` process including JSON). Build: `--profile fast`; before =
`origin/main` at c1bf4c6c, after = the same plus the change of `crates/routing/src/lib.rs`. Input and measurement: the tools of
`organic-groups-724-20261222-tools/` (generated graphs, 1.5 edges per node, seed 1; `measure.mjs` from the scene), options
`defaultStrategy: "organic"`, `groupingPriority: [{by: "team"}, {by: "parent"}]` for the first table, none for the second.

## Cause

The engine reports "Engine choice not tried: ... estimated work 49491200 above 1000000" for the 200 node graph: the choice of the
routing engine (which re-routes with the channel router and fixed it up to 100 nodes) is skipped above `MAX_REROUTE_WORK`. The
repair of the default router (`crates/routing/src/lib.rs`, the search per route) then decides. With the grid of the whole view
over `GRID_LIMIT` (120,000 cells; about 100 nodes with containers) it searches grids in windows around the route, and a route with
no way inside the windows (up to 1920 units) is returned unchanged, through the boxes. The sparse grid of the whole view
(`sparseRepairGrid`, #203) finds those ways, but it is off. Containers were obstacles all along; the repair simply gave up.
The channel router (`routingEngine: "channel"`) also gives 0 hits but took 26.5 s at 200 nodes.

## Change

The sparse grid is searched as a last means for a route the windows found no way for (before: only first, and only with the
option). Routes the windows solve are unchanged.

## Organic with groups

| nodes | build | import ms | line-node hits | invalid routes | crossings | bends | area |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 100 | before | 23 | 0 | 0 | 353 | 866 | 13,212,742 |
| 100 | after | 23 | 0 | 0 | 353 | 866 | 13,212,742 |
| 200 | before | 123 | 38 | 10 | 1475 | 1694 | 33,983,134 |
| 200 | after | 67 | 0 | 0 | 1202 | 1843 | 33,983,134 |
| 300 | before | 234 | 20 | 6 | 4522 | 2878 | 58,616,199 |
| 300 | after | 94 | 0 | 0 | 3342 | 3010 | 58,616,199 |

Crossings fall (the objective that ranks before bends); bends rise by 9 % and 5 %: the routes that ran through boxes had few bends.
The option `sparseRepairGrid` used from the start gives fewer bends still (200: 0 hits, 1126 crossings, 1135 bends; 300: 0, 3081,
1721) but changes every view over the bound; not taken here.

## Organic without groups (behind the option, owner decision 2026-12-23)

Measured with the last means on every view (the first version of this change). The merged version takes it only in a view with
containers (`Params::sparse_last`, set by the repair from the graph); without containers the default output is unchanged, and
`sparseRepairGrid: true` gives the sparse grid (first) where a host wants 0 hits at this cost, until a single pass for organic (#398).

| nodes | build | import ms | hits | invalid | crossings | bends |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 100 | before / after | 50 / 47 | 7 | 6 | 119 | 720 |
| 200 | before | 344 | 191 | 87 | 661 | 1256 |
| 200 | last means | 316 | 0 | 0 | 1814 | 1837 |
| 300 | before | 1235 | 1526 | 263 | 2231 | 2102 |
| 300 | last means | 1338 | 1033 | 168 | 2649 | 2399 |

Crossings nearly triple at 200 nodes, so this is not the default here; also the drawing at 300 nodes still has hits (the
sparse grid is over its cell limit or finds none) and the 7 hits at 100 nodes have another cause. Not addressed here.

## Checks

- Default fingerprints: `bench` (fast profile, `benchmark-timings`, limit 100, 1 repetition, threads 1 and 4) against
  `fingerprints-20261222-default-0.21-uncross-tracks.jsonl` with `fingerprint_compare.py`: 14 identical, layerweave-code "input
  changed" (the drifted local input, as before); `threadsIdentical` true on all 15.
- Test `organic_groups::routes_between_containers_avoid_the_contents_of_other_containers_at_200_and_300_nodes` (Rust generator, 1.5
  edges per node): fails before (38 line-node hits at 200 nodes), passes after; also 0 invalid routes and threads 1 and 4 identical.
