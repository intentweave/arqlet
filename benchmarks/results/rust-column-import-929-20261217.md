# Column import against the JSON import (#929), 2026-12-17

Provisional. A Rust host that holds its nodes and edges as arrays hands them to a session in two ways: as JSON text (a
`serde_json::Value` per node and edge, written to text, read by `Session::run`) or from the columns
(`Graph::from_columns`, `Session::handle(Request::Import)`, no JSON text).

Machine and build: Apple M3 (8 cores), macOS 27.2.1, `--profile fast` (optimisation of release, no LTO), revision
`4652dad0` plus the uncommitted change of this branch. The machine was heavily loaded by other builds (load average 140 to
270 during the runs), so the times are only an order of magnitude and the speed-up of the total is not a result; the peak
memory does not depend on load.

Harness: `cargo build --profile fast -p arqlet --example column_import_bench`, then
`/usr/bin/time -l target/fast/examples/column_import_bench <none|json|columns> <nodes> 500` (source:
`crates/arqlet/examples/column_import_bench.rs`; peak = "maximum resident set size"). Graph: `<nodes>` function nodes in
containers of 100 (so 1% more container nodes), two edges per node (a ring and one to a node picked by a 64-bit linear
congruential generator, seed 1: cycles, parallel edges and self-loops occur), labels `Function <i>`; the visible limit of the
import is 500 nodes (the first view is small, the source graph is the whole graph). The source arrays are generated first, as
the host's own data; `none` is that alone (the baseline). `buildMs` is the time to the graph (the JSON text, or the
`Graph`), `totalMs` includes the import (layout of the first view, indexes).

Both modes answer the same bytes (`answerBytes` equal at both sizes; the test `column_import::` compares the answers of a
session byte for byte, and `columns_equal_the_json_graph` the graphs).

| Nodes | Mode | build, ms | total, ms | peak RSS, MB | peak above the arrays, MB |
|---:|---|---:|---:|---:|---:|
| 100,000 | arrays only (`none`) | 0 | 0 | 61 | 0 |
| 100,000 | JSON | 512 to 1,213 | 3,452 to 4,336 | 704 | 643 |
| 100,000 | columns | 18 to 19 | 2,026 to 2,238 | 230 | 169 |
| 500,000 | arrays only (`none`) | 0 | 0 | 225 | 0 |
| 500,000 | JSON | 5,071 | 17,226 | 2,286 | 2,061 |
| 500,000 | columns | 277 | 14,016 | 1,017 | 792 |

(100,000 nodes: the three runs of each mode, range of the times; 500,000 nodes: one run each.)

Reading: the column import takes the build of the JSON text out (about 0.5 to 1.2 s at 100k, 5 s at 500k, one run) and
a quarter to two fifths of the peak above the data: 169 MB against 643 MB at 100k, 792 MB against 2,061 MB at 500k. The rest of the
time and memory is the import itself (the source graph kept by the session, the structure and the indexes), which both modes
share.
