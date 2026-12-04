# Layout on demand and shared staging (#366, step 2; synthetic, provisional)

Date 2026-12-04. Harness: `benchmarks/view-layout-on-demand.mjs` (raw rows: `view-layout-on-demand-20261204-code-10000.jsonl` and `-code-100000.jsonl`, with `.table.md` beside them).

- **Machine**: Apple M3, 8 cores, 16 GiB, macOS (Darwin 25.0.0), Node 24.21.0. **The machine was loaded by other work during both runs** (load average 7 to 11 on 8 cores at
  start and end, see the run records below): absolute times are higher and noisier than on an idle machine; compare rows within a table, not with other runs.
- **Revision**: `fb9e6ae` (branch `view-layout-on-demand-366`, on `view-catchup-patch-366`), plus the harness edit that adds `--writes` and leaves out the eager 1-view rows (the 10k run used the harness before that edit; its eager 1-view rows are left out below, see Setup).
- **Build**: native module, `node packages/node/build.mjs --profile release`, default engine and options.
- **Data**: `benchmarks/datasets/code-10000.json`, `code-100000.json` (`generate.py`, synthetic), views of 1000 nodes (500 for `half`); no other data.
- **Setup**: four sources on the same graph, one per combination: eager (`layoutOn: "write"`) or on demand (`layoutOn: "draw"`), staging shared (default) or not (`openSource(graph, {sharedStaging: false})`).
  Each has four views of `catchUp: "patch"` (the configurations of `view-catchup.mjs`); "1 view" is the first, "4 views" all four. The same writes go to all four sources (a label change of a drawn
  symbol, a new symbol, an edge to it), K of them, then one `layout` request per view (no scene). `write` = the K writes together; `read` = the requests to the N views (on demand: the catch-up).
  **For eager views the layouts are inside `write` and all four views are open, so only the 4-view rows are shown for eager** (an eager "1 view" row would be the same number). Repetitions: 3 at 10k, 2 at 100k (min / median / max; with 2 the median is the larger value).
  In every repetition the scene of the first view is compared between shared and unshared staging of the same mode: byte-identical every time (the harness stops otherwise).

## What was there before (read from the code and the tests)

A write to the source never laid a view out; each view caught up on the first request of any kind that reached it (even `descriptor`, `memory`, `query`), the writes behind as one catch-up. So the
on-demand cost structure existed (it is now named `layoutOn: "request"`, the default); new are the eager option, the draw-only mode, the explicit old-drawing answer and the shared staging.

## code-10000 (10 000 nodes, 15 205 edges)

