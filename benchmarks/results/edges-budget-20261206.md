# The `edges` budget divides a flat level (#460 step 1, 2026-12-06)

Option `levelOfDetail.edgesBindCommunities` (provisional, off). Raw rows: [edges-budget-20261206.jsonl](edges-budget-20261206.jsonl)
(labels below). Driver: `crates/runtime/examples/dense_view.rs` of #459 (`dense_view lay synthetic:N OPTIONS SAMPLES LABEL`), seed 1.

Machine and method: Apple M3 (8 cores), macOS 26, **shared and loaded** (1-minute load 3 to 9 while measuring), rustc 1.99.0,
`cargo build --release` (thin LTO) of origin/main `97aab32` plus this change. The layout is single-threaded. "layout" is
`timings.layout` (the layout alone; median of 3 samples where noted); "wall" is the whole import of the 100k graph (parsing,
structure with communities, first view), which is why it is longer than the layout. Times carry the 2 to 3 times uncertainty of
a loaded machine.

## Before and after on `synthetic:100000` (99,792 nodes, 118,168 edges)

| label | options | boxes | routes | layout | wall | crossings | bends | line-node hits |
|---|---|---|---|---|---|---|---|---|
| before-off-100k | `{nodes 1000, edges 3000}` (1 sample) | 432 | 17,682 | 49.8 s | 51.3 s | 25,338,715 | 68,724 | 0 |
| ref-nodes300-100k | `{nodes 300, edges 3000}` (3) | 299 | 2,034 | 0.43 s | 0.83 s | 53,942 | 6,816 | 0 |
| after-bind-100k | `{nodes 1000, edges 3000, bind}` (3) | 559 | 3,000 | 0.61 s | 1.21 s | 68,997 | 9,814 | 0 |
| after-bind-edgesonly-100k | `{edges 3000, bind}` (3) | 559 | 3,000 | 0.61 s | 1.22 s | 68,997 | 9,814 | 0 |
| after-bind-500k | `{nodes 1000, edges 3000, bind}` (1; 499,884 nodes, 591,920 edges) | 434 | 3,000 | 0.89 s | 3.9 s | 295,423 | 10,132 | 0 |

The 500k view without the option was not run: its top level has about 2,000 packages and some 90,000 routes, and by
T = 1.0e-6 s * R^1.81 of #459 that is hours.

The first view is the divided level with communities opened one by one while the routes stay within 3,000 (hence exactly 3,000
routes, more boxes than the `nodes 300` reference, which stops at 2,034).

## Which budgets bring the view under 250 ms (owner's target, 100k, `bind`, 3 samples)

| label | nodes | edges | boxes | routes | layout | crossings | bends |
|---|---|---|---|---|---|---|---|
| grid-n100-e1000 | 100 | 1000 | 97 | 514 | 0.17 s | 6,171 | 1,620 |
| grid-n100-e1500 | 100 | 1500 | 97 | 514 | 0.16 s | 6,171 | 1,620 |
| grid-n100-e2000 | 100 | 2000 | 97 | 514 | 0.14 s | 6,171 | 1,620 |
| grid-n200-e1000 | 200 | 1000 | 196 | 996 | 0.25 s | 15,816 | 3,140 |
| grid-n200-e1500 | 200 | 1500 | 196 | 1,359 | 0.52 s | 30,082 | 4,542 |
| grid-n200-e2000 | 200 | 2000 | 196 | 1,359 | 0.46 s | 30,082 | 4,542 |
| grid-n300-e1000 | 300 | 1000 | 261 | 1,000 | 0.33 s | 15,816 | 3,140 |
| grid-n300-e1500 | 300 | 1500 | 296 | 1,500 | 0.28 s | 30,097 | 4,848 |
| grid-n300-e2000 | 300 | 2000 | 299 | 2,000 | 0.43 s | 53,938 | 6,736 |
| after-bind-edges1000-100k | 1000 | 1000 | 261 | 1,000 | 0.17 s | 15,816 | 3,140 |

