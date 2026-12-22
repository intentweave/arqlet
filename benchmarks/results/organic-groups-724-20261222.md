# Organic drawing with a grouping as containers (#724), 2026-12-22

Machine: Apple M3 (arm64, macOS), heavily loaded by other jobs (load average 140 to 300 during the runs), so the import times are
indicative only (best of 3, wall time of the whole `layout-command` process including JSON). Build: `--profile fast`,
`layout-command` at revision f6db874b plus the test and documentation changes of this branch (no engine code changed). Input:
generated graphs (`organic-groups-724-20261222-tools/gen.mjs`, deterministic LCG seed 1): n people in k groups of one
dimension `team` (every 11th person also in the next group), about 1.5 edges per node, plus a cycle, two parallel edges and a
self-loop. Options: `defaultStrategy: "organic"`, `limit: 5000`; with a grouping `groupingPriority: [{by: "team"}, {by: "parent"}]`.
"layered+groups" is the same graph and grouping with the default strategy. All numbers come from the scene of the answer, measured by
`measure.mjs` (independent of the engine: segment crossings, bends, bounding-box area of the top level, a line through a box that is
neither an end of the edge nor an ancestor of one is a hit, a member outside its container is counted in `outside`). `invalidRoutes`
is the number of routes the engine itself marks `invalid`.

| nodes | edges | groups | drawing | import ms | line-node hits | invalid routes | crossings | bends | area | members outside container |
| ---: | ---: | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 30 | 49 | 3 | organic | 12 | 0 | 0 | 8 | 145 | 3,158,458 | - |
| 30 | 49 | 3 | organic + groups | 16 | 0 | 0 | 80 | 229 | 4,315,442 | 0 |
| 30 | 49 | 3 | layered + groups | 21 | 0 | 0 | 15 | 124 | 2,016,767 | 0 |
| 60 | 94 | 5 | organic | 24 | 0 | 0 | 19 | 328 | 10,121,345 | - |
| 60 | 94 | 5 | organic + groups | 32 | 0 | 0 | 156 | 537 | 6,899,134 | 0 |
| 60 | 94 | 5 | layered + groups | 29 | 0 | 0 | 39 | 222 | 4,799,250 | 0 |
| 100 | 154 | 6 | organic | 98 | 7 | 6 | 119 | 720 | 6,059,503 | - |
| 100 | 154 | 6 | organic + groups | 51 | 0 | 0 | 353 | 866 | 13,212,742 | 0 |
| 100 | 154 | 6 | layered + groups | 50 | 0 | 0 | 170 | 422 | 20,631,551 | 0 |
| 200 | 304 | 8 | organic | 1606 | 191 | 87 | 661 | 1256 | 13,173,842 | - |
| 200 | 304 | 8 | organic + groups | 309 | 38 | 10 | 1475 | 1694 | 33,983,134 | 0 |
| 200 | 304 | 8 | layered + groups | 88 | 0 | 0 | 864 | 831 | 44,723,003 | 0 |
| 300 | 454 | 10 | organic | 8803 | 1526 | 263 | 2231 | 2102 | 15,914,583 | - |
| 300 | 454 | 10 | organic + groups | 945 | 20 | 6 | 4522 | 2878 | 58,616,199 | 0 |
| 300 | 454 | 10 | layered + groups | 178 | 0 | 0 | 1773 | 1274 | 218,807,595 | 0 |

Reading (one seed per size, no repetition of the input, so no statistical claim):

- Every member is inside its container at all sizes; every edge has a route in logical direction (the tests check this through
  `dispatch` up to 90 nodes).
- Line-node hits: 0 up to 100 nodes. At 200 and 300 nodes 10 and 6 routes are marked invalid by the engine (38 and 20 hits by the
  measurement): the routes between containers run over the contents of other containers. Organic without a grouping has more hits
  at the same sizes (191 and 1526), so the grouping helps the organic drawing here; layered with the grouping has none. The
  acceptance criterion of 0 hits is therefore met up to 100 nodes and not at 200 and 300.
- Crossings and bends: organic with groups has more than layered with the same grouping at every size from 30 nodes (about 2 to 5
  times the crossings), and more than organic without a grouping. The groups' containers keep related nodes together at the cost
  of long routes between containers. Area: smaller than layered from 100 nodes; larger than organic without a grouping from 100 nodes.
- Import time: organic with groups is faster than organic without a grouping from 100 nodes (the areas inside the containers are
  small) and slower than layered with the same grouping.

Run from the repository root: `node benchmarks/results/organic-groups-724-20261222-tools/bench.mjs` (needs `target/fast/layout-command`).
