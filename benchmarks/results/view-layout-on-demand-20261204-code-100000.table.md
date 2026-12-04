{"event":"run","loadAvgAtStart":[10.07,8.67,7.29],"date":"2026-12-04","revision":"fb9e6ae (working tree with changes)","dataset":"code-100000","limit":1000,"reps":2,"node":"v24.21.0","platform":"darwin arm64","cpu":"Apple M3","cpus":8,"memoryGiB":16,"loadAvgAtEnd":[6.71,6.74,6.73],"build":"release (packages/node/build.mjs --profile release)","threadpool":"default"}

### code-100000: 100000 nodes, 151865 edges, views of 1000 nodes (2 repetitions)

Milliseconds, min / median / max of the repetitions. write = K writes together (eager views are laid out inside it); read = one `layout` request to each of the N views (on demand: the catch-up); total = write + read.

| writes | views | combination | write ms | read ms | total ms | paths of the views |
|---|---|---|---|---|---|---|
| 1 | 1 | on demand, shared | 28.3 / 30.2 / 30.2 | 481.3 / 1161.4 / 1161.4 | 511.5 / 1189.7 / 1189.7 | redraw 1, patch 1 (the patched drawing has N hard violations (N routes through nodes), the drawing before had N (N)) |
| 1 | 1 | on demand, unshared | 27.9 / 32.5 / 32.5 | 518.5 / 1178.9 / 1178.9 | 551 / 1206.8 / 1206.8 | redraw 1, patch 1 (the patched drawing has N hard violations (N routes through nodes), the drawing before had N (N)) |
| 1 | 4 | eager, shared | 1728.7 / 3110.3 / 3110.3 | 0.2 / 0.2 / 0.2 | 1728.9 / 3110.5 / 3110.5 | already 8 |
| 1 | 4 | eager, unshared | 1788.8 / 3244.8 / 3244.8 | 0.2 / 0.2 / 0.2 | 1789 / 3245 / 3245 | already 8 |
| 1 | 4 | on demand, shared | 28.3 / 30.2 / 30.2 | 1616 / 3080.9 / 3080.9 | 1646.2 / 3109.2 / 3109.2 | redraw 3, patch 5 (the patched drawing has N hard violations (N routes through nodes), the drawing before had N (N)) |
| 1 | 4 | on demand, unshared | 27.9 / 32.5 / 32.5 | 1775.9 / 3176.6 / 3176.6 | 1808.4 / 3204.5 / 3204.5 | redraw 3, patch 5 (the patched drawing has N hard violations (N routes through nodes), the drawing before had N (N)) |
| 8 | 1 | on demand, shared | 285.8 / 305.3 / 305.3 | 697.5 / 705.3 / 705.3 | 983.3 / 1010.6 / 1010.6 | redraw 2 (N of N writes behind are not staged by the source, on a source of N nodes (the patches would stage N nodes, more than N)) |
| 8 | 1 | on demand, unshared | 282.5 / 283.5 / 283.5 | 701.3 / 703.2 / 703.2 | 983.8 / 986.7 / 986.7 | redraw 2 (N of N writes behind are not staged by the source, on a source of N nodes (the patches would stage N nodes, more than N)) |
| 8 | 4 | eager, shared | 11775.8 / 11819.2 / 11819.2 | 0.2 / 0.3 / 0.3 | 11776.1 / 11819.4 / 11819.4 | already 8 |
| 8 | 4 | eager, unshared | 12881.3 / 12923.6 / 12923.6 | 0.2 / 0.2 / 0.2 | 12881.5 / 12923.8 / 12923.8 | already 8 |
| 8 | 4 | on demand, shared | 285.8 / 305.3 / 305.3 | 2010.6 / 2018.7 / 2018.7 | 2304.5 / 2315.9 / 2315.9 | redraw 8 (N of N writes behind are not staged by the source, on a source of N nodes (the patches would stage N nodes, more than N)) |
| 8 | 4 | on demand, unshared | 282.5 / 283.5 / 283.5 | 2019.9 / 2024.1 / 2024.1 | 2302.4 / 2307.6 / 2307.6 | redraw 8 (N of N writes behind are not staged by the source, on a source of N nodes (the patches would stage N nodes, more than N)) |
| 32 | 1 | on demand, shared | 1287 / 1565 / 1565 | 770.7 / 802.4 / 802.4 | 2057.7 / 2367.4 / 2367.4 | redraw 2 (N writes behind (more than N)) |
| 32 | 1 | on demand, unshared | 1317.2 / 1335.1 / 1335.1 | 769.2 / 796.5 / 796.5 | 2086.4 / 2131.6 / 2131.6 | redraw 2 (N writes behind (more than N)) |
| 32 | 4 | eager, shared | 51587.3 / 54815.5 / 54815.5 | 0.2 / 0.5 / 0.5 | 51587.8 / 54815.7 / 54815.7 | already 8 |
| 32 | 4 | eager, unshared | 55754 / 58681.2 / 58681.2 | 0.2 / 0.3 / 0.3 | 55754.3 / 58681.4 / 58681.4 | already 8 |
| 32 | 4 | on demand, shared | 1287 / 1565 / 1565 | 2204.3 / 2337.6 / 2337.6 | 3491.3 / 3902.6 / 3902.6 | redraw 8 (N writes behind (more than N)) |
| 32 | 4 | on demand, unshared | 1317.2 / 1335.1 / 1335.1 | 2149.9 / 2328.1 / 2328.1 | 3467.1 / 3663.2 / 3663.2 | redraw 8 (N writes behind (more than N)) |
