# Parallel `query` reads: CPU time grows faster than the readers (#977), 2026-12-21

Machine: Apple M3 (4 performance and 4 efficiency cores), 16 GB, macOS 27.2.1, Node 24, rustc 1.99.0.
Revision: fbdabbe1 (main) for "before"; the same plus the change of `crates/node/src/lib.rs` for "after". Build:
`node packages/node/build.mjs --features query` (release). Reads: `node benchmarks/parallel-reads.mjs --nodes N --reads 8
--kinds query --reps 5 --mode serial|parallel` (the new `--mode` runs one setting per process, `--kinds` picks the reads;
the same graph and requests as `parallel-reads-788-20261218.md`), each run under `/usr/bin/time -l`; the setup alone is
`--reps 0` ("base"). Answers of both settings were compared by the script in every run (identical).

Load: the owner asked not to wait for it. The machine was not idle (macOS background daemons: `mediaanalysisd`,
`corespotlightd`; a 1-minute load of 3 to 8 during the runs, 1 minute loads in the tables). **The 2.5x CPU and the wall-time
criterion were measured under that load.** Instructions retired are the primary figure (they do not depend on it).

## Cause

The native module counts the heap with a wrapper around the system allocator (`Counting`, ADR 0023 R7, for `heapBytes` of
`memory`). It kept one global counter `LIVE` and one `PEAK`: every allocation did `fetch_add` on `LIVE` and `fetch_max` on
`PEAK`, every free a `fetch_sub`, from every thread. A full-pass `query` allocates a row per edge, so eight readers on eight
cores moved the same two cache lines between the cores several times per allocation (millions per read).

Evidence:

- Instructions retired are flat (180k: 111.0 G serial, 112.0 G parallel; 1M: 484 G, 492 G), CPU time is not (1.2 s to 10.3 s):
  the cost is cycles stalled on memory, not extra work. Atomic read-modify-writes on shared lines look exactly so.
- The same query code in plain Rust threads (no module counter) scaled: 4 reads on each of 1, 2, 4, 8 threads took 504, 530,
  551, 699 ms through `SharedSessionStore::pin_read` and `run_at` (the path of the module's reads). Eight separate node
  processes each reading serially did not slow each other (993 ms alone, 1154 ms with four processes). Inside the module,
  two readers (`ARQLET_HEAVY_READS=2`) took the wall time of one (1120 ms for eight reads against 1175 serial) at twice the CPU
  time, and two different sessions did no better: no structure of the session or the executor is shared; the process is.
- The profile (macOS `sample`, 4 s at 8 readers, 180k) is flat: no lock, no wait inside the reads; the time sits in the
  allocating and freeing functions (`aggregate`, `Vec<Value>` clone and drop, `format`, `malloc`, `free`), the places that
  call the counting wrapper. `xctrace` was available, `samply` not; a sampling profile shows where, not why, so the cause
  rests on the controls above and on the result of the fix.

Not the cause: the efficiency cores (the fix brings the CPU ratio to 1.1 on the same cores), the executor, the session's
shared structures, the system allocator.

## Change

`crates/node/src/lib.rs`: the count is sharded: 64 counters on separate cache lines, a thread adds to its own (dealt in turn on
its first allocation, kept in a `const` thread local), and the live heap is the sum of them, so `heapBytes` is exact (a block
freed on another thread than the one that allocated it makes one shard negative; the sum is right). `PEAK` is no longer
touched per allocation: a thread takes the sum after each MiB it allocated and raises `PEAK` then, so `heapPeakBytes` is exact
up to one MiB per thread (and never below the live heap at the answer).

## Before and after, `query` (a pass over all edges), 8 reads

Instructions retired of the whole process (billions); "net" is that minus the setup process (`--reps 0`: import, graph
generation, 2 warm reads, 8 expected reads in both settings; the parallel and serial runs include them alike).

| Nodes | Build | Base | Serial total | Parallel total | Serial net | Parallel net |
|---:|---|---:|---:|---:|---:|---:|
| 180k | before | 42.0 | 111.0 | 112.0 | 68.9 | 69.9 |
| 180k | after | 44.2 | 119.8 | 120.7 | 75.6 | 76.5 |
| 1M | before | 354.5 | 484.0 | 491.8 | 129.5 | 137.3 |
| 1M | after | 359.7 | 495.8 | 500.7 | 136.1 | 141.0 |

So the change costs 5 to 10 percent more instructions per read (the thread-local lookup in each allocation and free), in
both settings alike.

Median of 5 repetitions, milliseconds (each repetition: 8 reads), CPU time of the process and wall time, with the 1-minute
load average at the start of the process run:

| Nodes | Build | Load | Serial wall | Parallel wall | Serial CPU | Parallel CPU | CPU parallel / serial | Wall parallel / serial |
|---:|---|---|---:|---:|---:|---:|---:|---:|
| 180k | before | 2.9 / 2.8 | 1178.7 | 1852.2 | 1178.6 | 10313.6 | 8.75 | 1.57 |
| 180k | after | 7.6 / 6.7 | 1239.9 | 338.9 | 1239.8 | 1349.3 | 1.09 | 0.27 |
| 1M | before | 4.8 / 3.1 | 4756.1 | 2961.1 | 4755.4 | 16783.0 | 3.53 | 0.62 |
| 1M | after | 4.7 / 3.1 | 4744.1 | 1365.1 | 4743.3 | 5551.3 | 1.17 | 0.29 |

Acceptance: parallel CPU at 8 readers is 1.09 (180k) and 1.17 (1M) times the serial CPU (at most 2.5), the wall time is
0.27 and 0.29 of the serial one (never above). Raw lines: `parallel-reads-977-20261221.jsonl`.

Loads ("load average" of `uptime` at the start of each run): before 180k 3.0, 2.9, 2.8; after 180k 8.0, 7.6, 6.7; before 1M
6.6, 4.8, 3.1; after 1M 5.9, 4.7, 3.1. The "after" 180k runs saw the busier machine.

## Checks

- Answers of serial and parallel reads identical in every run (the script throws otherwise); output does not depend on the
  thread count (no code path of the answers changed; only the module's byte counter).
- `cargo fmt --all -- --check`, `cargo check --workspace --locked`, `node --test` in `packages/node` (67 passed, 32 skipped
  where they need the WASM module), `cargo test --workspace --profile fast` (3442 passed, 0 failed; with a temporary `benchmarks/datasets` link). `platform-parity.mjs` was not run (no answer changed).
