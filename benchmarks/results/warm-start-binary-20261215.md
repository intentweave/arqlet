# Warm start from the binary record and from a record without the layout (#827)

Provisional. Hardware: Apple M3, 8 cores, 16 GiB, macOS 27.2.1, Node v24.21.0, rustc 1.99.0. Build: engine module
`cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked` at revision a6347d19 plus the change of this
issue. The machine was loaded by other processes (load average 33 to 39 in rounds 1 and 2 of the first run, 22 to 27 before it;
the load of each run is in the `load` field of the `.jsonl`). Absolute times are therefore indicative: round 3 ran on a quieter machine
and is three to five times faster than round 1 for the same work. Read the ratios within a round, not the absolute numbers.

Method: `sh benchmarks/warm-start-binary.sh DIR 1000 3` (`benchmarks/warm-start-binary.mjs`), one fresh process per step under
`/usr/bin/time -l`, three interleaved rounds, WASM engine in the process. Graph: generated, 1 000 files of 60 symbols each (61 000 nodes,
about 62 000 edges, hierarchical), view limit 10 000 with the cache's default level of detail; imported in the on-demand mode
(`layout: "defer"`, the layout stays pending), the way a serve process holds it. Raw lines: `warm-start-binary-20261215.jsonl`.

## Making the record (the writer)

Time of `createSnapshotRecord` (the import itself takes 0.2 to 0.8 s and is not in it), peak memory footprint of the whole process
(import included), and the size of the record. Median of three rounds, range in brackets.

| Record | Time | Peak footprint | Size |
|---|---|---|---|
| JSON snapshot (lays out the pending view) | 13.2 s (5.0 to 14.0) | 483 MiB | 18.2 MB |
| binary file (lays out the pending view) | 10.9 s (5.7 to 13.1) | 321 MiB | 12.9 MB |
| binary file, `pending: true` (no layout) | 0.29 s (0.09 to 0.34) | 164 MiB | 3.7 MB |

The pending record is 35 to 45 times faster to make, needs a third of the memory of the JSON path and holds no drawing. The
"tens of seconds and gigabytes" of the issue are for the default view limit on a larger source; this run has a 10 000 node
view, and the gigabytes are not reproduced here.

## Starting from the record (a cold cache, the revision is current)

`start` is `cache.use`, `read` the read of the file (for JSON with the parse by the host), `first scene` the first `scene()` of the
loaded session, which is where a pending session lays out. Median of three rounds, range in brackets.

| Record | read | start | first scene | Peak footprint |
|---|---|---|---|---|
| JSON | 400 ms | 2.2 s (0.8 to 2.5) | 1.6 s (0.6 to 2.1) | 361 MiB |
| binary | 5 ms | 0.45 s (0.16 to 0.72) | 1.4 s (0.7 to 2.2) | 261 MiB |
| binary, written without the layout | 2 ms | 0.37 s (0.13 to 0.67) | 6.3 s (5.4 to 14.9) | 319 MiB |

The binary record starts about five times faster than the JSON record and needs about 100 MiB less. The record written without the
layout starts as fast and pays the layout on its first use, the cost the writer did not pay: it moves the layout to the process that first
draws the view, it does not remove it. It is the right choice where the writer cannot afford the layout (record made on every write,
at the default view limit), not where every record is read.

## Parity

The reads after the warm starts are identical: `warm-start-binary.test.mjs` (answers, scene, search and toggle of a cache started
from the JSON record, the binary record and the pending record, also after a newer revision is applied by `diff`), `export_pending.rs`
(the pending export on a bounded view and on a view with everything in it, JSON and file) and `tools/platform-parity.mjs`
(`pending export`, `binary snapshot, layout pending`: the same bytes in native and WASM).
