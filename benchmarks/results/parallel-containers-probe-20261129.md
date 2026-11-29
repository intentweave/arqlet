# Probe: how much of a toggle, reveal, patch and import is independent per container (#272, 2026-11-29)

Step 1 of #272 only. No engine change, no parallel code. Result: the shares are small, and nothing was built (see the end).

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared and heavily loaded**: other agents built and ran tests
  during every run (1-minute load 5 to 15, up to 29 during a build). Absolute times are inflated, the 1M reveal and patch above
  all. The rows say the load. Trust the shares and the 300k and 1M-with-communities rows (load 5 to 10); do not read the loaded 1M
  rows as costs. One repetition each, no medians: a probe, not a measurement of cost.
- **Revision:** `93b619f` (origin/main) plus the instrumentation in `parallel-containers-probe-20261129.patch` (timers around
  `place`, around `container_clusters` and around the two `realize_plan` calls, written to a file named by `ARQ_PROBE`). Release
  build, thin LTO. The baseline binary without it gave the same phase timings.
- **Graphs, driver:** the files of [throughput-1m-20261128.md](throughput-1m-20261128.md) (same seed and SHA-256), session driver
  `benchmarks/scaling/throughput.py` (new option `--communities N`: the first view's `communities`). Raw rows:
  `parallel-containers-probe-20261129-{300k,1m,300k-communities,1m-communities}.jsonl`. The independent span of `place`:
  `benchmarks/scaling/place_sim.py` over the probe file.

## (c) Community detection per container

The default first view (`levelOfDetail` 1000/3000) divides a container into communities only above 1000 children
(`budget_communities`). The generated graphs have at most 400 children per container, so **community detection does not run at all**
on import, toggle, reveal or patch of the benchmark's view (0 `container_clusters` calls). With `communities: 120` (the user-visible
setting; the files' symbols divide) the sum of all Louvain calls:

| nodes | containers divided | import (s) | Louvain, all containers (ms) | longest container (ms) | share of the import | small patch |
|---|---|---|---|---|---|---|
| 300 000 | 303 | 3.3 | 41 | 2.2 | 1.2 % | 0 containers |
| 1 000 000 | 1 091 | 10.0 | 123 | 0.9 | 1.2 % | 6 containers, 1 ms |

At 4 threads the most this could save is 0.03 s at 300k and 0.09 s at 1M, on an import that takes 3 and 10 s. Toggle and reveal
do not detect communities (the structure is kept). A patch detects them only in the containers it changes (1 to 6, 1 ms).
The "community detection about 40 % of the structure" in the 1M baseline is the hierarchy build (`overview::hierarchy`) that
runs even when no container is divided, not Louvain; it is one pass over the whole graph and not independent per container.

## (a) Layout of sibling containers (`place`)

`place` is timed per area (inclusive); the span with p threads is computed by scheduling the children of every area on p workers
(greedy, in order) and adding the area's own time (`place_sim.py`). It is the **ideal**: no thread cost, and every sibling subtree
assumed free of the shared state `place` threads through its recursion (boxes, plans, ordering memo, counters, capacity seeds).
The view is the bounded first view (about 1 000 boxes); `place` runs twice per layout (two placement passes), the times are the sum
of both. ms.

| nodes | message | `place` (1 thread) | p2 | p4 | p8 | saved at p4 | layout phase `placement` / `total` |
|---|---|---|---|---|---|---|---|
| 300 000 | toggle-open | 270 | 167 | 127 | 109 | 143 (53 %) | 431 / 1 158 |
| 300 000 | reveal | 260 | 161 | 126 | 112 | 133 | 380 / 1 099 |
| 300 000 | patch-small | 262 | 164 | 125 | 111 | 137 | 376 / 1 196 |
| 300 000 | import | 259 | 164 | 125 | 110 | 135 | (no timings) |
| 1 000 000 (load 10 to 13) | toggle-open | 688 | 600 | 535 | 535 | 153 (22 %) | 1 055 / 3 887 |
| 1 000 000 | toggle-close | 561 | 480 | 480 | 480 | 80 | 833 / 2 483 |
| 1 000 000 | reveal | 1 383 | 1 120 | 1 070 | 1 070 | 313 | 2 500 / 5 399 |
| 1 000 000 | patch-small | 1 246 | 1 101 | 1 097 | 1 097 | 149 | 1 744 / 6 596 |
| 1 000 000 | import (timed) | 492 | 427 | 426 | 426 | 66 | 725 / 12 037 |

At 300k, 30 top-level containers share the work and the span halves. At 1M the root area's own time is about half of `place`
(0.24 to 0.75 s: its ordering and structure over its 56 children) and two or three subtrees hold nearly all of the rest, so p4 and
p8 give the same and 8 threads add nothing. Seen as a share of the whole operation: 300k toggle 143 of 1 160 ms (12 %, ideal), 1M
toggle 153 of about 2 400 ms unloaded (6 %, ideal), 1M reveal and patch about 4 to 6 %. Realistically 60 to 80 % of that.

## (b) Routing per independent region

At 300k (toggle-open; patch-small alike), per layout: the single-pass completion runs `realize_plan` twice (channel growth, then
construction).

| part | ms | independent? |
|---|---|---|
| plan (shadow routing over all areas) | 94 | one pass over the whole drawing, no |
| edge preparation, 3 306 edges, twice | 25 + 24 | per edge, yes (pure), 4 % of the toggle |
| channel demand and order, 141 channels, twice | 16 + 14 | per channel, but through the shared session |
| coordination (chains, joint, continuity) | 134 | **no**: an edge's lanes tie its channels together; one coupled system |
| materialization (occupancy in input order) | 10 | sequential by design |

Routes cross containers; nothing here is a region that routes on its own. The only independent piece is the preparation of the
edges (about 50 ms of 1 160 at 300k), which is not per container.

## Conclusion

| candidate | share of the operation, ideal at p4 | cost of building it |
|---|---|---|
| communities per container | 1 % of an import (0.03 s at 300k, 0.09 s at 1M); none of toggle, reveal, patch; none at all in the default view | small |
| sibling containers in `place` | 12 % of a 300k toggle, 6 % of a 1M toggle, 4 to 6 % of a 1M reveal or patch; p8 = p4 at 1M | large: `place` is one 600-line recursion over 16 shared mutable arguments (`boxes`, `plans`, `ordering` memo with `Rc`s in `Run`, counters, seeds); the layout core would need an installed parallel hook, and every merge (memo hits change counters) has to be proven byte-identical |
| routing regions | 4 % (edge preparation), the rest coupled | large |

The estimate in the issue (-0.3 to -0.9 s per toggle or patch, -1 to -2 s per import) is not reached by this data: a toggle at 1M
costs 2.4 s of which 1.5 s is layout, and the independent part of that layout is about 0.15 s at best; the import's structure
spends no time in per-container Louvain on this view. Nothing was built.

What would change this: a view with several large containers laid out bottom-up at once (organic, radial or tree areas, which
are the containers whose layout takes the longest and are independent by construction; the benchmark view has none, its areas are
layered and part of one single-pass completion), or a graph whose containers have thousands of children each divided at
`communities` 120. Neither is measured here; the instrumentation patch applies to the same revision to measure them.
