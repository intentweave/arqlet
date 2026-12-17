# Lens state in the binary record at 500,000 nodes (#910)

Machine: Apple M3, macOS, loaded by other builds, so times are indicative. One run, not repeated.
Build: `--profile fast`, `cargo test -p arqlet-runtime --test all record_lens_state::measure -- --ignored --nocapture` under
`/usr/bin/time -l` (the ignored test `measure` in `crates/runtime/tests/record_lens_state.rs`, `ARQLET_LENS_N=500000`).
Revision: branch `record-lens-state-910` (second encoding: `OVWP` as binary columns).
Data: generated, 500,000 nodes and 500,000 edges, three lenses (50, 500 and 5,000 groups) each with one entry per node, and synthetic
places (500,000 ids and three number columns per lens, `x` and `y` with full-length decimals like a real layout's: no layout is run, the
engine stores and returns them). No seed (formulas in the test).

| step | result |
|---|---|
| record without the state (layout pending) | 29.3 MB |
| record with `LENS` and `OVWP` | 99.2 MB |
| of that `LENS` (JSON, the groups of three lenses, 500,000 entries each) | 27.8 MB |
| of that `OVWP` (binary columns: 3 x 500,000 x (4 + 3 x 8) bytes) | 42.0 MB |
| the same places as JSON text (the first encoding of `OVWP`) | 72.6 MB |
| `export` with the state, in the writer session | 6.5 s (the request text that carries it: 100.5 MB) |
| `openSource` from the record (graph, three lenses, places kept; no layout) | 4.1 s |
| `lensPlaces` of one lens as `start` (31.2 MB of text) | 0.14 s |
| peak resident set of the whole process | 4.1 GB |

Why the state is larger than the graph: `LENS` lists every node with its group for each lens (27.8 MB of JSON, the `groups` form of
a definition; kept as JSON because a definition is the host's own contract), and `OVWP` is three `f64` columns and an id index per
place and lens, 28 bytes a place, which cannot be less without changing the numbers (f32 or delta-coded positions would change
`start` and the next layout; not done). The binary columns are 42 % smaller than the same places as JSON text here (42.0 against
72.6 MB), and the places come back bit for bit. With the short decimals of the first run (`1.5`, `3.0`) the JSON text of the places was
about as large as the binary columns, so the gain depends on how long the decimals of a real layout are.

The peak includes building the inputs as JSON values (graph, lens definitions, places) in the same process, which a host does not do
when it already holds them as text; it is an upper bound for the engine's own part (the first encoding measured 2.7 GB with shorter
decimals in the inputs). No string of the whole state is made by the engine: the record is bytes (the old `exportLenses({full: true})`
failed with `tooLargeForString` on a source this size). Not measured: opening from the graph JSON for comparison, and the cost of the
same state through a streamed writer (#944).
