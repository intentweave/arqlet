# Structural sharing (#521): baseline before the design, 2026-12-10

Provisional, indicative. Drivers `crates/runtime/examples/structural_sharing_baseline.rs` (parts A and B) and
`crates/runtime/examples/chunked_cost.rs` (part C, the cost of the chunked list of `crates/model/src/chunked.rs`); raw lines in
`structural-sharing-baseline-20261210.jsonl` (98 lines: 100k and 1M of each driver). `cargo build --profile fast`, rustc 1.99.0,
Apple M3 (8 cores, 16 GB), macOS, measured on origin/main c8e89470 with the drivers as committed on branch `structural-sharing-521`. Graph and bounded import as in
`revisions-take-out-20261210.md` (10 modules, N leaves, 2.2 edges per leaf, `limit 1000`, seed 493), `SharedSessionStore`, `change`
of one node and one edge (`scene: false`) or a `patch` with `layout: "defer"`.

**Load.** 1-minute load average 3.2 to 4.1 during parts A and B (the machine was much quieter than for the take-out results, whose
runs saw 120 to 150), 8 during part C (a build ran beside it). Every line carries the load and, where macOS tells
(`proc_pid_rusage`), the **instructions retired** by the process per write or repetition. The instructions of the mix lines include
the reader threads' work (a continuous reader adds about 2.3e9 instructions per second of write), so compare writes without readers
for the cost of the copy.

## A. How often a write copies the whole source graph

`copy` = the phases of the write show `stage.whole` (clone and validation of the whole graph). Default store (`in_place_from` =
never) against `set_in_place_from(0)` (the edit is taken out when nobody holds the revision). Readers run `neighbourhood` on the
same session, with a pause between reads; the writer is one thread. Layout writes: 20 at 100k, 6 at 1M; deferred: 60 and 30.

| mix | 100k copies / writes | 100k write p50 | 1M copies / writes | 1M write p50 | 1M instr per write |
|---|---|---|---|---|---|
| default, alone | 20 / 20 | 185 ms | 6 / 6 | 919 ms | 9.46e9 |
| default, 1 reader back to back | 20 / 20 | 187 ms | 6 / 6 | 927 ms | 21.2e9 (readers incl.) |
| take-out, alone | 0 / 20 | 140 ms | 0 / 6 | 144 ms | 1.87e9 |
| take-out, 1 reader back to back | 6 / 20 | 141 ms | 2 / 6 | 232 ms | 8.1e9 (readers incl.) |
| take-out, 1 reader, 50 ms pause | 5 / 20 | 146 ms | 0 / 6 | 144 ms | 1.9e9 |
| take-out, 1 reader, 500 ms pause | 1 / 20 | 141 ms | 0 / 6 | 144 ms | 1.9e9 |
| take-out, 4 readers, 200 ms pause | 4 / 20 | 140 ms | 3 / 6 | 826 ms | 5.7e9 (readers incl.) |
| default, deferred layout, alone | 60 / 60 | 47 ms | 30 / 30 | 735 ms | 6.9e9 |
| take-out, deferred, alone | 0 / 60 | 0.56 ms | 0 / 30 | 5.3 ms | 3.5e7 |
| take-out, deferred, 1 reader back to back | 1 / 60 | 0.56 ms | 5 / 30 | 5.1 ms | 3.2e9 (readers incl.) |
| take-out, deferred, 1 reader, 50 ms | 0 / 60 | 0.56 ms | 1 / 30 | 5.3 ms | 4.3e8 (readers incl.) |
| take-out, deferred, 1 reader, 500 ms | 0 / 60 | 0.55 ms | 0 / 30 | 5.2 ms | 3.6e7 |
| take-out, deferred, 4 readers, 200 ms | 0 / 60 | 0.56 ms | 0 / 30 | 5.2 ms | 1.1e8 (readers incl.) |

(`stage.whole` of a copying write: 30 ms at 100k, 560 to 610 ms at 1M. The p50 of a mix with a few copies in it is the typical write,
not the copy.)

Readings.

1. **By default every write copies**: 100 % in all mixes, readers or none, because the published revision always holds `full_graph`.
   At 1M a deferred write costs 735 ms (copy 562 ms) where the edit taken out costs 5.3 ms: **140 times**, 6.9e9 against 3.5e7
   instructions. A copy is 80 % of the instructions of a layout write at 1M (9.46e9 against 1.87e9).
