# Chunk-size sweep for the chunked lists (ADR 0053 decision 3, ADR 0041 section 11), 2026-12-14

Provisional, indicative. Raw lines: `chunk-size-sweep-20261214-180k.jsonl` (4 interleaved rounds, 15 repetitions per measure) and
`chunk-size-sweep-20261214-1m.jsonl` (3 rounds, 7 repetitions); `round` is the first field. Driver
`crates/query-model/examples/chunk_size_sweep.rs` (measures only; `ChunkedVec<T, K>` is already generic over K, so no library code
changed and the default `CHUNK` = 1 024 is untouched). Run: `cargo build --release -p arqlet-query-model --example chunk_size_sweep`, then
`chunk_size_sweep LEAVES K|flat REPS`, one process per K; rounds interleave the K values.

- Revision `b3608eed` (origin/main) plus the driver. Apple M3, 8 cores, 16 GB, macOS (Darwin 27.2), rustc 1.99.0, `--release` (thin LTO).
- Graph: the `chunked_access` graph (seed 493, 2.2 edges per leaf): 180 000 leaves = 180 010 nodes, 396 000 edges (the size of
  `regress_551`); 1 000 000 leaves = 1 000 010 nodes, 2 200 000 edges. Nodes and edges carry three strings each (heap data is the same for
  every K).
- The machine was shared: load 2 to 3 (180k) and 3 to 4 (1M). **Instructions retired** (`proc_pid_rusage`) are the primary figure and agree
  to 0.1 to 4 % between rounds; CPU time of the thread (`CLOCK_THREAD_CPUTIME_ID`, median of rounds) is secondary and noisy (single
  rounds vary by 10 to 30 %), so differences under about 15 % in time are not claims.
- Native only. WASM was not measured.

## Results (median over rounds; K = 128 is an extra point outside the required set)

Scans (per entry, store-style index loop `list[i].kind.len()` and iterator pass `iter()`); instructions are the same for every K in the
index loop (16.0, against 2.8 flat: a chunk lookup per access), so only time separates the K values there.

| 180k nodes / 396k edges | flat | 128 | 256 | 512 | 1024 | 2048 | 4096 | 8192 |
|---|---|---|---|---|---|---|---|---|
| node scan by index, ns | 1.08 | 1.41 | 1.49 | 1.63 | 1.19 | 1.09 | 1.14 | 1.05 |
| edge scan by index, ns | 1.53 | 1.89 | 1.85 | 1.81 | 1.60 | 1.44 | 1.50 | 1.50 |
| node pass by iterator, instr | 2.79 | 3.17 | 3.11 | 3.08 | 3.06 | 3.05 | 3.05 | 3.05 |
| edge pass by iterator, ns | 1.52 | 1.69 | 1.69 | 1.88 | 1.65 | 1.53 | 1.56 | 1.58 |
| node update beside a held revision, k instr | 239 326 (flat copy) | 162 | 285 | 591 | 1 232 | 2 595 | 5 292 | 10 709 |
| node update, us CPU | 9 592 (flat copy) | 8 | 12 | 24 | 53 | 108 | 218 | 434 |
| edge add (last chunk half full), k instr | n/a | 129 | 174 | 306 | 629 | 1 356 | 2 729 | 5 537 |
| edge add, us CPU | n/a | 11 | 10 | 15 | 30 | 64 | 126 | 252 |
| materialise flat nodes + edges, M instr | n/a | 465 | 465 | 464 | 465 | 465 | 465 | 465 |
| memory overhead, bytes per element | n/a | 0.40 | 0.23 | 0.19 | 0.14 | 0.30 | 0.29 | 1.02 |

| 1M nodes / 2.2M edges | flat | 128 | 256 | 512 | 1024 | 2048 | 4096 | 8192 |
|---|---|---|---|---|---|---|---|---|
| node scan by index, ns | 1.53 | 1.77 | 2.61 | 2.08 | 1.77 | 1.69 | 1.75 | 1.61 |
| edge scan by index, ns | 1.53 | 1.76 | 2.14 | 2.10 | 1.82 | 1.71 | 1.79 | 1.58 |
| node pass by iterator, instr | 2.76 | 3.13 | 3.07 | 3.04 | 3.02 | 3.02 | 3.01 | 3.01 |
| edge pass by iterator, ns | 1.54 | 1.72 | 1.93 | 2.02 | 1.75 | 1.65 | 1.70 | 1.54 |
| node update, k instr | 1 334 171 (flat copy) | 275 | 369 | 643 | 1 229 | 2 638 | 5 353 | 10 805 |
| node update, us CPU | 52 385 (flat copy) | 26 | 23 | 30 | 52 | 115 | 227 | 437 |
| edge add, k instr | n/a | 369 | 293 | 378 | 657 | 1 311 | 2 709 | 5 482 |
| edge add, us CPU | n/a | 48 | 29 | 25 | 34 | 63 | 118 | 238 |
| materialise, M instr | n/a | 2 568 | 2 568 | 2 567 | 2 569 | 2 565 | 2 567 | 2 566 |
| memory overhead, bytes per element | n/a | 0.38 | 0.20 | 0.11 | 0.08 | 0.12 | 0.24 | 0.37 |

