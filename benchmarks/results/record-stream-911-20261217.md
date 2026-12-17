# The binary record in chunks against the buffered path (#911)

Raw lines: `record-stream-911-20261217.jsonl` (`benchmarks/record-stream.sh`, 3 rounds, each step a fresh process under `/usr/bin/time -l`;
the steps are those of `crates/runtime/examples/warm_start.rs`: `export-binary` and `load-buffered` (the whole file in one buffer),
`export-stream` and `load-stream` (chunks of 1 MiB between the engine and the disk)).

- Machine: Apple M3 (arm64), 16 GiB, macOS 27.2.1, rustc 1.99.0. Revision: 8adcf543 (the #931 commit on 9f7b637d) plus the working tree of branch
  `record-stream-911-931` (uncommitted at the time of the run). Build: `--profile fast` (the optimisation level of `release`, no LTO).
- Data: `warm_start gen` seed 591, 200,000 nodes, 450,000 edges, ids 23 to 101 characters (mean 82), imported with the view limit 10,000
  and the layout deferred (as the steps of #600); the record is 57.6 MiB. The `props` variant adds the 153 MiB payload as content
  (`content: true`): a 210.8 MiB record (one round).
- Load average (1 minute) at the steps: 39 to 48 (the machine was busy with other jobs). **Times (`ms`) are not conclusive under that
  load; the allocator's peak is deterministic (the same in every round) and is the figure to read.** `peakAboveStartMiB` is the counting
  allocator's peak live heap above the start of the step; the load steps start from an empty process and read the file inside the
  step, so the buffer of the whole file counts for the buffered load as the chunk does for the stream. The maximum resident set of the
  load steps is not given: each of those processes also makes the `export` answer (hundreds of MiB of JSON) to fingerprint the session
  after the step.

## Peak heap

| Step | Buffered | In chunks | In chunks / buffered |
|---|---|---|---|
| `export` (structure only) | 176.9 MiB | 85.1 MiB | 0.48 |
| `load` (structure only) | 285.2 MiB | 258.6 MiB | 0.91 |
| `export` with content (`props`) | 808.0 MiB | 473.4 MiB | 0.59 |
| `load` with content (`props`) | 1,266.8 MiB | 1,057.0 MiB | 0.83 |

## Same file, same answers

- The file of the stream is the file of the buffered export (`cmp`: equal) for both variants.
- After each load the session's `export` answer is fingerprinted (FNV-1a 64 of the JSON snapshot): `4811fb349a160c16` for the buffered and
  the stream load, in every round and for `props`.
- The tests: `crates/model/src/binary.rs` (chunks equal the file at chunk sizes of 1 byte up; a reader fed in pieces of 1 byte up reads
  what the whole-file reader reads; the same refusals), `crates/runtime/tests/record_stream.rs`, `packages/node/record-stream.test.mjs`.

## What the numbers say

- **Export.** The writer does not keep the file: the two large sections (the string table and the layout state) are written again from
  the snapshot, so what is held beside it is the small sections, 8 bytes per string, and the map that interns the strings during the
  first pass. The remaining 85 MiB peak is that first pass (the map from a string to its place: about 50 bytes per distinct string), not
  the chunks; a first pass that does not need the map (a table of the strings kept by the session) would lower it further.
- **Load.** The peak is the session that is built (216 MiB live after the load), plus what it is built from. A graph is decoded from the
  string table and the node and edge columns, which together are most of the file here, so the reader holds those (as the buffered
  path holds the whole file); the saving is the rest of the file: the layout state and the content. With `props` the reader takes the
  content section as the buffer it arrived in (no copy), which the buffered path copies once. For a record that is mostly strings and
  columns the reduction on load is therefore small (0.91 here).
- **Time.** The instructions retired are about 1.05 times those of the buffered path for the export (5,953 to 5,973 M against 5,664 to
  5,683 M: the strings and the layout state are produced twice) and for the load (1,820 to 1,828 M against 1,741 to 1,746 M); wall
  time is not conclusive under the load of the machine.
