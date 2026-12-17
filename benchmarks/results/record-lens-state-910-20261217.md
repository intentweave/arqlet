# Lens state in the binary record at 500,000 nodes (#910)

Machine: Apple M3, macOS, loaded by other builds, so times are indicative. One run, not repeated.
Build: `--profile fast`, `cargo test -p arqlet-runtime --test all record_lens_state::measure -- --ignored --nocapture` under
`/usr/bin/time -l` (the ignored test `measure` in `crates/runtime/tests/record_lens_state.rs`, `ARQLET_LENS_N=500000`).
Revision: branch `record-lens-state-910` (on the #905 branch `source-record-905`).
Data: generated, 500,000 nodes and 500,000 edges, three lenses (50, 500 and 5,000 groups) each with one entry per node, and synthetic
places (500,000 ids and three number columns per lens: no layout is run; the engine stores and returns them). No seed (formulas in the test).

| step | result |
|---|---|
| record without the state (layout pending) | 29.3 MB |
| record with `LENS` and `OVWP` | 99.3 MB (the request text that carried the state: 70.0 MB) |
| `export` with the state, in the writer session | 13.7 s |
| `openSource` from the record (graph, three lenses, places kept; no layout) | 10.0 s |
| `lensPlaces` of one lens as `start` (21.0 MB of text) | 0.54 s |
| peak resident set of the whole process | 2.74 GB |

The peak includes building the inputs as JSON values (graph, lens definitions, places) in the same process, which a host does not do
when it already holds them as text; it is an upper bound for the engine's own part. No string of the whole state is made by the engine:
the record is bytes, the largest text is the 70 MB request that carries the state to `export` (the old `exportLenses({full: true})`
failed with `tooLargeForString` on a source this size). Not measured: opening from the graph JSON for comparison, and the cost of
the same state through a streamed writer (#944).

Why the state is 70 MB on top of 29 MB: both sections are JSON text (provisional). Each lens definition lists every node with its
group (three lenses, 500,000 entries each, node ids as keys), and each overview repeats the 500,000 ids and writes three number columns
as decimal text (up to 17 digits each, shortest round trip of the f64). It is not the f64 itself; the text of it is about twice its
binary width. Estimate, not built or measured: columnar binary sections (f64 columns, ids as indices into the record's string table
instead of repeated) would be roughly half of the added size and answer byte for byte the same. f32 or delta-coded positions would change
the places, so `start` and the next layout would differ: not an option while answers must stay identical.
