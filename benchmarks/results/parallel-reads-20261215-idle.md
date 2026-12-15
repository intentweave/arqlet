# Reads in parallel on one session, idle machine (#788 step 0)

Machine: Apple M3, 8 cores (4 performance, 4 efficiency), macOS 27.2.1. No agents or builds running; the sweep started after ten
one-minute checks with a 1-minute load average below 5 and no `cargo`/`rustc` process. Load during the sweep: 1.6 to 3.0 (logged per
run). Build: `node packages/node/build.mjs --features query` (release, thin LTO), revision `b1db4942` (origin/main).
Graph: `benchmarks/parallel-reads.mjs` (seed 7), 180,000 nodes / 399,600 edges and 1,000,000 nodes / 2,220,000 edges, bounded
import (`limit: 400`), `scene: false`. Driver: `node benchmarks/parallel-reads.mjs --nodes N --reads R --reps 5` for R in 1, 2, 4, 8;
raw lines in `parallel-reads-20261215-idle.jsonl`. Read threads at the default (`ARQLET_READ_THREADS` = 32) unless stated.

Medians of 5 repetitions. `speed` = serial wall / parallel wall; `cpu×` = parallel CPU / serial CPU (user + system, whole process).

```
   nodes kind         R     serW     parW  speed   serCPU   parCPU  cpuX
  180000 diffRows     1     35.9     35.9   1.00     35.9     35.9  1.00
  180000 diffRows     2     74.9     46.5   1.61     74.8     92.6  1.24
  180000 diffRows     4    153.7     61.6   2.50    153.7    244.5  1.59
  180000 diffRows     8    304.4    126.6   2.40    305.5    958.4  3.14
  180000 exportRows   1      7.2      7.1   1.01      7.2      7.1  0.99
  180000 exportRows   2     15.6     13.6   1.15     15.7     27.2  1.73
  180000 exportRows   4     30.6     25.7   1.19     30.7    102.1  3.33
  180000 exportRows   8     61.8     70.5   0.88     61.9    527.3  8.52
  180000 query        1    151.4    151.4   1.00    151.4    151.4  1.00
  180000 query        2    309.6    316.1   0.98    309.6    621.9  2.01
  180000 query        4    626.0    557.4   1.12    626.0   2211.7  3.53
  180000 query        8   1258.1   1876.4   0.67   1258.2  14558.8 11.57
  180000 queryWalk    1      0.1      0.1   1.00      0.1      0.2  2.00
  180000 queryWalk    2      0.1      0.1   1.00      0.1      0.3  3.00
  180000 queryWalk    4      0.2      0.3   0.67      0.3      1.0  3.33
  180000 queryWalk    8      0.4      0.8   0.50      0.5      5.8 11.60
 1000000 diffRows     1    215.8    215.8   1.00    215.7    215.8  1.00
 1000000 diffRows     2    431.5    248.2   1.74    428.9    483.1  1.13
 1000000 diffRows     4    833.0    275.9   3.02    833.1   1078.9  1.30
 1000000 diffRows     8   1694.7    525.3   3.23   1694.8   3767.7  2.22
 1000000 exportRows   1     29.4     29.4   1.00     29.4     29.4  1.00
 1000000 exportRows   2     64.5     42.4   1.52     62.6     83.3  1.33
 1000000 exportRows   4    122.9     88.8   1.38    121.0    277.2  2.29
 1000000 exportRows   8    262.7    154.6   1.70    252.5    727.8  2.88
 1000000 query        1    754.2    758.6   0.99    754.2    758.6  1.01
 1000000 query        2   1531.9   1027.5   1.49   1532.0   2038.4  1.33
 1000000 query        4   3078.2   1266.7   2.43   3078.3   4921.0  1.60
 1000000 query        8   6172.2   2829.0   2.18   6168.6  21106.7  3.42
 1000000 queryWalk    1      0.1      0.1   1.00      0.1      0.2  2.00
 1000000 queryWalk    2      0.2      0.2   1.00      0.2      0.4  2.00
 1000000 queryWalk    4      0.5      0.3   1.67      0.5      1.2  2.40
 1000000 queryWalk    8      0.9      0.9   1.00      0.9      6.2  6.89
```

Instructions retired per process run (`/usr/bin/time -l`, the whole run: import plus all kinds, serial and parallel), 180k: 56 G
(R = 1), 86 G (2), 142 G (4), 253 G (8); 1M: 414 G, 499 G, 660 G, 982 G. They grow linearly with the number of reads, while the
CPU time of the parallel `query` at R = 8 is 11.6 times the serial one: the extra CPU time is not extra work.

## Read threads (180k, 8 reads, 3 repetitions, medians)

```
  query       serW   1291.3 parW   1134.6 serCPU   1291.4 parCPU   4488.3
  queryWalk   serW      0.5 parW      0.5 serCPU      0.6 parCPU      2.0
  exportRows  serW     63.3 parW     51.7 serCPU     63.3 parCPU    206.0
  diffRows    serW    312.4 parW    124.8 serCPU    312.5 parCPU    498.9
  query       serW   1290.9 parW   1873.0 serCPU   1291.0 parCPU  14304.6
  queryWalk   serW      0.5 parW      0.7 serCPU      0.6 parCPU      4.8
  exportRows  serW     64.5 parW     71.5 serCPU     64.5 parCPU    516.7
  diffRows    serW    313.8 parW    118.0 serCPU    314.2 parCPU    784.6
  query       serW   1292.1 parW   1878.7 serCPU   1292.2 parCPU  14366.5
  queryWalk   serW      0.5 parW      0.8 serCPU      0.6 parCPU      5.5
  exportRows  serW     61.5 parW     69.1 serCPU     61.6 parCPU    513.8
  diffRows    serW    309.3 parW    128.6 serCPU    309.5 parCPU    985.1
```

## What this shows

- The 1.6 to 3.3× CPU of the #787 measurement was not caused by load alone: on an idle machine it is the same or larger at 8 readers.
- It is not lock contention in the engine: a `sample` profile of 8 parallel `query` reads shows the busy threads in the executor
  (`aggregate`, `Value` clone and drop, `node_property`) and the allocator (13 % of busy samples, `libsystem_malloc`), with no spinning; the idle
  read threads wait on condition variables.
- It is the number of reads running at once beyond the performance cores. With 4 read threads, 8 `query` reads finish in 1135 ms
  (CPU 4488 ms); with 8 or 32 threads in 1873 ms (CPU 14 300 ms), slower than one after the other (1291 ms). `diffRows` scales
  (2.5 to 3.2× at 8 readers); `exportRows` and `query` do not beyond 4 readers (memory-bound work on the efficiency cores and the
  shared caches).
- Up to 4 readers, parallel reads help on the 1M graph: `query` 2.4×, `diffRows` 3.0×, `exportRows` 1.4×.

Consequence for #788: run at most as many heavy reads at once as there are performance cores (a cap on the read threads that run
full passes, or a lower default for `ARQLET_READ_THREADS` for them; short reads such as `queryWalk` are not affected), then step 1.
