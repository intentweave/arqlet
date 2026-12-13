# Overview: carried partition switch with clusters made now (#255)

PROVISIONAL: the machine was shared and loaded (`uptime` before the runs: load averages 24.6 / 55 / 32 at the
baseline, 60 / 40 / 46 at the final run; other agents were building). The movement and root-radius numbers are
deterministic (any machine and thread count gives the same); no times were taken.

Machine: Apple M3, macOS 26.0, rustc 1.99.0, Node 24.21.0. Base revision `d4176bc4` (main) plus the change of this
branch. Build: `cargo build --profile fast -p arqlet-runtime --bin layout-command --features query --locked`.
Graphs and driver as in `overview-partition-switch-20261128.md`: `benchmarks/overview/generate.py --seed 1`, 3 000 nodes
(SHA-256 `a7f32ccd…`) and 10 000 nodes (`2fe8e1c6…`); `node benchmarks/overview/partition-switch.mjs <layout-command>
<graphs>`. The baseline rerun on `d4176bc4` reproduces the 20261128 numbers.

## What was there, what changed

The issue's first option (start a cluster made now at the centre of its members' old places) is what `carry` already
did: a container without an entry starts at the area-weighted centre of what it holds. The clusters of a new group still
started almost on one point, because their members come from all over A's drawing, and the nodes inside each cluster
started at those scattered places, so every cluster had to be pulled together from across the drawing at temperature
0.3.

Changes (behind `start.carry` only):

1. a node inside a cluster made now is not carried: the cluster is arranged as without a start (its disc still starts
   at the centre of its members);
2. a container that holds carried clusters made now settles at temperature 1 (`CLUSTER_ALPHA`) instead of 0.3.

## Regrouped, `communities: 40`, carried

Median / 90th percentile / largest move in percent of A's root radius, then the root radius as a multiple of A's.

| Variant | 3 000 nodes | 10 000 nodes |
|---|---|---|
| no `start` (fresh) | 95.8 / 157.4 / 208.4, 1.454 | 116.2 / 175.3 / 234.9, 1.622 |
| before (centroid starts, 0.3) | 88.6 / 124.7 / 196.8, 1.688 | 113.9 / 177.9 / 255.5, 2.241 |
| temperature 1 for every carried container | 75.8 / 120.9 / 198.9, 1.444 | 96.0 / 144.4 / 227.2, 1.739 |
| spread: clusters on a spiral around the group's centre (0.3) | 101.7 / 171.6 / 238.4, 1.810 | 119.9 / 186.1 / 279.0, 2.419 |
| nodes in clusters placed anew (0.3) | 77.5 / 115.0 / 182.3, 1.479 | 100.9 / 138.4 / 226.8, 1.797 |
| spread and placed anew (0.3) | 83.3 / 149.4 / 216.2, 1.454 | 99.4 / 159.0 / 240.6, 1.892 |
| spread, placed anew, temperature 1 | 88.2 / 157.8 / 220.8, 1.487 | 108.9 / 173.0 / 245.4, 1.758 |
| **placed anew, temperature 1 (built)** | 77.4 / 122.8 / 201.7, 1.455 | 92.7 / 137.5 / 216.5, 1.681 |

The variants with spread, temperature 1 and the first "placed anew" were experiments (environment variables in a
throw-away build, temperature 1 applied to every carried container); only the last row is the code of this branch,
where temperature 1 applies only to a container that holds clusters made now. Spreading the starts was worse than
the centroids at both sizes, so it is not built. Temperature 1 alone and placing the nodes anew alone each help; the two
together give the best movement. At 10 000 nodes the largest move (216.5) and the median (92.7) are below a fresh
layout's (234.9, 116.2); the root disc (1.681) is 4 % above a fresh layout's (1.622) and far below the old 2.241. At
3 000 nodes the largest move is 201.7 against 208.4 fresh and the root disc equals it (1.455 against 1.454).

## Everything else, and validity

All other rows of the driver (shared, renamed, regrouped with `communities: 0`, merge, split; no `start`, `start.nodes`,
carried; both graphs) are identical to the baseline run in every field except the milliseconds: 38 rows compared, only
the two carried `communities: 40` rows differ. Every answer, before and after, is valid (no overlaps, every disc inside
its parent's). Reference, regrouped with `communities: 0`, carried: 3 000 nodes 43.1 / 72.3 / 115.1, 0.678; 10 000
nodes 49.3 / 88.5 / 137.9, 0.768 (an undivided partition, so not a like-for-like target; it still moves least).

Raw lines: `overview-carry-clusters-20261213.jsonl` (the final run of the driver).