Under about 250 ms: `nodes` 100 with any `edges` from 1,000 (97 boxes, 514 routes, 0.14 to 0.17 s) and `{nodes 1000, edges 1000}`
(261 boxes, 1,000 routes, 0.17 s). `{nodes 200, edges 1000}` is on the line (0.25 s). The same 261 boxes and 1,000 routes took
0.17 s in one run and 0.33 s in another (`nodes 300`), so the load noise is of the order of the margin. With `nodes` 100 the
budget of `edges` does not matter because the top-level communities (97 boxes) are not opened further; 1,359 routes and more
take 0.28 s and up. Every view has 0 line-node hits.

## Boxes alone (the box coefficient of the estimate; 3 samples, `layout`, default options, graph imported without a source)

| boxes | no edges | one edge per two boxes (disjoint pairs) |
|---|---|---|
| 100 | 0.8 ms | 2.3 ms |
| 300 | 2.5 ms | 7.3 ms |
| 1,000 | 8.9 ms | 26.3 ms |
| 2,000 | 22.7 ms | 60.1 ms |

About 9 to 11 µs per box with no edges and 26 to 30 µs per box with one edge per two boxes (labels `box-none-N`, `box-pairs-N`;
flat graphs, 0 crossings). That is more than an order of magnitude under the 0.37 ms per box of the estimate of #459, which was
fitted on dense views where the box term absorbs the crossing-driven cost; for views with few edges per box the box term is
small and the routes decide.

## Byte identity of the default path

Release `bench` with `benchmark-timings`, the 15 views of `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4
(`--limit 100 --reps 1 --threads 1,4`, `benchmarks/datasets` from the main checkout): `fingerprint_compare.py` says
`summary: identical 14, input changed 1`. The one is `layerweave-code`, whose dataset the playground build regenerates (known
drift); the other 14 are identical.

## Design in one paragraph

`budget_communities` (runtime) already set `communities = nodes` when `nodes` is set. With `edgesBindCommunities` and `edges` it
measures candidates: first what `nodes` alone gives (or no division); if that view's drawn edge count (counted by the function
that opens containers, `level_budget_collapse_counted`) is over `edges`, thresholds from just under the widest container,
halved down to 2, are tried; a threshold that divides nothing new is skipped; the first fit (else the fewest edges, the larger
threshold among equals) is stored in the snapshot's `communities`. Communities are the existing Louvain containers named by
their most connected member. Later views keep the stored threshold, and a patch in a view with `communities` is laid out in
full (`localPatch` declines for `communities`), so a changed partition is never drawn from a stale one.

## Second version: candidates measured on the view they make (review of #462)

The first version searched on the whole graph (`structured` + budget count per threshold) and prepared the import again. The
second prepares each candidate as the import does (selection within `limit`, structure, first view) and counts the edges of
that first view; the chosen candidate is the import, nothing is structured again, and a candidate with the partition of the
one before is skipped. Same machine and build (release, loaded M3, `dense_view lay`; rows `v2-*` in
[edges-budget-20261206-v2.jsonl](edges-budget-20261206-v2.jsonl)); the view is unchanged:

| label | boxes | routes | layout | import wall (first version) | import wall (second) | crossings |
|---|---|---|---|---|---|---|
| bind 100k, `{nodes 1000, edges 3000}` | 559 | 3,000 | 0.62 s | 1.21 s | 1.14 s | 68,997 |
| bind 500k, same | 434 | 3,000 | 0.89 s | 3.94 s | 3.48 s | 295,423 |
| no option, `{nodes 300, edges 3000}` 100k | 299 | 2,034 | 0.43 s | | 0.85 s | 53,942 |

The search costs about 0.3 s over the nodes-only import at 100k (the undivided first candidate is prepared once, then the divided one);
I did not run a nodes-only import at 500k. Times carry the load noise of the machine (2 to 3 times).
