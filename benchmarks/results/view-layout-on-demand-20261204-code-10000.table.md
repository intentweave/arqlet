{"event":"run","loadAvgAtStart":[10.9,7.85,6.68],"date":"2026-12-04","revision":"fb9e6ae (working tree with changes)","dataset":"code-10000","limit":1000,"reps":3,"node":"v24.21.0","platform":"darwin arm64","cpu":"Apple M3","cpus":8,"memoryGiB":16,"loadAvgAtEnd":[11.4,8.84,7.33],"build":"release (packages/node/build.mjs --profile release)","threadpool":"default"}

### code-10000: 10000 nodes, 15205 edges, views of 1000 nodes (3 repetitions)

Milliseconds, min / median / max of the repetitions. write = K writes together (eager views are laid out inside it); read = one `layout` request to each of the N views (on demand: the catch-up); total = write + read.

| writes | views | combination | write ms | read ms | total ms | paths of the views |
|---|---|---|---|---|---|---|
| 1 | 1 | eager, shared | 1180.3 / 1195.4 / 1305.2 | 0.2 / 0.2 / 0.3 | 1180.5 / 1195.6 / 1305.5 | already 3 |
| 1 | 1 | eager, unshared | 1206 / 1215.8 / 1340.5 | 0.2 / 0.2 / 0.2 | 1206.2 / 1216 / 1340.7 | already 3 |
| 1 | 1 | on demand, shared | 3.7 / 3.8 / 4.1 | 314.1 / 342.3 / 387.8 | 318.2 / 346.1 / 391.5 | patch 3 |
| 1 | 1 | on demand, unshared | 3.6 / 6.4 / 7.4 | 279 / 357.2 / 395.6 | 282.6 / 363.6 / 403 | patch 3 |
| 1 | 4 | eager, shared | 1180.3 / 1195.4 / 1305.2 | 0.5 / 0.6 / 0.7 | 1180.9 / 1195.9 / 1305.9 | already 12 |
| 1 | 4 | eager, unshared | 1206 / 1215.8 / 1340.5 | 0.3 / 0.4 / 0.5 | 1206.5 / 1216.1 / 1340.9 | already 12 |
| 1 | 4 | on demand, shared | 3.7 / 3.8 / 4.1 | 1063 / 1186.3 / 1314.9 | 1067.1 / 1190.1 / 1318.6 | patch 12 |
| 1 | 4 | on demand, unshared | 3.6 / 6.4 / 7.4 | 1102.9 / 1228.7 / 1371.3 | 1106.5 / 1235.1 / 1378.7 | patch 12 |
| 8 | 1 | eager, shared | 7016.7 / 8071 / 9474 | 0.1 / 0.1 / 0.1 | 7016.8 / 8071.1 / 9474.1 | already 3 |
| 8 | 1 | eager, unshared | 6821.8 / 7122.8 / 9934.6 | 0.1 / 0.1 / 0.1 | 6821.9 / 7122.9 / 9934.7 | already 3 |
| 8 | 1 | on demand, shared | 21.8 / 22 / 47.3 | 245.7 / 250.7 / 354.8 | 267.7 / 272.5 / 402.1 | patch 3 |
| 8 | 1 | on demand, unshared | 23.9 / 25.2 / 69.9 | 276.5 / 281.8 / 398.8 | 300.4 / 307 / 468.7 | patch 3 |
| 8 | 4 | eager, shared | 7016.7 / 8071 / 9474 | 0.2 / 0.3 / 0.5 | 7017 / 8071.2 / 9474.5 | already 12 |
| 8 | 4 | eager, unshared | 6821.8 / 7122.8 / 9934.6 | 0.2 / 0.3 / 0.4 | 6822 / 7123.1 / 9935 | already 12 |
| 8 | 4 | on demand, shared | 21.8 / 22 / 47.3 | 854.5 / 878 / 1225.6 | 876.3 / 900 / 1272.9 | patch 12 |
| 8 | 4 | on demand, unshared | 23.9 / 25.2 / 69.9 | 946 / 1008.9 / 1392.2 | 969.9 / 1034.1 / 1462.1 | patch 12 |
| 32 | 1 | eager, shared | 27386.5 / 29525.5 / 44634.9 | 0.1 / 0.2 / 0.2 | 27386.6 / 29525.7 / 44635.1 | already 3 |
| 32 | 1 | eager, unshared | 31684.1 / 36678.1 / 40224.2 | 0.1 / 0.1 / 0.2 | 31684.2 / 36678.3 / 40224.3 | already 3 |
| 32 | 1 | on demand, shared | 108 / 110.4 / 331.8 | 286.7 / 303.7 / 474.3 | 397.1 / 411.7 / 806.1 | redraw 3 (N writes behind (more than N)) |
| 32 | 1 | on demand, unshared | 89.4 / 102.4 / 304 | 286.3 / 311.3 / 362.9 | 375.7 / 413.7 / 666.9 | redraw 3 (N writes behind (more than N)) |
| 32 | 4 | eager, shared | 27386.5 / 29525.5 / 44634.9 | 0.3 / 0.5 / 0.9 | 27386.8 / 29526 / 44635.8 | already 12 |
| 32 | 4 | eager, unshared | 31684.1 / 36678.1 / 40224.2 | 0.2 / 0.3 / 3.7 | 31684.3 / 36681.8 / 40224.5 | already 12 |
| 32 | 4 | on demand, shared | 108 / 110.4 / 331.8 | 958.9 / 1032.7 / 1340.1 | 1069.3 / 1140.7 / 1671.9 | redraw 12 (N writes behind (more than N)) |
| 32 | 4 | on demand, unshared | 89.4 / 102.4 / 304 | 960.8 / 1051.4 / 1222 | 1050.2 / 1153.8 / 1526 | redraw 12 (N writes behind (more than N)) |