| writes | views | combination | write ms | read ms | total ms | paths of the views |
|---|---|---|---|---|---|---|
| 1 | 1 | on demand, shared | 3.7 / 3.8 / 4.1 | 314.1 / 342.3 / 387.8 | 318.2 / 346.1 / 391.5 | patch 3 |
| 1 | 1 | on demand, unshared | 3.6 / 6.4 / 7.4 | 279 / 357.2 / 395.6 | 282.6 / 363.6 / 403 | patch 3 |
| 1 | 4 | eager, shared | 1180.3 / 1195.4 / 1305.2 | 0.5 / 0.6 / 0.7 | 1180.9 / 1195.9 / 1305.9 | already 12 |
| 1 | 4 | eager, unshared | 1206 / 1215.8 / 1340.5 | 0.3 / 0.4 / 0.5 | 1206.5 / 1216.1 / 1340.9 | already 12 |
| 1 | 4 | on demand, shared | 3.7 / 3.8 / 4.1 | 1063 / 1186.3 / 1314.9 | 1067.1 / 1190.1 / 1318.6 | patch 12 |
| 1 | 4 | on demand, unshared | 3.6 / 6.4 / 7.4 | 1102.9 / 1228.7 / 1371.3 | 1106.5 / 1235.1 / 1378.7 | patch 12 |
| 8 | 1 | on demand, shared | 21.8 / 22 / 47.3 | 245.7 / 250.7 / 354.8 | 267.7 / 272.5 / 402.1 | patch 3 |
| 8 | 1 | on demand, unshared | 23.9 / 25.2 / 69.9 | 276.5 / 281.8 / 398.8 | 300.4 / 307 / 468.7 | patch 3 |
| 8 | 4 | eager, shared | 7016.7 / 8071 / 9474 | 0.2 / 0.3 / 0.5 | 7017 / 8071.2 / 9474.5 | already 12 |
| 8 | 4 | eager, unshared | 6821.8 / 7122.8 / 9934.6 | 0.2 / 0.3 / 0.4 | 6822 / 7123.1 / 9935 | already 12 |
| 8 | 4 | on demand, shared | 21.8 / 22 / 47.3 | 854.5 / 878 / 1225.6 | 876.3 / 900 / 1272.9 | patch 12 |
| 8 | 4 | on demand, unshared | 23.9 / 25.2 / 69.9 | 946 / 1008.9 / 1392.2 | 969.9 / 1034.1 / 1462.1 | patch 12 |
| 32 | 1 | on demand, shared | 108 / 110.4 / 331.8 | 286.7 / 303.7 / 474.3 | 397.1 / 411.7 / 806.1 | redraw 3 (more than 16 writes behind) |
| 32 | 1 | on demand, unshared | 89.4 / 102.4 / 304 | 286.3 / 311.3 / 362.9 | 375.7 / 413.7 / 666.9 | redraw 3 (more than 16 writes behind) |
| 32 | 4 | eager, shared | 27386.5 / 29525.5 / 44634.9 | 0.3 / 0.5 / 0.9 | 27386.8 / 29526 / 44635.8 | already 12 |
| 32 | 4 | eager, unshared | 31684.1 / 36678.1 / 40224.2 | 0.2 / 0.3 / 3.7 | 31684.3 / 36681.8 / 40224.5 | already 12 |
| 32 | 4 | on demand, shared | 108 / 110.4 / 331.8 | 958.9 / 1032.7 / 1340.1 | 1069.3 / 1140.7 / 1671.9 | redraw 12 (more than 16 writes behind) |
| 32 | 4 | on demand, unshared | 89.4 / 102.4 / 304 | 960.8 / 1051.4 / 1222 | 1050.2 / 1153.8 / 1526 | redraw 12 (more than 16 writes behind) |

Run record: `{"loadAvgAtStart":[10.9,7.85,6.68],"loadAvgAtEnd":[11.4,8.84,7.33],"revision":"fb9e6ae (working tree with changes)"}`.

## code-100000 (100 000 nodes, 151 865 edges)

| writes | views | combination | write ms | read ms | total ms | paths of the views |
|---|---|---|---|---|---|---|
| 1 | 1 | on demand, shared | 28.3 / 30.2 / 30.2 | 481.3 / 1161.4 / 1161.4 | 511.5 / 1189.7 / 1189.7 | redraw 1, patch 1 (guard: the patched drawing had routes through nodes) |
| 1 | 1 | on demand, unshared | 27.9 / 32.5 / 32.5 | 518.5 / 1178.9 / 1178.9 | 551 / 1206.8 / 1206.8 | redraw 1, patch 1 (same guard) |
| 1 | 4 | eager, shared | 1728.7 / 3110.3 / 3110.3 | 0.2 / 0.2 / 0.2 | 1728.9 / 3110.5 / 3110.5 | already 8 |
| 1 | 4 | eager, unshared | 1788.8 / 3244.8 / 3244.8 | 0.2 / 0.2 / 0.2 | 1789 / 3245 / 3245 | already 8 |
| 1 | 4 | on demand, shared | 28.3 / 30.2 / 30.2 | 1616 / 3080.9 / 3080.9 | 1646.2 / 3109.2 / 3109.2 | redraw 3, patch 5 (same guard) |
| 1 | 4 | on demand, unshared | 27.9 / 32.5 / 32.5 | 1775.9 / 3176.6 / 3176.6 | 1808.4 / 3204.5 / 3204.5 | redraw 3, patch 5 (same guard) |
| 8 | 1 | on demand, shared | 285.8 / 305.3 / 305.3 | 697.5 / 705.3 / 705.3 | 983.3 / 1010.6 / 1010.6 | redraw 2 (staging bound, see below) |
| 8 | 1 | on demand, unshared | 282.5 / 283.5 / 283.5 | 701.3 / 703.2 / 703.2 | 983.8 / 986.7 / 986.7 | redraw 2 (staging bound) |
| 8 | 4 | eager, shared | 11775.8 / 11819.2 / 11819.2 | 0.2 / 0.3 / 0.3 | 11776.1 / 11819.4 / 11819.4 | already 8 |
| 8 | 4 | eager, unshared | 12881.3 / 12923.6 / 12923.6 | 0.2 / 0.2 / 0.2 | 12881.5 / 12923.8 / 12923.8 | already 8 |
| 8 | 4 | on demand, shared | 285.8 / 305.3 / 305.3 | 2010.6 / 2018.7 / 2018.7 | 2304.5 / 2315.9 / 2315.9 | redraw 8 (staging bound) |
| 8 | 4 | on demand, unshared | 282.5 / 283.5 / 283.5 | 2019.9 / 2024.1 / 2024.1 | 2302.4 / 2307.6 / 2307.6 | redraw 8 (staging bound) |
| 32 | 1 | on demand, shared | 1287 / 1565 / 1565 | 770.7 / 802.4 / 802.4 | 2057.7 / 2367.4 / 2367.4 | redraw 2 (more than 16 writes behind) |
| 32 | 1 | on demand, unshared | 1317.2 / 1335.1 / 1335.1 | 769.2 / 796.5 / 796.5 | 2086.4 / 2131.6 / 2131.6 | redraw 2 (more than 16 writes behind) |
| 32 | 4 | eager, shared | 51587.3 / 54815.5 / 54815.5 | 0.2 / 0.5 / 0.5 | 51587.8 / 54815.7 / 54815.7 | already 8 |
| 32 | 4 | eager, unshared | 55754 / 58681.2 / 58681.2 | 0.2 / 0.3 / 0.3 | 55754.3 / 58681.4 / 58681.4 | already 8 |
| 32 | 4 | on demand, shared | 1287 / 1565 / 1565 | 2204.3 / 2337.6 / 2337.6 | 3491.3 / 3902.6 / 3902.6 | redraw 8 (more than 16 writes behind) |
| 32 | 4 | on demand, unshared | 1317.2 / 1335.1 / 1335.1 | 2149.9 / 2328.1 / 2328.1 | 3467.1 / 3663.2 / 3663.2 | redraw 8 (more than 16 writes behind) |

