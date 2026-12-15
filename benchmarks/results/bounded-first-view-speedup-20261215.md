# Bounded first view: two exact speedups (#310)

Provisional. Same input as `bounded-first-view-20261215.md` (`benchmarks/bounded-first-view.mjs`, `import`, `limit: 1000`,
seed 1, one thread), `target/fast/layout-command`, Apple M-series, 8 cores / 16 GB, shared: the 1-minute load was 11 to 48
during the runs, so the figures are user CPU and instructions retired (`/usr/bin/time -l`), before and after run one after
the other from the same input file. Before: origin/main at `7e8dd448`; after: the same plus this change.

| source nodes | user s before | user s after | instructions before | instructions after | response (cksum) |
|---|---|---|---|---|---|
| 20k | 4.11 | 4.11 | 42.9 G | 41.9 G (-2.2 %) | identical |
| 80k | 15.99 | 16.36 | 172.7 G | 162.7 G (-5.8 %) | identical |
| 160k | 44.98 | 32.81 | 435.1 G | 389.2 G (-10.6 %) | identical |

Instructions 160k / 80k: 2.52 before, 2.39 after. The user seconds are noisy under this load (contention); the instruction
counts are the evidence. FNV-1a of the response: 80k `daa16c1dba1d49f8`, 160k `c7ef01f4102e787e`, as in the earlier file.

## What was ranked (a `sample` of the whole run at 160k, inclusive samples of the main thread, 41.9k in all)

`hierarchy_order` 8.2k (20 %; `Model::descend` 4.0k self+callees, 2.1k of it self, `Model::crossings` 1.5k), `dependent_order`
5.7k (13.5 %; in it a timing of the phases at 160k: build of the n x n matrix 4.5 s, greedy order 4.3 s, sifting 10.8 s, wall,
for channels of up to 11,751 changes with 23 % nonzero entries), `pair_dependencies_all` 2.5k (6 %), `joint::assign` 2.4k,
`continuity::assign` 1.6k (linear).

## Changes

- `hierarchy_order::Model::descend`: `EdgePlaces::place` was a linear scan per edge, and the fallback a scan over all of a
  far container's lists per edge. Now one index by edge (first entry wins, as the scan) per far container and neighbour.
- `constructive::dependent_order`, sifting: a change is looked at again only if a change with a nonzero `swap` entry
  (the others add 0 to every prefix sum) moved since it was last looked at; the first round looks at all. The decision and
  the place depend only on the order of that change and of those partners.

## Not done (would change output or need a larger rewrite)

- The three n x n passes of `dependent_order` (matrix, greedy, sifting) stay quadratic: an output-sensitive version needs
  a sweep over the geometric predicate (cost is nonzero only for a lane inside a span, or within `track`) with the
  greedy and sifting driven from sparse rows; exact, but a rewrite.
- `pair_dependencies_all` is the fallback of the sweep when the candidates are not far fewer than the pairs (dense
  channels); a dense channel stays quadratic by definition of its output (the dependency list).
- Bounding or aggregating the routes entering the view (direction 2 of the issue, behind an option) removes the cause.
