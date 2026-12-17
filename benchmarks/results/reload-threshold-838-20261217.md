# Apply a delta or reload: where does reloading win? (#838 item 7, ADR 0045 S2), 2026-12-17

Provisional, indicative. Raw lines: `reload-threshold-838-20261217.jsonl`. Driver: `crates/runtime/tests/reload_threshold_bench.rs`
(ignored test; `NODES=n LAYOUT=defer|now RUNS=3 cargo test --release -p arqlet-runtime --test all reload_threshold_bench -- --ignored --nocapture`).

**Setup.** Apple M3 (8 cores, 16 GB), macOS 27.2.1, `cargo test --release` (thin LTO), base `c1e1e39e` (origin/main) plus the branch
`ingest-writer-838`. **The machine was loaded** (other agents building and testing; load average 6.6 over one minute at the end of the
sweep, 51 over fifteen), so the figures are indicative and the 10 000-node `now` rows in particular are noisy. One process per size and
layout mode; per delta size the median of 3 runs.

**What is timed.** *Apply:* `change` with a `patch` on a session that holds the base (imported before, untimed). *Reload:* `import` of the
head graph into a fresh session. Both end in the same rows: `exportRows` of the two sessions is compared in the first run of every
configuration. Not timed: preparing the delta (`diffRows`, `rowsToChange`; the page scan is in `row-page-scan-20261217.md`), the transport,
and the peak memory. `LAYOUT=defer` leaves the drawing out of both (the data path); `LAYOUT=now` draws the bounded view (`limit` 200) in both.

**Graph and delta.** `NODES` nodes (every 50th a container of the next 49), `2 * NODES` edges with random ends, seed 838. A delta of *d*
rows is a quarter relabelled nodes, a quarter removed edges, a quarter added nodes and a quarter added edges (one per new node).

| nodes (rows) | layout | delta rows (share of rows) | apply ms | reload ms | apply / reload |
|---|---|---|---|---|---|
| 10 000 (30 000) | defer | 40 (0.1 %) | 2.9 | 46.8 | 0.06 |
| | | 2 000 (6.7 %) | 5.4 | 48.5 | 0.11 |
| | | 8 000 (27 %) | 15.2 | 45.9 | 0.33 |
| | | 20 000 (67 %) | 34.3 | 56.2 | 0.61 |
| 50 000 (150 000) | defer | 200 (0.1 %) | 17.3 | 347.1 | 0.05 |
| | | 10 000 (6.7 %) | 33.4 | 354.5 | 0.09 |
| | | 40 000 (27 %) | 92.5 | 357.5 | 0.26 |
| | | 100 000 (67 %) | 216.5 | 429.9 | 0.50 |
| 200 000 (600 000) | defer | 800 (0.1 %) | 47.4 | 1536.0 | 0.03 |
| | | 40 000 (6.7 %) | 94.8 | 1241.4 | 0.08 |
| | | 160 000 (27 %) | 258.5 | 1238.9 | 0.21 |
| | | 400 000 (67 %) | 554.7 | 1330.9 | 0.42 |
| 50 000 | now | 200, 10 000, 40 000, 100 000 | 59.8, 72.7, 125.2, 225.2 | 405.8, 357.3, 380.8, 370.9 | 0.15, 0.20, 0.33, 0.61 |
| 200 000 | now | 800, 40 000, 160 000, 400 000 | 75.6, 125.3, 264.7, 518.9 | 1150.6, 1129.8, 1160.6, 1173.0 | 0.07, 0.11, 0.23, 0.44 |

All 30 lines (also the 1 % and 10 % deltas, and 10 000 nodes with `now`) are in the `.jsonl`.

**Reading.** Reload costs about the same whatever the delta (it reads the whole head); apply grows about linearly with the delta. At no
size, delta or layout mode did reload come out cheaper: at two thirds of all rows, apply still costs 0.42 to 0.64 of reload. A crossover
would lie beyond a delta as large as the whole graph, which is no delta. So the engine's cost does not give a crossover; the rule below is a
conservative one, set where the measured advantage is still clear: at two thirds of the rows apply costs 0.42 to 0.64 of reload (reload is 1.6 to 2.4 times dearer), at half of them about 0.5.

**Stated threshold (provisional).** A host applies a delta while it holds **fewer than half of the head's rows** (nodes plus edges); at or
above that it reloads (`import`, or a `build` of the head), which is one pass, needs no base and carries no delta to keep consistent.
Measured from 10 thousand to 200 thousand nodes, this keeps apply at 0.05 to 0.6 of reload's cost; below 7 % of the rows apply is about ten
times cheaper or better. Not measured, and able to move the threshold down: the peak memory of apply (a base plus the change log), the cost
of making the delta (`diffRows`, `rowsToChange`) and of sending it, deltas with large property payloads, and a head whose full drawing the
delta invalidates (the `now` rows draw a bounded view of 200 only).
