# Patch into a large layered view: where the time goes (#257, analysis, no code change)

Date: 2026-12-03. Machine: Apple M3, 16 GB, macOS (Darwin 25.0.0), load average 2.3 to 9 during the runs (another agent
active). Build: `cargo build --profile fast --locked` (not release), commit 9624c89, `layout-command --sessions`, native,
one session. Driver (not committed): `benchmarks/scaling/series.generate(N, 1)` (nested code-like graph), request
`import` with `limit: 10000`, then one `patch` adding one symbol and one edge into an existing file; `timings: true`.
Single runs. The number of drawn nodes was not recorded. These are baseline numbers, not a before/after: nothing was
changed.

`layout` and phase times in ms (the patch request; `total` is within 1 % of `layout`):

| graph N | option | import layout | patch layout | routing | placement | construction | channelGrowth | finalization | plan |
|---|---|---|---|---|---|---|---|---|---|
| 3000 | default | 1942 | 1560 | 789 | 386 | 383 | 180 | 77 | 100 |
| 3000 | `incrementalPatch` | 1917 | 1512 | 769 | 371 | 385 | 174 | 78 | 85 |
| 12000 | `incrementalPatch` | 14963 | 13310 | 5527 | 3744 | 2792 | 868 | 732 | 557 |

With `incrementalPatch` the patch takes the full layout in these views (rule 4 of ADR 0029 B: the root is layered), so the
patch costs about an import (0.8 to 0.9 of it).

Experiment (not kept): rule 4 removed locally, N = 3000, `incrementalPatch`: the patch layout took 157 373 ms, of which
routing 155 216 ms (placement 0.15 ms), against 1 512 ms for the full layout. Continuing a layered area without a route
reuse that fits the layered placement is therefore not a first step; it is two orders of magnitude worse here.
