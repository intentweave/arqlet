# Overview: the containment lens mode, first picture and focus at 200k and 1M (#530, provisional)

Driver: `crates/runtime/examples/overview_floor.rs` with the new modes `containment` and `communities` (the existing `asis` is the third
reference), `NODES 2000 2` (`nodeBudget: 2000`, two `focus` repeats); an engine session given the graph, native `fast` build (target/fast, no
LTO), one thread. Raw lines: `lens-containment-20261210.jsonl` (a `run` line per process with the load before it, wall time, peak resident
set and instructions retired from `/usr/bin/time -l`, then one line per request with its marks).

Note: these runs used the budget threshold (`nodeBudget: 2000`, `options: {containment: true}`), which this change replaces with `containment: {split: 2000}`. The `overview_floor` example maps the budget to `split`, so a rerun is equivalent.

Modes (all on the same graph, `nodeBudget: 2000`):

- `containment`: `options: {containment: true}`: the hierarchy is the containment; communities only in a container with more than 2000 children.
- `communities`: `options: {}`: the default, containers with more than 120 children are divided into communities.
- `asis`: `options: {communities: 0}`: the containment and nothing else (the reference of section 11 of ADR 0034).

Data: the synthetic graph of `overview_floor` (three container levels, leaves about 20 per lowest container, 1.5 edges per node, fixed seed),
200,000 and 1,000,000 nodes. "tree only": every container has at most 100 children, except the top level (100 at 200k, 500 at 1M).
"oversized 5000+500" (`OVERSIZED=5000,500`): the first 5000 leaves stand directly under the top container `c0-0` (above the budget of 2000)
and the next 500 under `c0-1` (above 120, below 2000). Synthetic data only.

Machine: Apple M3, 8 cores, 16 GB, macOS (arm64). Revision: `28f86f42` (the base `origin/overview-index-513`) plus the working tree of this
change (the results file was written before the commit; the code measured is the commit that carries this file).

**The machine was not idle.** Load average (1 minute) before each run is in the table, 9 to 14 on 8 cores (other agents were building and
testing). Every cell is one run, no repeats. **Wall times differ by a factor of two between runs that did the same work** (1M, tree only:
the `containment` first picture took 6.7 s and `asis` 3.6 s, with 123.4 G and 118.2 G instructions retired; the `asis` run of the oversized graph took 7.1 s
for 120.7 G) and cannot be compared between modes. Only **instructions retired**, which do not depend on the load but count the whole process
(graph build, the four requests), say anything, and only about size: they are a check that a mode does not do more work, not a phase cost.

## Result

| nodes | graph | mode | load before | first picture ms | of which hierarchy | focus #1 ms | focus #2 ms | hierarchy in focus #1 | shown | instructions retired | peak RSS MB |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 200k | tree only | containment | 14.23 | 501 | 95 | 264 | 253 | 94 | 2000 | 24.9 G | 1268 |
| 200k | tree only | communities | 14.23 | 584 | 163 | 303 | 296 | 135 | 2000 | 26.1 G | 1261 |
| 200k | tree only | asis | 14.23 | 1002 | 251 | 474 | 518 | 158 | 2000 | 24.9 G | 1278 |
| 200k | oversized 5000+500 | containment | 13.57 | 1070 | 307 | 388 | 322 | 176 | 2000 | 26.1 G | 1274 |
| 200k | oversized 5000+500 | communities | 12.96 | 859 | 148 | 534 | 472 | 247 | 2000 | 26.1 G | 1280 |
| 200k | oversized 5000+500 | asis | 12.96 | 1082 | 236 | 475 | 496 | 196 | 2000 | 25.0 G | 1268 |
| 1000k | tree only | containment | 13.29 | 6704 | 1973 | 3339 | 2785 | 1431 | 2000 | 123.4 G | 2499 |
| 1000k | tree only | communities | 14.21 | 3250 | 1232 | 1806 | 1735 | 741 | 1998 | 126.4 G | 4928 |
| 1000k | tree only | asis | 12.56 | 3587 | 991 | 1771 | 1710 | 826 | 2000 | 118.2 G | 4949 |
| 1000k | oversized 5000+500 | containment | 11.02 | 4040 | 1447 | 2094 | 2082 | 1140 | 2000 | 123.2 G | 4516 |
| 1000k | oversized 5000+500 | communities | 9.24 | 3794 | 1418 | 3781 | 3332 | 1233 | 1998 | 127.2 G | 4519 |
| 1000k | oversized 5000+500 | asis | 9.71 | 7056 | 1951 | 3965 | 3916 | 1785 | 2000 | 120.7 G | 2668 |

## What this shows, and what it does not

- Containment mode costs about the same work as the as-is containment: 24.9 against 24.9 G (200k, tree only), 123.4 against 118.2 G (1M; 4 %,
  not investigated further), and 26.1 against 25.0 G (200k, oversized),
  123.2 against 120.7 G (1M, oversized; the communities of the 5000-children container are the difference).
- With the default `communities` the 1M tree is divided at its top level (500 roots, above 120): 1998 shown nodes instead of 2000; the containment mode leaves the 500 tops as they are. In the oversized graph only `c0-0` (above the budget) gets communities in
  the containment mode, `c0-1` (500 children) keeps its children; the default divides both.
- The first picture and the focus at 1M are in the seconds range here (first picture 4.0 to 6.7 s, focus 2.1 to 3.3 s of wall time), but under a
  load of 9 to 14 no wall-time difference between the modes is shown, in either direction. The hierarchy part of a focus (0.8 to 1.8 s) is
  the same for all three modes, as it was in `overview-index-20261210.md`: it is the places path (`clusters_by_id_within`) and the answer,
  not the choice of communities. No speed-up or slow-down of the mode is claimed.
- Peak resident set sizes (2.5 to 4.9 GB at 1M) differ by a factor of two between runs of the same work and are not read here.
- Not measured: WASM, a quiet machine, real graphs (the synthetic one has no structure that communities would find; Louvain runs on random links),
  repeats, the mixed case at several budgets.