(The path counts are over the repetitions and views: 2 repetitions of 1 view, or of 4 views.) Staging bound: eight writes behind, of which the source kept the staging of four (the newest and three older ones within its 400 000-node budget); the other four would stage 400 000 nodes, more than 300 000.

Run record: `{"loadAvgAtStart":[10.07,8.67,7.29],"loadAvgAtEnd":[6.71,6.74,6.73],"revision":"fb9e6ae (working tree with changes)"}`.

## Reading the numbers

- **On demand against eager.** A write costs the source's own work only (4 ms at 10k, about 30 ms at 100k for one write; 22 ms and 290 ms for eight) and no layout of any view. An eager write pays the layouts of all four open
  views inside it: 1.2 s per write at 10k and 1.7 to 3.1 s at 100k (under load); with K writes about K times that (8 writes: 7 to 8 s at 10k, 12 to 13 s at 100k; 32 writes: 29 to 37 s at 10k, 52 to 59 s at 100k). On demand the same K writes
  cost one catch-up per view when a drawing is first needed: at 10k about 0.9 to 1.0 s for 8 writes and four views against 7 to 8 s eager. The two are not the same work: an eager view has a drawing after every write (and, for K > 1, a different one from the
  coalesced layout), an on-demand view only when it is read; a view that is never drawn costs nothing on demand.
- **Shared against unshared staging.** At 10k the staging is a few milliseconds per write: the differences are inside the noise of a loaded machine (8 writes, four views, on demand: 900 against 1 034 ms median with overlapping ranges; eager 8 writes: 8 071 ms
  shared against 7 123 ms unshared, the other way round). At 100k the eager medians are 3 to 7 % lower when shared (11.8 against 12.9 s for 8 writes, 54.8 against 58.7 s for 32), from two repetitions on a loaded machine: **no firm claim**. The layout of a
  view (300 to 1 000 ms) dominates the roughly 39 ms of a staging. What sharing changes for certain is the rule: at 100 000 nodes the source keeps the newest staging and three older ones, so up to four writes behind need no staging by the view (the old rule
  allowed three by writes times nodes, at 300 000), and eight writes behind still leave four to stage, which is over the bound (the table: redraw). Where the writes are fewer than the kept stagings, the catch-up is a patch whose staging costs nothing.
- One write at 100k: in the repetition with the larger time the guard refused the patched drawing of some views (routes through nodes, as in `view-catchup-patch-20261204.md`) and they redrew; those rows are a mix of patch and redraw.
- Not measured: an idle machine; a source of 1M nodes; views with edits; the cost of a `query` on a behind view.
