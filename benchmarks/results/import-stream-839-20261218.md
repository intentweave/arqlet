# Streamed structure-only import (#839, #971, 2026-12-18)

What this measures: the peak live heap, the held heap and the RSS of an import with `limit: 1000`, `layout: "defer"`, `scene: false`,
`graphForm: "compact"` (a structure-only session), on the typed path (the request read into a `Graph`, validated, selected, then
compacted) and on the streamed path (the request read one node and one edge at a time into the compact columns, `import_stream`).
Bytes of one build on one machine; nothing else is claimed.

## Acceptance criteria (written first, as requests through the engine)

`crates/runtime/tests/import_stream.rs`. The reference is the same request run as a JSON value (`run_value`, the general reading that
builds the typed graph, which is what `dispatch` of a request with `graphForm` gave before); the candidate is its text (`run`).

1. The import answer (`kept`, `dropped`, `layoutPending`, and so on) is byte-identical, for limits 1, 7, 200, 1000 and 3999 on a graph
   with containment trees, cycles, a self-loop, parallel edges, weights, shapes and labels with escapes.
2. `memory` after the import and after the reads is identical (the session holds the same bytes), and so are `find`, `neighbourhood`,
   `details` (node and edge), `scene` (refused on the compact form), `export` and a second `import` that replaces the first.
3. Whatever the streamed path cannot prove equal is decided by the typed path on the same text: a repeated or empty node id, a parent that
   is no node, a containment cycle, an end that is no node, weight 0, a repeated edge id, an open end (`target: null`), a triangle or polygon,
   other graph fields (`defaultDirection`, `buses`), edges before nodes, `options`, `omitSource`, `nextMark`, unknown request fields,
   `limit` 0, not a whole number, as large as the graph or larger, `layout: "now"`. A unit test (`import_stream::tests`) checks that the plain
   request is the one the streamed path takes (the integration tests cannot tell the two paths apart by their answers).

## Conditions

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and loaded**: 1-minute load average 15 to 34 during
  the runs. Heap figures are exact and do not depend on load; RSS does (macOS keeps freed pages), read the RSS columns as indications.
- **Build:** `cargo build --release -p arqlet-runtime --example structure_memory --features query,graph-form-env --locked` (thin LTO), one
  binary for both rows of a shape. The typed path is selected with `IMPORT_FLAT_PATH=1` (new in the driver: it adds `"options": {}` to the
  request, which the streamed path does not take); the streamed path is the default of that binary. The 180,000-node before figures
  also agree with `import-peak-839-20261217.md` (429.2 and 209.5 MB).
- **Inputs:** `structure_memory gen SHAPE FILE` (seed 583): `graph180k` 180,000 nodes, 400,000 edges (long shared-prefix ids, 174.4 MB of
  JSON), `short180k` the same counts with ids like `method:<16 hex>` (65.1 MB), `short1m` 1,000,000 nodes and 2,200,000 edges (359.1 MB).
- **Command:** `[IMPORT_FLAT_PATH=1] STEPS=import GRAPH_FORM=compact structure_memory session FILE`, one process per cell, one run each
  (the heap figures are deterministic). Peak = peak live heap of the process during the import, request included (the host's string stays
  alive during the import: 174.4 MB on `graph180k`); held = live heap after the request is dropped; RSS = above the start of the process
  after the import. MB = 10^6 bytes.

## Result

| shape | peak, typed path | peak, streamed | change | held (both) | `memory` total (both) | maxRSS, typed to streamed |
|---|--:|--:|--:|--:|--:|--:|
| `graph180k` | 429.3 | **282.8** | -34.1 % | 19.06 | 21,322,674 | 714.6 to 445.0 |
| `short180k` | 209.5 | **125.4** | -40.1 % | 23.05 | 24,158,215 | 379.1 to 197.0 |
| `short1m` | 1,180.1 | **695.9** | -41.0 % | 121.74 | 122,878,372 | 1,452.4 to 811.8 |

The session holds the same bytes on both paths (`memory` total identical to the byte; held heap within 100 bytes). The RSS above the start
after the import is a retained-pages figure (`graph180k`: 440.0 and 442.7 MB), not a result: maxRSS, which counts the peak, falls with it.

Without the request (the host's string), the transient of the import above its held size is `graph180k`: 235.8 to 89.4 MB (peak minus
174.4 MB request, minus held: 429.3 - 174.4 - 19.1 = 235.8 and 282.8 - 174.4 - 19.1 = 89.4), `short180k`: 121.0 to 37.0 MB.

## What is left of the peak (`IMPORT_HIGHS=1`, `graph180k`, streamed)

1. The request text, 174.4 MB: owned by the host. A host that hands the engine bytes without a string copy, or a request in chunks
   (#971's `import` that takes chunks), is the next step; this change reads one text in one pass.
2. The byte arenas of the node ids and the parents' ids (34.9 MB each at their largest, grown by doubling: two of them are alive at the
   peak, and a growth briefly holds the old block and the new one). Cheaper: the parent as a position when it names an earlier node, and
   a reserve from the length of the text.
3. The selection's working set in `select_connected_by` (a list of 800,000 `&str` ends, 12.8 MB, and the pairs of ranks, 6.4 MB).
4. The table of ids (4 MB), the compact columns while they grow (about 19 MB), the table of edge ids for the uniqueness check (4 MB).

## What the streamed path takes, and what it leaves to the typed path

Only the plain request: fields `op`, `graph` (`nodes` then `edges` and nothing else), `limit`, `scene`, `layout: "defer"`, `graphForm:
"compact"`; no `options`, `omitSource`, `nextMark`, `timings`; a session without a memory cap (`sessionLimit`); a bound below the node
count that the selection and its ancestors do not fill. The decision is made by reading the text; a request that is refused anywhere on the
way is read again by the typed path, which gives its answer and its refusal (no semantic decision was taken: a structure-only session skips
nothing that the typed path checks; the streamed path checks the same things on the columns, or leaves the request to the typed path).
The cost of a request left to the typed path is the wasted streamed read (a refused graph is read twice).

## Gates

- `cargo fmt --all -- --check` clean. `cargo test --workspace --profile fast --locked --no-fail-fast --features arqlet-runtime/query`: no
  failing test binary. New tests (`import_stream` unit test, `tests/import_stream.rs`) also run in the debug profile.
- `CompactGraph::build_by` is now the steps of `CompactBuilder` (one code path for the typed and the streamed build); the compact tests
  of `arqlet-model` pass and the `memory` totals above are those of the earlier build (21,322,674 and 24,158,215).
- Default fingerprints: no layout code is touched (the selection is the same function over a different reader, with its reference test
  `select_connected_equals_the_selection_by_id_maps`).
- `ARQLET_PARITY_PROFILE=fast node tools/platform-parity.mjs --node` (fast builds of layout-command, arqlet-wasm for wasm32 and arqlet-node, all with `--features query`): 259 of 259 identical between native and WASM, node text identical.
