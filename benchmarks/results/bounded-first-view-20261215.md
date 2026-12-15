# Bounded first view: where the superlinear time is (#310, direction 1)

Provisional. Engine at `7e8dd448` (0.17.0 line), `target/fast/layout-command`, `node benchmarks/bounded-first-view.mjs`
(synthetic: containers of ten, 1.3 edges per leaf, seed 1, `import`, `limit: 1000`, `scene: false`, one thread).
Machine: Apple M-series, 8 cores / 16 GB, shared; the 1-minute load was 15 to 50 during the runs, so times are CPU time of
the process (`/usr/bin/time -l`, user) and are indicative only (contention inflates them).

| source nodes | user CPU s | response bytes | FNV-1a of the response |
|---|---|---|---|
| 20k | 4.8 | 20949151 | ebf4f5298958293f |
| 40k | 9.8 | - | - |
| 80k | 19.1 | 66184895 | daa16c1dba1d49f8 |
| 160k | 50.8 | 148069451 | c7ef01f4102e787e |

User CPU is linear up to 80k (about 0.24 ms per source node) and grows by 2.7x from 80k to 160k.

## Finding

`continuity::assign` is no longer the superlinear part at this revision: it was indexed in ee3d60ac and 36d47a49 (#310),
and a `sample` of the whole run (same input at 80k and 160k, top-of-stack counts) shows it at 0.9x from 80k to 160k
(linear). Two further changes tried in it (failure flags by edge rank in `solve`, a per-channel set of edge ranks instead of the
scan `c.assignments.iter().any(..)`) left the 80k CPU time unchanged (19.8 s against 19.1 s, response byte-identical) and
were dropped.

What grows faster than the source (samples at 160k against 80k; the sample counts are wall time of the main thread):

| function | 160k / 80k |
|---|---|
| `constructive::dependent_order` (n x n cost matrix, greedy order, up to 8 sifting rounds, per channel) | 3.8x |
| `abstract_routing::pair_dependencies_all` (pair loop of a channel; the sweep falls back to it) | 4.4x |
| `hierarchy_order::Model::descend` | 9.7x |
| `hierarchy_order::hierarchical_sweep_margin` | 6 -> 1005 samples |
| `hierarchy_order::Model::crossings`, `sweep`, `place` | 3.9x, 4.2x, 5.2x |
| `abstract_routing::channel` | 3.1x |

The common cause is the channels of the view's outer area: the routes entering the view grow linearly with the source, so
the busiest channels hold thousands of changes and the pairwise algorithms (quadratic in a channel's changes) dominate.
A pure speedup of these to near-linear needs an output-sensitive replacement of each (not a lookup fix); not done here.
Direction 2 of the issue (bound or aggregate the entering edges behind an option) removes the cause.
