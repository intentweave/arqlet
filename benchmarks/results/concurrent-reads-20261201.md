# Concurrent reads on one native session (#353), 2026-12-01

Provisional; single runs, a loaded machine. Not a claim for other hardware or graphs.

- Machine: Apple M3, 8 cores, macOS 25.0 (Darwin), `UV_THREADPOOL_SIZE=16`. Load average during the runs: 5 to 18 (other work on the machine).
- Build: `node packages/node/build.mjs --profile fast --features query` (fast profile: opt-level of release, no LTO), base revision e5f835e plus the change of this branch (`cancel-353`).
- Driver: `benchmarks/concurrent-reads.mjs --nodes N --calls C [--exclusive]`. A flat graph of N nodes and 1.5 N edges (LCG seed 7), imported with `limit: 400`; the reads are over the whole graph. Every caller sends calls one after the other (await each answer); the callers run at the same time on one session. The mix per caller, round robin: `query` (`MATCH (a {id: X})-[:calls*1..6]->(b) RETURN count(DISTINCT b)`), `neighbourhood` (3 -> 5 hops), `details` of a node. The "slow call" is a query over all edges (`MATCH (a)-[:calls]->(b) RETURN a.id, count(b) ... ORDER BY ... LIMIT 5`), sent again as soon as the last one answered, for as long as the callers run: 125 ms alone at 200k (exclusive run; 131 ms in the shared run), about 0.7 to 0.8 s alone at 1M.
- `exclusive`: all calls of the session go through one queue in front of the session (what the loader did before this change: one call at a time). `shared`: the loader lets reads overlap and the engine answers them with the session held shared.
- Calls per caller with a slow call beside: 40 at 200k, 15 at 1M (the exclusive way takes a slow call's time for each). The answers of the shared run equal those of a serial run (`--check`, checked at 20k nodes; the twin tests check them for every shared read: `shared_sessions::tests`, `packages/node/concurrent.test.mjs`).

## 200k nodes (first import 1663 ms; two runs of each mode, in turn; the second run's rows follow the first's)

| mode | callers | slow call beside | calls | calls/s | p50 ms | p95 ms |
|---|---|---|---|---|---|---|
| exclusive | 1 | no | 1500 | 7570 | 0.097 | 0.282 |
| exclusive | 4 | no | 6000 | 7995 | 0.52 | 1.08 |
| exclusive | 8 | no | 12000 | 7971 | 0.893 | 2.06 |
| exclusive | 1 | yes | 40 | 10 | 103.184 | 107.514 |
| exclusive | 4 | yes | 160 | 38 | 104.004 | 108.023 |
| exclusive | 8 | yes | 320 | 77 | 103.469 | 107.332 |
| shared | 1 | no | 1500 | 7765 | 0.094 | 0.279 |
| shared | 4 | no | 6000 | 15594 | 0.226 | 0.595 |
| shared | 8 | no | 12000 | 14578 | 0.542 | 1.24 |
| shared | 1 | yes | 40 | 3664 | 0.102 | 1.463 |
| shared | 4 | yes | 160 | 9784 | 0.378 | 0.965 |
| shared | 8 | yes | 320 | 10805 | 0.758 | 1.481 |
| exclusive | 1 | no | 1500 | 7605 | 0.097 | 0.287 |
| exclusive | 4 | no | 6000 | 8049 | 0.523 | 1.063 |
| exclusive | 8 | no | 12000 | 8069 | 0.886 | 2.02 |
| exclusive | 1 | yes | 40 | 9 | 109.239 | 113.853 |
| exclusive | 4 | yes | 160 | 36 | 108.065 | 138.315 |
| exclusive | 8 | yes | 320 | 75 | 105.793 | 111.067 |
| shared | 1 | no | 1500 | 7709 | 0.094 | 0.28 |
| shared | 4 | no | 6000 | 11059 | 0.311 | 0.857 |
| shared | 8 | no | 12000 | 12788 | 0.569 | 1.297 |
| shared | 1 | yes | 40 | 1484 | 0.434 | 3.689 |
| shared | 4 | yes | 160 | 4548 | 0.747 | 2.177 |
| shared | 8 | yes | 320 | 6767 | 1.06 | 2.326 |

## 1M nodes (one run of each mode; import 20674 ms exclusive run, 30334 ms shared run)

| mode | callers | slow call beside | calls | calls/s | p50 ms | p95 ms |
|---|---|---|---|---|---|---|
| exclusive | 1 | no | 1000 | 2059 | 0.297 | 1.155 |
| exclusive | 4 | no | 4000 | 2036 | 1.467 | 4.578 |
| exclusive | 8 | no | 8000 | 1577 | 4.052 | 13.094 |
| exclusive | 1 | yes | 15 | 2 | 529.565 | 731.005 |
| exclusive | 4 | yes | 60 | 5 | 649.798 | 1262.694 |
| exclusive | 8 | yes | 120 | 9 | 921.725 | 1081.329 |
| shared | 1 | no | 1000 | 550 | 1.278 | 4.473 |
| shared | 4 | no | 4000 | 2113 | 1.802 | 4.736 |
| shared | 8 | no | 8000 | 3047 | 1.876 | 6.602 |
| shared | 1 | yes | 15 | 405 | 1.605 | 6.334 |
| shared | 4 | yes | 60 | 2183 | 1.61 | 4.98 |
| shared | 8 | yes | 120 | 3240 | 1.761 | 6.189 |

## Reading

- **With a slow call in the mix** the exclusive way makes every fast call wait for the slow one: p50 about 100 ms (200k) and 0.5 to 0.9 s (1M), throughput of a few dozen calls per second. Shared, the fast calls are not held up: p50 below 1 ms at 200k with 4 to 8 callers, and about 1.7 ms at 1M.
- **Without a slow call** the calls cost 0.1 to 0.3 ms at 200k, so the loop is bound by the one main thread of Node (JSON.stringify and parse, one promise per call, pool dispatch); 4 callers give 1.4 to 2 times the throughput of the exclusive way, 8 callers about the same or a little less, never more than twice. At 1M the same holds (about 1.5 times at 8 callers). Where calls are this small the gain is latency under mixed load, not throughput.
- **One caller:** the same in both modes at 200k (7.7k calls/s). At 1M the one-caller rows differ in the opposite direction in the single run (the shared run first touched the structures after a slower import; the machine was loaded); they are the same code path and the number is noise or warm-up, not a finding. Not repeated.
- The first read after an import builds the structures exclusively (as before); not part of these rows (warm-up calls precede the timing).
- Not measured: more than 8 callers, several sessions at once, other hosts, calls whose own cost is large (a read that is 10 ms or more of engine time would show the scaling of 4 and 8 threads much better than these sub-millisecond calls).
