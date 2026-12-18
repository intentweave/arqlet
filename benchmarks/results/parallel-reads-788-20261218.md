# Parallel reads on one native session (ADR 0057 step 0, #788), 2026-12-18

Machine: Apple M3 (4 performance and 4 efficiency cores), 16 GB, macOS 27.2.1, Node 24.21.0, rustc 1.99.0.
Revision: ba7dff39 (main after #974). Build: `node packages/node/build.mjs --features query` (release).
Command: `node benchmarks/parallel-reads.mjs --nodes N --reads R --reps 5` (3 repetitions at 1M), each run under
`/usr/bin/time -l`. Raw lines: `parallel-reads-788-20261218.jsonl`.

Load: no agents or builds ran beside it. The 1-minute load average was 2.2 before the module build, 10.3 right after it
(the build itself) and fell from there through the runs (9.7, 9.1, 8.3, 6.7, 5.1, 3.9, 3.2 at the start of each 1M and
180k run); 3.3 after. Treat the first runs as on a busier machine than the last.

Medians, milliseconds; R reads sent one after the other (serial) or all at once (parallel); CPU time is the whole process.

| Nodes | Read | R | Serial wall | Parallel wall | Serial CPU | Parallel CPU | CPU parallel / serial |
|---:|---|---:|---:|---:|---:|---:|---:|
| 180k | query | 2 | 302.5 | 295.5 | 302.5 | 585.1 | 1.93 |
| 180k | query | 4 | 608.4 | 658.2 | 608.5 | 2553.4 | 4.20 |
| 180k | query | 8 | 1326.6 | 1827.5 | 1326.7 | 10115.6 | 7.62 |
| 180k | exportRows | 4 | 31.9 | 28.6 | 31.8 | 113.7 | 3.58 |
| 180k | exportRows | 8 | 63.9 | 58.0 | 64.0 | 232.0 | 3.62 |
| 180k | diffRows | 4 | 154.5 | 65.2 | 154.5 | 259.4 | 1.68 |
| 180k | diffRows | 8 | 313.5 | 132.1 | 313.6 | 528.0 | 1.68 |
| 1M | query | 2 | 1191.2 | 818.3 | 1191.3 | 1616.4 | 1.36 |
| 1M | query | 4 | 2389.7 | 1151.5 | 2389.8 | 4435.1 | 1.86 |
| 1M | query | 8 | 4886.5 | 2908.9 | 4886.4 | 17188.4 | 3.52 |
| 1M | exportRows | 4 | 138.9 | 84.1 | 128.9 | 281.5 | 2.18 |
| 1M | exportRows | 8 | 250.6 | 156.2 | 246.2 | 529.4 | 2.15 |
| 1M | diffRows | 4 | 848.7 | 305.6 | 848.8 | 1144.3 | 1.35 |
| 1M | diffRows | 8 | 1666.0 | 575.6 | 1665.7 | 2261.4 | 1.36 |

With one read, serial and parallel are the same (ratio 0.99 to 1.01). Answers of both settings are identical (the script
compares them). Whole runs under `/usr/bin/time -l` (both settings, all kinds, all repetitions): instructions retired
55.4 G (180k, R 1), 85.6 G (2), 141.5 G (4), 251.5 G (8); 383.4 G, 439.7 G, 540.9 G, 741.8 G at 1M. Peak memory
footprint 0.87 to 1.30 GB at 180k, 5.2 to 8.6 GB at 1M.

## Reading

- `diffRows` and `exportRows` gain from parallel reads: wall time 2.1 to 2.9 times shorter at R 4 and 8 for `diffRows`,
  1.1 to 1.7 for `exportRows`, at 1.35 to 3.6 times the CPU time.
- `query` (a pass over all edges) does not: at 180k with 8 readers the parallel wall time is longer than the serial one
  (1.8 s against 1.3 s) at 7.6 times the CPU time; at 1M it is shorter (2.9 s against 4.9 s) at 3.5 times the CPU time.
- Not settled: why CPU time grows faster than the reads. Half the cores are efficiency cores (slower per instruction,
  which alone gives up to about 2 at R 8); the rest points at contention (allocator, memory bandwidth or shared
  structures of the query executor). The instruction counts cover both settings together, so they cannot separate the
  two. Next: instructions per setting (one process per setting) and a profile of `query` at R 8.
