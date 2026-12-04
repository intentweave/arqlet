# View catch-up by patch against redraw (#366, step 1; synthetic, provisional)

Date 2026-12-04. Harness: `benchmarks/view-catchup.mjs` (raw rows: `view-catchup-patch-20261204-code-10000.jsonl` and `-code-100000.jsonl`).

- **Machine**: Apple M3, 8 cores, 16 GiB, macOS (Darwin 25.0.0), Node 24.21.0. **The machine was heavily loaded by other work during every run
  (load average 17 to 32 on 8 cores at start and end, see the run record under each table)**, so the absolute times are higher and noisier than
  an idle machine would give; the comparisons are within one run, the two modes interleaved on the same machine state, and the ranges are
  printed (min / median / max of 3 repetitions). Not a result for an idle machine: repeat on one before quoting a figure.
- **Revision**: base `cc152e6` (origin/main) plus the change that adds this file (branch `view-catchup-patch-366`).
- **Build**: native module, `node packages/node/build.mjs --profile release` (cargo `release`, thin LTO), the default engine and the `layout-command` metric.
- **Data**: `benchmarks/datasets/code-10000.json` and `code-100000.json` (`generate.py`, seeded, synthetic code graph: directories, files, symbols, call edges), no other data.
- **Setup**: two sources on the graph, one per catch-up mode, given the same writes (so neither mode profits from the selection the source caches
  for the views after it); four view configurations on each (`default`, `incrementalPatch`, `half` = default at half the limit, `incrementalPatch`
  with `fixedBlocks`), limit 1000 (500 for `half`). `redraw` is the default (`catchUp` omitted), `patch` is `catchUp: "patch"`.
- **Timing**: the first request after the write (`descriptor`, which needs no scene), per view; "4 views" is the four catch-ups one after the other.
  The patch time includes what the patch path does besides the layout: staging the patch on the view's graph, measuring the drawing before
  (once, then kept) and after (the guard), taking the shared graph.
- **Scenarios** (3 repetitions each, in the order small, outside, batch): `small` = one write (a label change of a drawn symbol, a new symbol, an edge to it);
  `batch` = eight such writes, then one catch-up; `outside` = one write that no view draws (a new symbol under a directory no view shows, an edge to a node no view shows).
- **Quality** (the gate of CLAUDE.md for output that differs from the default): after each catch-up the scene of the patch view and of the redraw view
  of the same configuration and revision is measured with the engine's `metrics` op (line-node hits, crossings, bends), plus routes against the edge's
  logical direction, invalid routes and nodes, and the node and route counts. Sums over the 3 repetitions. A patch keeps its selection and a redraw selects
  again, so the two may show different nodes (the node and route columns show where they do).

## Reading the numbers

- A write that changes nothing a view shows (`outside`) costs no layout: 0.1 ms at 10k and 0.2 ms at 100k for one view against 316 ms and 721 ms for the redraw
  (8 ms against 2.2 s for four views at 100k). The patch view keeps its drawing and its selection; the redrawn view selects again.
- One small write that touches the view: the patch takes 0.8 times (10k) and 0.6 to 0.7 times (100k) the redraw's time while it is accepted (medians 250 against 313 ms at 10k;
  430 to 505 against 674 to 726 ms at 100k). At 100k, in one of the three repetitions the guard refused the patched drawing of the three configurations that share the layered root
  (more hard violations than the drawing before: routes through nodes), so those catch-ups paid the patch, the two measurements and the redraw (up to 1 208 ms, against 712 ms
  for the redraw alone): the guard costs time when it fires. Before the guard was in (an earlier run of the same harness), the same patched drawings had 5 routes through nodes
  and 1 invalid route each where the redraw had none.
