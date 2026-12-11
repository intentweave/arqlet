# Overview: threads and the force arrangement of the lowest containers (#565), 2026-12-11

Machine: Apple M3, 8 cores (4 performance, 4 efficiency), macOS (Darwin 27.2.0), Node v24, native module built with `--profile fast` (`target/fast`,
`packages/node`), the same profile for before and after. Revision: origin/main 08be1053 plus the change of this branch ("after"); "before" is
the module built from 08be1053 itself. The machine was heavily loaded by other jobs throughout (load average 4 to 21 at each run, in the table), so
wall times are indicative; the instructions retired (`/usr/bin/time -l`, whole process) are not affected by load.

Workload: `benchmarks/first-overview.mjs --case lens --only-whole --threads T`, the synthetic lens source (three levels of containers, leaves
below, 1.5 edges per node, seed fixed), one `view.overview({})` without `nodeBudget`, in a fresh process. The runs of before and after were
interleaved (before, after, before, after, ...) for every thread count and round.

## What was found

1. The containers of a level are independent (see below), and the runtime already arranged them with `parallel_map` (`crates/runtime/src/overview.rs`,
   `lay_out`, and `arrange_level` with a work budget). `threads` already reached it from a lens view and from a session. So no new parallel path was needed.
2. Why `threads: 4` did not help: the many-body force (`QuadTree::force`, crates/layout/src/organic.rs) allocated a `Vec` for its stack for every
   point and every tick (the quadtree's cell vector still grows per build; this change does not touch it). The arrangement spent a large part of its time in the system allocator
   (a sample of the 4-thread run: most of the time in `force`, `realloc` and `free`), and the allocator serializes the threads. At 40k nodes the
   before build used 11 s of CPU for 3 s of wall at 4 threads (2.7 s of CPU at 1 thread), for the same instruction count.
3. The change: `QuadTree::force_with` takes the walk's stack from the caller, who keeps one per tick. The result is bit for bit the same
   (the same arithmetic in the same order), so the default output is unchanged; the instruction count drops by 38 % at the same time.

## Independence of the containers

Each container's arrangement (`arrange_core`) reads only its members, their radii (set by the levels below, which are finished), the container's links, the
options and the shared read-only `Previous` (start places); it writes only its own `Arrangement`. There is no random seed (the start is a phyllotaxis
spiral in the order of a walk over the links), no cache access (the result cache of #513 is read and written by the session before and after the whole
layout, never inside), and no accumulated state. The results are merged in the order of `level`. With a work budget the containers run with a shared meter
and are accepted in index order (existing `arrange_level`), which depends only on each container's own work.

## Before and after

`ms` is the wall time of the whole picture (medians of the rounds where there are several, 40k: 3 rounds, 180k: 2 rounds, 1M: 1 run);
`instr` is the instructions retired in billions (whole process, median); `load` is the load average at the start of the runs (range).

| nodes | threads | before ms | after ms | before instr | after instr | load |
|---|---|---|---|---|---|---|
| 40k | 1 | 2,440 | 1,493 | 50.5 | 31.0 | 5.5 to 6.0 |
| 40k | 4 | 3,070 | 828 | 51.5 | 31.4 | 5.5 to 5.8 |
| 40k | 8 | 5,308 | 1,074 | 52.2 | 31.5 | 5.9 to 6.9 |
| 180k | 1 | 22,541 (20,399 and 24,683) | 16,735 (22,819 and 10,651) | 227.3 | 139.9 | 9 to 21 |
| 180k | 4 | 23,110 (23,263 and 22,956) | 4,558 (4,668 and 4,447) | 227.7 | 140.2 | 15 to 21 |
| 180k | 8 | 23,685 (23,803 and 23,566) | 5,806 (6,772 and 4,839) | 228.9 | 140.2 | 15 to 20 |
| 1M | 1 | 60,744 | 36,720 | 1,261.8 | 777.2 | 4.3 to 6.1 |
| 1M | 4 | 98,534 | 37,325 | 1,275.4 | 781.0 | 5.8 to 8.8 |
| 1M | 8 | 140,009 | 53,251 | 1,279.7 | 785.9 | 19.8 to 20.5 |

CPU time (user seconds) at 4 threads, 40k: before 11.1, after 2.8; 180k: before 59.4 and 80.4, after 17.3 and 16.3; 1M: before 360, after 99.9.

Reading:
- Single thread: the instruction count falls by 38 % at every size (50.5 to 31.0, 227.3 to 139.9, 1,261.8 to 777.2 billion), and the wall time at 40k by 39 %.
- Four threads: 40k 3,070 to 828 ms (3.7 times faster than before at 4 threads, 1.8 times faster than the after build at 1 thread); 180k 23.1 to 4.6 s
  (about 5 times). Against the after build at 1 thread the gain is uncertain: the median of its two runs is 16.7 s (3.7 times), the
  best run 10.7 s (load 18, 2.3 times), the other 22.8 s (load 14 to 21); a fair 1-thread base needs an idle machine. Before the change, more threads were slower than one thread at 40k (3.1 s and 5.3 s against 2.4 s) and no faster at 180k.
- Eight threads are not faster than four on this machine (4 performance and 4 efficiency cores, shared with other jobs).
- 1M: the after build is 1.65 times faster at one thread (instructions) but shows no gain from four threads (37.3 s against 36.7 s) with 2.4 times the CPU time. This is
  not explained: the machine was loaded (load 8.8 in the 4-thread run), and one run per cell was made. The 1M figures are single runs; treat them as a finding, not a result.
- Not all of the wall time is the arrangement: parsing, the hierarchy, the answer's arrays and the JSON text stay serial (at 40k about 0.2 s of 2.3 s, `overview_floor`).

## Checked

- Test `overview_parallel::the_lowest_containers_are_arranged_identically_for_any_thread_count`: 60 lowest containers (cycles, parallel edges, self-loops), threads 1, 2, 4
  and 8 give the same answer text, without a budget, with `nodeBudget` and with `workBudget`. Run in debug (`cargo test -p arqlet-runtime --test all overview_`) and
  with `--profile fast`. Existing: `overview_budget`, `overview_containment` and `overview_cut` thread tests.
- Unit test `a_kept_stack_gives_the_same_force` (`force_with` equals `force`).
- `overview_digest::answers_equal_the_stored_digests_of_the_engine_before_the_index` unchanged (no digest file changed).
- Default fingerprints: `fingerprint_compare.py` of `fingerprints-20261210-default-0.15.0.jsonl` against a release `bench` run of the 15 views at threads 1 and 4:
  15 of 15 identical (including layerweave-code at 2778/8235, the local dataset of that file).
- Platform parity (`tools/platform-parity.mjs --node`, native, WASM and Node module built with `--features query`, `--profile fast`): 89 of 89 requests identical between native and WASM, and the Node module equal to WASM byte for byte (macOS arm64 only).

Not measured: instructions retired are of the whole Node process, including the construction of the synthetic graph and the JSON of the answer; the same in both builds.
