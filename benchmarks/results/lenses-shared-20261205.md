# Lens views that share the graph (#376): memory and first overview, 2026-12-05

Provisional; single runs, not a claim for other hardware or graphs. Synthetic data only.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0). `UV_THREADPOOL_SIZE=16`. **Load average at the runs: 10 to 16** (other work on the machine), so times are inflated and noisy; the memory figures are the live heap and do not depend on the load.
- Build: `node packages/node/build.mjs --profile fast` (optimisation level of release, no LTO), branch `lenses-shared-376` on origin/main e108c87.
- Driver: `benchmarks/lenses-as-views.mjs --graph FILE [--memory-only]` (the `--memory-only` flag is new: it stops after the lens views' first overviews; raw lines in `lenses-shared-20261205-*.jsonl`).
- Data and lenses as in `lenses-as-views-20261204.md`: the leaves of a `benchmarks/generate.py` graph, three lenses (`containers`, `hashed`, `blocks`), overview options `{communities: 0}`, one thread.
  100k: `benchmarks/datasets/synthetic-100k.json` (100 000 nodes, 290 522 edges). 500k: `synthetic(500000, seed 14)` from `generate.py`, written outside the repository
  (500 000 nodes, 1 452 843 edges).
- Memory is the live heap of the native module (its counting allocator, a `memory` request on a probe session), as a difference.

## 1. Baseline (before the shared hierarchy, origin/main e108c87)

| nodes | source | + 1 lens view laid out | + 3 lens views laid out | per lens view (containers / hashed / blocks) | first overview (containers / hashed / blocks) |
|---|---|---|---|---|---|
| 100k | 108.1 MB | 118.7 MB (110%) | 316.4 MB (293%) | 118.7 / 97.1 / 100.6 MB | 7.7 / 17.5 / 15.7 s |
| 500k | 530 MB | 592.6 MB (112%) | 1570.9 MB (296%) | 592.6 / 478.1 / 500.2 MB | 41.5 / 132.4 / 81.4 s |

An open lens view that has not laid out holds 0 MB. Each laid-out lens view costs about as much as the source, at both sizes (the 100k lines reproduce `lenses-as-views-20261204.md`).