2. With the opt-in take-out the copy share is the probability that a reader holds the revision when the write starts. It was
   0 % to 50 % here by reader rhythm: a reader that reads back to back makes 30 % (100k, layout) to 17 % (1M, deferred) of the
   writes copy; paced readers (50 to 500 ms) 0 to 25 %; four readers every 200 ms made 50 % of the 1M layout writes copy
   (a layout write is long, 0.14 to 0.9 s, so a reader is very likely to arrive during it and hold the next revision's
   predecessor). The measure counts the copy only; the readers that arrive during a taken-out write wait for it (read mean 90 to
   640 ms for paced readers during the layout writes; the deferred writes are short, so the wait is the edit's 5 ms plus the lock).
3. The copy therefore appears whenever readers are present, in every mix that has them (take-out or not); only a host with no readers
   avoids it. That is the case structural sharing has to cover.

## B. Where the copy goes (the source graph, 1M nodes and 2.2M edges; 100k in brackets)

On the source graph itself (627 MB of heap at 1M, 48 MB at 100k by `memory::graph`; `size_of::<Node>()` and `Edge` 104 B). p50 of 5, with
instructions per repetition. These are the parts of `patched_whole_of`, which clones, applies, validates and trims.

| part | instructions 1M (100k) | ms 1M (100k) | share of the copy at 1M |
|---|---|---|---|
| clone of the node array | 1.43e9 (1.4e8) | 64 (6.5) | 24 % |
| clone of the edge array (`SharedVec::make_mut` on the first push) | 3.18e9 (3.2e8) | 151 (14.7) | 53 % |
| validation, total | 1.28e9 (1.2e8) | 424 (14.8) | 21 % |
| &nbsp;&nbsp;node id table (`IdIndex::unique`) | 1.1e8 (1.2e7) | 19 (1.1) | 2 % |
| &nbsp;&nbsp;edge id table | 2.7e8 (2.5e7) | 49 (2.9) | 5 % |
| &nbsp;&nbsp;walk to the top, edge ends, resolve | 0.9e9 (0.8e8) | 356 (10.8) | 15 % (the part that is cache-bound) |
| `shrink_to_fit` of the lists after the patch | about 0 beyond the clone | about 0 | 0 % |
| **clone, patch push, trim (one `graph.clone()` and one edge push)** | 4.70e9 (4.6e8) | 218 (21.3) | 79 % |
| view structure: `GraphIndex::of_shared` of a graph this size | 0.97e9 (0.9e8) | 389 (10.4) | only for an unbounded session |

Notes.

- The 1M copy is about 6.0e9 instructions here; a copying write minus a taken-out write is 7.6e9 (9.46e9 against 1.87e9), so
  about 1.6e9 are the rest of the copying path (patch application, memberships, the refused in-place attempt of 264 ms in the
  loaded run).
- Validation is time-heavy and instruction-light: 1.3e9 instructions take 424 ms (random access into 1M nodes and the edge ends),
  against 4.6e9 instructions for the two clones in 218 ms. Under a loaded machine it dominates (1.6 s of 2.1 s in the take-out
  results); on a quiet one it is a fifth of the instructions and two thirds of the time of the copy.
- **Node and edge arrays are 77 % of the instructions, the id tables 7 %, the rest of validation 14 %.** For a bounded session the
  view structure and layout structures are view-sized: the whole snapshot copy is 1.4e7 instructions (take-out results), so nothing
  there needs sharing. For an unbounded session (view = source) the index is another 0.97e9 per write at 1M, plus the layout.
- **Property columns** are not in a `change`: nodes and edges carry no properties (`Content` holds them, behind an `Arc`
  since #508). A `payload` write with 10 % of the nodes marked and 1 property set: 0.7 ms (100k) and 26 ms (1M), loaded, in the
  take-out results. The rollback copy of `change` (`change.rollback`) was 0.0 ms in all runs here, so `columns` and `pending`
  are not part of the copy.

## C. What the chunked list costs, and what it saves (`chunked_cost`, K = 1 024, `Node` and `Edge` of this graph)

Load 8 during these runs. Instructions per repetition, p50 of 7.

| measure | 100k vec / chunked | 1M vec / chunked |
|---|---|---|
| scan of all nodes (sum of id lengths) | 0.065 / 0.067 ms (chunk slices) | 1.53 / 1.65 ms |
| scan by position (`list[i]`, shift and mask) | 0.065 / 0.079 ms, 2.8e5 / 1.5e6 instr | 1.53 / 1.68 ms, 2.8e6 / 1.5e7 instr |
| n random probes of the node list | 0.063 / 0.103 ms (1.6x) | 3.1 / 5.2 ms (1.7x) |
| n random probes of the edge list | 0.067 / 0.111 ms | 3.4 / 5.6 ms |
| write beside a held revision: append 1 / 10 / 100 nodes | 7.2 / 7.0 / 7.0 ms against 0.042 / 0.043 / 0.057 ms | 71.8 / 72.8 / 73.9 ms against 0.040 / 0.041 / 0.053 ms |
| write beside a held revision: 1 node and 1 edge | 21.7 ms against 0.106 ms | 229.6 ms against 0.075 ms |
| write beside a held revision: change 1 node | 6.3 ms against 0.062 ms | 63.3 ms against 0.067 ms |
| write as sole owner (append 1 node) | 3.2e3 instr against 3.3e3 | 3.1e3 against 3.2e3 |

- Instructions of the 1M "1 node and 1 edge beside": 4.79e9 for `Vec`, 1.5e6 chunked (3 000 times fewer); the chunked write is a
  count plus the copy of one chunk (the last) per array and of the spine (977 + 1 954 pointers).
- **The read cost is an indirection, not a scan penalty:** a pass over whole chunks reads at the speed of the `Vec` (within 8 %);
  positional access costs 1.7x on random probes at 1M (about +2 ns a probe, a second dependent load of the chunk pointer that
  misses cache) and 5x in instructions for a sequential walk by position (which is still the same time, memory bound). A sole
  owner pays nothing more on writes.
- Not measured: the whole layout, query and index-build hot loops on a chunked list (they do not read one yet); that is the gate of
  step (d2) in the ADR addendum.
