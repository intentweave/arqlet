# Columnar `payload` set against the object form (#342)

Machine: Apple M3 (MacBook), macOS 25.0.0 (Darwin), **heavily loaded** (load average 9 to 14 during the runs; times are CPU
contended, read the ratios, not the absolute numbers). Revision: `main` at f579845 plus the change of #342 (branch
`columnar-payload-342`). Build: `cargo test --release` (native, `lto = "thin"`), and `cargo build -p arqlet-wasm --release
--target wasm32-unknown-unknown` for WASM (Node 24.21).

Load: one `payload` that sets five properties on every node of a graph of n nodes (a 10-module hierarchy plus one edge per
node; imported with `limit: 1000`, level of detail 0, so the session holds the whole graph): `status` (integer, absent on every
seventh node), `name` (string, `service {i}`), `score` (float), `tier` (one of eight words), `active` (bool). Fresh session per
run; three runs, min and median. Both forms give the same answer text (asserted).

## Native: text through `EngineSession::run` (parse and apply)

`CP_SIZES=100000,500000,1000000 CP_RUNS=3 cargo test --release -p arqlet-runtime --test all columnar_payload_bench -- --ignored --nocapture --test-threads=1`
(`crates/runtime/tests/columnar_payload_bench.rs`).

| nodes | form | request bytes | apply ms (min) | apply ms (median) |
|---|---|---|---|---|
| 100 000 | object | 8 552 348 | 145 | 152 |
| 100 000 | columnar | 4 552 422 | 45 | 46 |
| 500 000 | object | 43 650 442 | 795 | 823 |
| 500 000 | columnar | 23 650 518 | 263 | 279 |
| 1 000 000 | object | 87 523 056 | 1 598 | 1 619 |
| 1 000 000 | columnar | 47 523 138 | 582 | 592 |

Request text 47 to 48 % smaller, parse plus apply 2.7 to 3.2 times faster. The columnar form is still read into a JSON value
first (no typed or borrowed parse); the saving is the object per id, the repeated keys, and the lookup of each key per cell.

## WASM (Node 24, 100 000 nodes)

`wasm-bench`: the engine call from a JavaScript object (stringify, copy into the module, parse, apply, answer), median of three;
building the request is listed apart.

| form | request bytes | build and stringify ms | call ms (median) | call ms (min) |
|---|---|---|---|---|
| object | 8 552 348 | 34 | 230 | 209 |
| columnar | 4 552 422 | 51 (`columnarSet` from rows) | 74 | 72 |

A host that already holds columns builds the request without `columnarSet`'s pass over the rows. WASM at 500 000 and 1 000 000
nodes was not measured: the import of the graph in the module did not finish within the time given on the loaded machine (the
native rows above carry those sizes). Peak memory was not measured; the change log keeps the request's parts, and the columnar
request holds about half the text and no object per id.
