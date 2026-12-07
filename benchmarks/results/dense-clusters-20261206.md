# Dense clusters divided again: the first view at 500k to 1M (#469), 2026-12-06

Machine: Apple M3 (8 cores, 16 GB), macOS, **lightly loaded** (1-minute load average 5 to 8 during the runs; other work was running, so times
are upper bounds). rustc 1.99.0. Build: `--release` `dense_view`, one sample each (`lay`, the import of the graph alone with `timings`), so the
times are single runs, not medians. Source: `synthetic:N` of the drivers (seed 1; 231 nodes per package; 4,329 packages at 1M).
Before: origin/main `ac3e986` built in a separate tree; after: this change on top of it. Driver: `tmp` script over
`dense_view lay synthetic:N OPTIONS 1 LABEL` with `auto` = `{"levelOfDetail":{"detail":"auto"}}` and `bind` =
`{"levelOfDetail":{"nodes":1000,"edges":3000,"edgesBindCommunities":true}}`.

## Change

A cluster Louvain makes in a container is divided again when the links between its members (pairs, as opening it would draw them)
exceed `communityLinks`, which the search sets to the `edges` budget (`edgesBindCommunities`) or to the routes the target allows
(`detail: auto`); the new clusters are nested in it and divided again by the same rule until each holds at most that many links or
Louvain finds no community of 8 members. It depends only on the container's members and links, so it is the same for every threshold the
search tries, and the search's skip of a candidate that divides the same containers (#466) stays exact. The width of a cluster is not
a trigger (only its links), see open points in the issue.

## Results (before: base, after: new)

| run | boxes | routes | communities | hubRefs | estimate ms | layout ms | import total ms | wall ms | crossings | bends |
|---|---|---|---|---|---|---|---|---|---|---|
| base-auto-100000 | 321 | 1011 | 16 | 46 | 237 | 196 | - | - | 13785 | 3082 |
| new-auto-100000 | 321 | 1011 | 16 | 46 | 237 | 193 | 986 | 1130 | 13785 | 3082 |
| new-bind-100000 | 559 | 3000 | - | - | - | 703 | 1134 | 1299 | 68997 | 9814 |
| base-auto-500000 | 751 | 1000 | 7 | 57 | 240 | 209 | 4757 | 5563 | 7892 | 2438 |
| new-auto-500000 | 315 | 1039 | 76 | 17 | 249 | 167 | 4126 | 4797 | 11675 | 2920 |
| base-bind-500000 | 434 | 3000 | - | - | - | 1253 | 3804 | 4707 | 295423 | 10132 |
| new-bind-500000 | 961 | 3000 | - | - | - | 1176 | 3356 | 4092 | 268648 | 9474 |
| base-auto-700000 | 390 | 1040 | 7 | 17 | 250 | 307 | 9450 | 10614 | 36127 | 3096 |
| new-auto-700000 | 354 | 1013 | 93 | 44 | 239 | 131 | 8460 | 9411 | 2334 | 2668 |
| base-bind-700000 | 943 | 3000 | - | - | - | 1147 | 4671 | 5704 | 244586 | 9418 |
| new-bind-700000 | 553 | 3000 | - | - | - | 909 | 4142 | 5113 | 246354 | 9754 |
| base-auto-1000000 | **5** | **10** | 5 | 0 | 1 | 2 | 6003 | 7325 | 1 | 24 |
| new-auto-1000000 | **301** | **1037** | 76 | 20 | 248 | 179 | 9829 | 11159 | 16081 | 3012 |
| base-bind-1000000 | **5** | **10** | - | - | - | 1 | 4814 | 6183 | 1 | 24 |
| new-bind-1000000 | **879** | **3000** | - | - | - | 635 | 6182 | 7574 | 54509 | 8766 |

(The 100k base `auto` row is a single earlier run of the same build, its total time not recorded; the 100k `bind` base is the 559 boxes and
3,000 routes of `detail-1m-20261206.md`.)
`lineNodeHits` is 0 in every run.

## Reading

- 1M: the first view is no longer 5 boxes and 10 routes but 301 boxes and 1,037 routes (`auto`, estimate 248 ms of 250, layout 0.18 s) and
  879 boxes and 3,000 routes (`bind`), the picture of 500k and 700k. Import 9.8 s against 6.0 s (`auto`; the search prepares more candidates
  now that the first one no longer fits) and 6.2 s against 4.8 s (`bind`).
- 100k: unchanged (its clusters of at most 63 packages hold fewer links than the budget).
- 500k and 700k change: the clusters of about 460 to 650 packages each hold more links than the budget, so they are divided (7 clusters to 76
  and 93 communities in all). The first view is within the same budgets but another picture: `auto` 751 to 315 boxes at 500k (crossings
  7,892 to 11,675), 390 to 354 at 700k (crossings 36,127 to 2,334); `bind` 434 to 961 at 500k, 943 to 553 at 700k. Not a monotone gain in
  boxes, since the budgets (routes) are what binds and the communities chosen are different.
- Default path: release `bench` (`benchmark-timings`), the 15 views of `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4 (`--limit 100 --reps 1 --threads 1,4`): `fingerprint_compare.py` says `summary: identical 14, input changed 1` (`layerweave-code`, the known dataset drift). The default path never sets `communityLinks`.
- Tests: `division_clusters::` (4), `search_cost::dense_clusters_divided_again_keep_the_skip_exact` (linear search against the skip, byte for byte, with nested clusters), `arqlet_layout::overview` unit test; workspace tests in the `fast` profile, the new tests also in debug; e2e 23 of 23.
