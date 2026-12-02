# Cost of the cancel check on a long query (#353, 2026-12-01)

What `arqlet_query::Limits::stop` (asked every 1024 steps of the executor) costs a query that runs several million steps.

## Setup

- Driver: `crates/runtime/tests/cancel_overhead_bench.rs` (ignored by default):
  `CO_RUNS=15 cargo test --release --locked -p arqlet-runtime --features query --test all cancel_overhead_bench -- --ignored --nocapture`
- Graph: seeded, 3000 nodes, 4500 edges (as `packages/node/concurrent.test.mjs`); query `MATCH (a)-[*1..6]-(b) RETURN count(b)`,
  3 312 110 rows of the expansion, about 7.8 million executor steps.
- Three forms, interleaved 15 times each after one warm-up, p50 in ms; the three answers were equal in every run:
  `none` (no stop function: one test of an `Option` per step), `idle` (`guard::stopped`, no flag installed: what a host
  without cancel runs), `armed` (`guard::stopped` inside `guard::scope` of a flag nobody sets: a host with an `AbortSignal`).
- Machine: Apple M3, 8 CPUs, macOS (Darwin 25.0.0), rustc 1.99.0, `--release` profile (thin LTO), base revision `d21789f` plus
  the working tree of this change (uncommitted at the time).
- Load: the machine was busy with other work (load averages 14.29 16.33 13.52 on 8 CPUs when the run ended). Treat the figures
  as noisy.

## Result

| form | p50 | against `none` |
| --- | ---: | ---: |
| none | 360.1 ms | |
| idle | 344.1 ms | -4.4% |
| armed | 348.0 ms | -3.4% |

The check costs less than the noise of this run: the forms with the check were not slower (their negative difference is
noise, not a speedup; `none` ran first in each round). The call is one thread-local read per 1024 steps (about 7 600 calls in
this query). Not measured: an idle machine, other query shapes (the check is in `tick` and `tick_each`, which every operator
of the executor goes through), and the cost to the other reads (`Steps::spend` adds one comparison per node looked at).
