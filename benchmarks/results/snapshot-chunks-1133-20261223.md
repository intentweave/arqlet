# Peak memory of a streamed snapshot record (#1133)

Machine: Apple M3, 16 GiB, macOS 27.2.1, Node v24.21.0. Revision 4fa4ecda (branch `snapshot-chunks-1133`), native module built with
`--profile fast`, WASM module `--release`. **Load: the machine was busy (load average 97 to 106 at every step, recorded per line in the
jsonl), so times are not comparable; peak memory is the maximum resident set and the peak footprint of `/usr/bin/time -l`, one fresh process per
step.** Two interleaved rounds, `sh benchmarks/snapshot-chunks.sh DIR 2 native wasm` (data: `benchmarks/results/snapshot-chunks-1133-20261223.jsonl`).

Data: `synthetic(150000, 12)` of `benchmarks/generate.py`: 171,451 nodes, 458,372 edges, hierarchical; imported at view limit 10,000 with
`levelOfDetail`, first layout pending; the record is the binary file with `pending: true`: 22,895,760 bytes. The streamed file is
byte-identical to the one-buffer file (`cmp`, both engines). Chunks of 1 MiB; the writer stores them through a file stream with
backpressure, the loader reads them from `fs.createReadStream` (1 MiB). "one" is the buffer form (`binary: true`, `writeFileSync`,
`readFileSync`).

| Step | Engine | one buffer: max RSS / footprint (MiB) | chunks: max RSS / footprint (MiB) |
|---|---|---|---|
| write record | native | 681.7, 612.6 / 583.8, 595.3 | 694.7, 697.5 / 594.8, 600.9 |
| write record | wasm | 610.1, 614.5 / 582.5, 582.6 | 626.9, 620.6 / 594.9, 588.5 |
| load record (cold cache, `loadSnapshot`) | native | 573.2, 574.3 / 428.2, 429.3 | 575.4, 576.0 / 429.0, 430.4 |
| load record (cold cache, `loadSnapshot`) | wasm | 398.8, 398.9 / 361.9, 362.1 | 319.4, 375.8 / 338.9, 339.1 |

(two rounds per cell, in round order)

## Reading

- At this size the record (22.9 MB) is about 4 percent of the process peak: the peak is the session itself (the imported graph, about
  520 to 550 MiB resident after the import, before the record is written; the load's session about 430 MiB). Taking the buffer away
  therefore does not show in the peak of the write: the chunk path is not lower (0 to +17 MiB resident, +5 to +12 MiB footprint, within the
  spread between rounds of the same mode, up to 70 MiB).
- The load shows a gain only on the WASM engine: 23 MiB less footprint and 23 to 80 MiB less resident (the one-buffer path holds the file
  in the host and copies it into linear memory; linear memory does not shrink, so the gain is the host copy). Native: no difference.
- Not measured: a record that is large against its session (a laid-out record of a big view, a record with the content of a million
  properties), where the buffer is a larger share. The streaming path costs no memory here and no recognisable time (times under load
  97 to 106 are not comparable). The claim is the bound (the host never holds the file whole; the engine one section), not a measured
  saving at this size.