Spine bytes (nodes / edges) at 180k: 11 256 / 24 752 at K = 128, 1 408 / 3 096 at 1 024, 176 / 392 at 8 192; at 1M: 7 816 / 17 192 at 1 024.

## What the numbers say

1. **Writes grow linearly with K and are the lever.** A node update copies one chunk (about 1 200 instructions per entry: three strings
   cloned and freed) plus the spine. 1 024 to 256 is 4.3 times cheaper (180k), 2 048 to 1 024 is 2.1 times. At 1M the spine (3 900 pointers
   at K = 256, 7 800 at K = 128, each an atomic count up and down) takes over below K = 256: K = 128 is slower than 256 in time and
   instructions, so the write minimum is around 256 to 512 at 1M. The flat comparator (copy the whole list) is 240 M instructions at 180k
   and 1.33 G at 1M for nodes alone, so every K here is 1 000 times cheaper or more; the choice of K is a factor of at most 4 inside that gain.
2. **Scan cost in instructions does not depend on K** (16.0 per index access, 3.0 to 3.2 per iterator step; the iterator cost falls from
   3.17 at 128 to 3.05 at 2 048 and flattens). In time, K of 2 048 and above sits at the flat level for the edge scan (1.44 against
   1.53 ns at 180k, 1.71 against 1.53 at 1M, +12 %), and K of 512 and below is 20 to 40 % slower than that plateau (possibly cache effects;
   the 512 point is odd at 180k, slower than 256, and was not investigated). 1 024 is in between (+5 to +11 % over the plateau).
   Per full scan the whole difference between K = 256 and 2 048 is 0.1 ms at 180k nodes and 0.4 ms at 1M, about the price of one
   to five touched chunks at the larger K, so a patch that touches more than a few scattered chunks per revision outweighs it.
3. **Materialising the flat form is independent of K** (465 M instructions at 180k, 2.57 G at 1M, to within 0.2 %).
4. **Memory does not decide.** The overhead is the spine plus the unused capacity of the last chunk (`from_vec` reserves K entries):
   at most 1 byte per element (0.4 MB at 8 192), against 74 MB (180k) and 415 MB (1M) of list data. It is smallest near 1 024 and
   larger at both ends.
5. The "+69 % edge scan" of #550 is gone in instructions since `ChunkedVec::get` was changed (`chunked-full-pass-550-20261213.md`); what
   is left at 1 024 is the time figures above.

## Recommendation (the owner decides; the default is not changed here)

- **Node list: keep K = 1 024.** Going to 256 saves 40 us per touched chunk at 180k and costs 25 to 40 % in scan time; going to 2 048
  doubles every node write for under 10 % in scan time. The curve has no sharp knee; 1 024 is within about 10 % of the scan plateau and
  at 53 us per chunk write. If the host's patches touch many scattered nodes per revision (`changeNodes` over thousands of nodes), 512 is the
  alternative (24 to 30 us per chunk), at the price of the slower scans noted above.
- **Edge list: K = 2 048.** Edge writes are appends (one chunk, 64 us beside a held revision, far below the cost of the layout that
  follows), and the edge scan is the measured pain point of #550: 2 048 reaches the flat time at 180k and +12 % at 1M, against +6 to +11 %
  at 1 024 and +20 to +30 % at 512 and below. If edge updates in place become common, 1 024 is the fallback.
- The two lists would need two constants (`SourceGraph` holds `ChunkedVec<Node>` and `ChunkedVec<Edge>` at the one default `CHUNK`); a
  type-level change only, with no format change (the serialized form is the plain list). The gain over today (edges 1 024 to 2 048) is
  small (about 10 % in edge scan time, twice the cost of an edge append); it is worth a change only if the owner wants that edge scan time.

## Caveats

- Synthetic graph with short strings; real nodes with larger rows or properties make the chunk copy dearer (the per-entry cost scales with
  what the clone allocates), which favours smaller K for nodes.
- The write measure is a clone of the revision, one `get_mut` or `push`, and the drop of the new revision, 64 times per run at positions
  spread over the list; it does not include the id tables, index or caches that slice 3 and 4 will also touch, which can shift the optimum.
- Scan times: single rounds vary by 10 to 30 % on the shared machine, so the time rows differ by less than their noise in places (the 256
  and 512 rows of the 1M scan, for example). The instruction counts do not.
- Layout, routing and validate loops on a chunked source (#550 item 3) were not measured; the scans here are the store's index loop and a
  plain iterator pass.
- Edge add measures a last chunk exactly half full (the average over fills); the cost is linear in the fill.
- Memory counts requested bytes through a counting allocator, not resident pages; malloc rounding is not included.