- Eight writes at once: at 10k the patch is about 0.9 times the redraw (one layout, but eight stagings of the whole graph); at 100k the rule's staging limit (writes times source nodes above 300 000) sends it to a
  redraw with that reason, and the two modes then cost the same (the 4 views' totals differ by under 1 %). Without that limit the patch measured 664 ms against a redraw of 698 ms for one view and 2 416 ms against 2 025 ms for four
  (an earlier run of the same harness, before the limit and the guard were in, one source for both modes and the redraw views first, which makes the redraw numbers include the selection).
- Quality of a patched drawing is not equal to a redrawn one: with the default (layered) views a patch has 13 to 15 % more crossings than the redraw at 10k and 100k
  (small, default configuration: 29 307 against 25 534 at 10k, 63 952 against 56 440 at 100k, 3 repetitions summed: +15 % and +13 %), the same bends within 0.7 %, 0 line-node hits in
  the accepted drawings, no invalid route and no reversed route. The `incrementalPatch` option changes nothing here: the engine declines it on a layered area
  (`incrementalPatch: full layout: the area <root> is layered; an import is cheaper there`, checked on a session with the same view), so a view's patch is a
  warm full layout of the view, and the same for `fixedBlocks`. A drawing that a patch gives is therefore valid but not as good as a fresh one; that is why `catchUp: "patch"`
  stays an option and the default is `redraw`.
- What the numbers do not show: views on a graph the engine lays out locally under `incrementalPatch` (non-layered roots); views with edits (the rule redraws when a write removes
  or changes nodes of the selection); abstracting views (always a redraw); idle-machine timings.

{"event":"run","loadAvgAtStart":[20.78,24.37,23.73],"date":"2026-12-04","revision":"cc152e6 (working tree with changes)","dataset":"code-10000","limit":1000,"reps":3,"node":"v24.21.0","platform":"darwin arm64","cpu":"Apple M3","cpus":8,"memoryGiB":16,"loadAvgAtEnd":[19.42,23.71,23.5],"build":"release (packages/node/build.mjs --profile release)","threadpool":"default"}

### code-10000: 10000 nodes, 15205 edges, views of 1000 nodes (3 repetitions)

| scenario | views | redraw ms (min / median / max) | patch ms (min / median / max) | paths taken by the patch views |
|---|---|---|---|---|
| small (1 write) | 1 | 296.3 / 313.1 / 326.4 | 245.7 / 249.7 / 276.4 | patch 3 |
| small (1 write) | 4 | 1026.9 / 1089.8 / 1108.1 | 850.7 / 860.6 / 950.2 | patch 12 |
| outside (1 write) | 1 | 315.7 / 316.7 / 335.6 | 0.1 / 0.1 / 0.1 | none 3 |
| outside (1 write) | 4 | 1089.3 / 1092.3 / 1103.4 | 1.2 / 1.2 / 1.3 | none 12 |
| batch (8 writes) | 1 | 294.1 / 301.3 / 346.5 | 275.1 / 284.6 / 301.9 | patch 3 |
| batch (8 writes) | 4 | 1016.7 / 1039 / 1297.7 | 991.4 / 994.4 / 1022.9 | patch 12 |

Quality after each catch-up, patch against redraw of the same configuration and revision (sums over the repetitions; hits = line-node hits):

| scenario | configuration | hits redraw / patch | crossings redraw / patch | bends redraw / patch | reversed routes patch | invalid routes patch | nodes redraw / patch | routes redraw / patch |
|---|---|---|---|---|---|---|---|---|
| small | default | 0 / 0 | 25534 / 29307 | 12189 / 12267 | 0 | 0 | 3810 / 3810 | 3627 / 3627 |
| small | incrementalPatch | 0 / 0 | 25534 / 29307 | 12189 / 12267 | 0 | 0 | 3810 / 3810 | 3627 / 3627 |
| small | half | 3 / 0 | 6336 / 7113 | 6015 / 5997 | 0 | 0 | 2040 / 2040 | 1743 / 1743 |
| small | incrementalPatch+fixedBlocks | 0 / 0 | 25534 / 29307 | 12189 / 12267 | 0 | 0 | 3810 / 3810 | 3627 / 3627 |
| outside | default | 0 / 0 | 25560 / 29307 | 12171 / 12267 | 0 | 0 | 3810 / 3810 | 3627 / 3627 |
| outside | incrementalPatch | 0 / 0 | 25560 / 29307 | 12171 / 12267 | 0 | 0 | 3810 / 3810 | 3627 / 3627 |
| outside | half | 3 / 0 | 6336 / 7113 | 6015 / 5997 | 0 | 0 | 2040 / 2040 | 1743 / 1743 |
| outside | incrementalPatch+fixedBlocks | 0 / 0 | 25560 / 29307 | 12171 / 12267 | 0 | 0 | 3810 / 3810 | 3627 / 3627 |
| batch | default | 0 / 0 | 25936 / 29307 | 12085 / 12267 | 0 | 0 | 3806 / 3810 | 3596 / 3627 |
| batch | incrementalPatch | 0 / 0 | 25936 / 29307 | 12085 / 12267 | 0 | 0 | 3806 / 3810 | 3596 / 3627 |
| batch | half | 3 / 0 | 6312 / 7113 | 5967 / 5997 | 0 | 0 | 2040 / 2040 | 1743 / 1743 |
| batch | incrementalPatch+fixedBlocks | 0 / 0 | 25936 / 29307 | 12085 / 12267 | 0 | 0 | 3806 / 3810 | 3596 / 3627 |

{"event":"run","loadAvgAtStart":[19.42,23.71,23.5],"date":"2026-12-04","revision":"cc152e6 (working tree with changes)","dataset":"code-100000","limit":1000,"reps":3,"node":"v24.21.0","platform":"darwin arm64","cpu":"Apple M3","cpus":8,"memoryGiB":16,"loadAvgAtEnd":[17.35,22.64,23.12],"build":"release (packages/node/build.mjs --profile release)","threadpool":"default"}

### code-100000: 100000 nodes, 151865 edges, views of 1000 nodes (3 repetitions)

| scenario | views | redraw ms (min / median / max) | patch ms (min / median / max) | paths taken by the patch views |
|---|---|---|---|---|
| small (1 write) | 1 | 673.7 / 701.5 / 726.5 | 430 / 505.2 / 1208.2 | redraw 1, patch 2 (redraw: the patched drawing has N hard violations (N routes through nodes), the drawing before had N (N)) |
| small (1 write) | 4 | 1926.5 / 2021.8 / 2195.2 | 1500.9 / 1700.6 / 3265.6 | redraw 3, patch 9 (redraw: the patched drawing has N hard violations (N routes through nodes), the drawing before had N (N)) |
| outside (1 write) | 1 | 710.9 / 720.7 / 865.2 | 0.2 / 0.2 / 0.2 | none 3 |
| outside (1 write) | 4 | 2075 / 2159.3 / 2225.7 | 7.7 / 7.9 / 8.3 | none 12 |
| batch (8 writes) | 1 | 691.3 / 709.7 / 712.2 | 692.1 / 705.9 / 728.4 | redraw 3 (redraw: N writes behind on a source of N nodes (the patches would stage N nodes, more than N)) |
| batch (8 writes) | 4 | 2014.9 / 2024.5 / 2033.7 | 2023.3 / 2036.2 / 2082.8 | redraw 12 (redraw: N writes behind on a source of N nodes (the patches would stage N nodes, more than N)) |

Quality after each catch-up, patch against redraw of the same configuration and revision (sums over the repetitions; hits = line-node hits):

| scenario | configuration | hits redraw / patch | crossings redraw / patch | bends redraw / patch | reversed routes patch | invalid routes patch | nodes redraw / patch | routes redraw / patch |
|---|---|---|---|---|---|---|---|---|
| small | default | 0 / 0 | 56440 / 63952 | 13742 / 13732 | 0 | 0 | 5214 / 5214 | 3240 / 3240 |
| small | incrementalPatch | 0 / 0 | 56440 / 63952 | 13742 / 13732 | 0 | 0 | 5214 / 5214 | 3240 / 3240 |
| small | half | 0 / 0 | 18983 / 20178 | 5988 / 5988 | 0 | 0 | 2987 / 2988 | 1617 / 1617 |
| small | incrementalPatch+fixedBlocks | 0 / 0 | 56440 / 63952 | 13742 / 13732 | 0 | 0 | 5214 / 5214 | 3240 / 3240 |
| outside | default | 0 / 0 | 57156 / 65256 | 13632 / 13596 | 0 | 0 | 5214 / 5214 | 3240 / 3240 |
| outside | incrementalPatch | 0 / 0 | 57156 / 65256 | 13632 / 13596 | 0 | 0 | 5214 / 5214 | 3240 / 3240 |
| outside | half | 0 / 0 | 19107 / 20178 | 6144 / 5988 | 0 | 0 | 2985 / 2988 | 1617 / 1617 |
| outside | incrementalPatch+fixedBlocks | 0 / 0 | 57156 / 65256 | 13632 / 13596 | 0 | 0 | 5214 / 5214 | 3240 / 3240 |
| batch | default | 0 / 0 | 53901 / 53901 | 13626 / 13626 | 0 | 0 | 5211 / 5211 | 3238 / 3238 |
| batch | incrementalPatch | 0 / 0 | 53901 / 53901 | 13626 / 13626 | 0 | 0 | 5211 / 5211 | 3238 / 3238 |
| batch | half | 0 / 0 | 17448 / 17448 | 5966 / 5966 | 0 | 0 | 2978 / 2978 | 1617 / 1617 |
| batch | incrementalPatch+fixedBlocks | 0 / 0 | 53901 / 53901 | 13626 / 13626 | 0 | 0 | 5211 / 5211 | 3238 / 3238 |
