# Reads in parallel on one session (#767)

Machine: Apple M3, 8 cores, macOS (Darwin 27.2), heavily shared: load average 58 to 84 on the 8 cores during the runs. Wall time is
therefore inflated and uneven; CPU time (user + system of the whole process, `process.cpuUsage`) is given beside it. Instructions
retired were not collected for this run.
Build: `node packages/node/build.mjs --features query` (release, thin LTO), revision `d223d798` (origin/main) plus the #767 working tree.
Native Node adapter, libuv pool and read threads at their defaults (`ARQLET_READ_THREADS` = max(16, 4 x cores) = 32).
Graph: 180,000 nodes / 399,600 edges (`benchmarks/parallel-reads.mjs`, seed 7), bounded import (`limit: 400`), `scene: false`.
Driver: `node benchmarks/parallel-reads.mjs --nodes 180000 --reads 8 --reps 5`; raw lines in `parallel-reads-20261214.jsonl`.

8 reads of one session, each kind: sent one after the other (`serial`: what a session did for `exportRows` and `diffRows` before
this change, since they ran alone and made every read wait) and sent all at once (`parallel`). The two alternate within a repetition,
5 repetitions, answers compared byte for byte with a serial run (no difference). 0 reads took the exclusive way.

| reads (8 of a kind) | serial wall ms, median (range) | parallel wall ms, median (range) | wall ratio | serial CPU ms (median) | parallel CPU ms (median) |
|---|---|---|---|---|---|
| query | 2599.3 (2393.4 to 5320.9) | 2243.6 (2110.8 to 2391.9) | 1.16x | 2304 | 7562 |
| queryWalk | 1.5 (1.4 to 1.6) | 0.7 (0.6 to 0.8) | 2.14x | 2 | 2 |
| exportRows | 123.0 (121.4 to 147.5) | 89.1 (81.9 to 110.7) | 1.38x | 122 | 437 |
| diffRows | 525.9 (428.5 to 542.6) | 187.0 (152.3 to 197.0) | 2.81x | 527 | 836 |

`query` is a pass over all edges (out-degree of every node); `queryWalk` is a walk of up to 6 hops from one node (about a
millisecond, no gain to show). `query` was already parallel before this change (#353): its row is the reference for what the loaded
machine allows. `exportRows` and `diffRows` are the reads this change moves from serial to shared.

What the data shows, and what it does not: at this load, 8 concurrent full-pass reads finish 1.2 to 2.8 times sooner than one after
the other, far below 8x, and the CPU time of the parallel runs is 1.6 to 3.3 times that of the serial ones (the cores are shared with
a load of 60 to 80, and the reads share memory bandwidth). The result says the reads run at the same time and answer the same bytes;
it does not say how they scale on an idle machine, which was not available. Repeat on an idle machine before quoting a speedup.
