# Cap on full-pass reads, before and after (#788)

Machine: Apple M3, 8 cores (4 performance), macOS. Build: `node packages/node/build.mjs --features query` (release), revision 3cc4b32a
plus the cap. Graph: `benchmarks/parallel-reads.mjs --nodes 180000 --reads 8 --reps 3` (seed 7). "Before" is `ARQLET_HEAVY_READS=32`
(the cap never binds, which is the behaviour without it); "after" is `ARQLET_HEAVY_READS=4` (the default on this machine, 4
performance cores). The two settings alternated, two rounds each (6 repetitions per row), one process each.

**Load: the machine was shared and heavily loaded** (1-minute load average 49 to 64 during the four runs, other agents building), unlike
the idle sweep. The wall times below are therefore not comparable with the idle file, and a difference between the two settings is
not shown by them. The harness compared every parallel answer with the serial one; no run reported a difference.

```
cap   kind        serW     parW   parCPU
32    query      4144.4   2104.8   5207.4
4     query      4533.6   2806.1   3523.8
32    exportRows  129.4    106.5    492.4
4     exportRows  130.6    107.0    189.4
32    diffRows    503.9    197.8    648.8
4     diffRows    586.5    436.5    600.5
```

What it shows, with that caveat: the cap cuts the parallel CPU time of `query` and `exportRows` (5207 to 3524 ms, 492 to 189 ms),
as the idle sweep predicted. It did not shorten the wall time here: under load 50 or more the cores are not free, so the case the
cap is for (readers beyond the free performance cores) is not what was measured. `diffRows` was slower with the cap (437 against
198 ms): on the idle machine it scaled to 3.2 times at 8 readers, so a cap of 4 gives up some of that. A per-kind cap
is the open question; the figures to decide it need an idle machine (repeat with `ARQLET_HEAVY_READS=2, 4, 8`).

## Second round, with the 250 ms rule (HEAVY_LONG)

The first version held a short `query` behind slow ones (the #553 test failed), so a waiting read now also starts when every running full-pass read has run 250 ms. Re-measured at load 65 to 180 (two runs per setting, medians of 3): cap 32 / cap 4, parallel wall: query 2391 / 2414 ms, exportRows 84 / 88 ms, diffRows 179 / 175 ms. No difference can be read from it; the load is far above the cores. The idle repetition (`ARQLET_HEAVY_READS` 32 against 4) is still to do.

## Idle repeat (2026-12-16)

The idle before/after is in `idle-019-20261216.md` (section "Parallel reads"): at 8 readers the cap cuts `query` wall time by 12 to 26 % and its CPU time by a third to a half, helps `exportRows` and `diffRows` at 180k, and makes `diffRows` at 1M 10 % slower at a third less CPU. At 4 readers the cap does not bind and the results agree.
