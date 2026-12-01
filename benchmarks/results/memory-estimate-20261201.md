# A session's edit against the same edit through dispatch, and requests read without a JSON value (#248, #247, 2026-12-01)

Questions: does an edit in a resident session peak higher than the same edit through stateless `dispatch` (#248), and how
far does reading a request straight into its types (#247) lower the peak of a stateless edit? Both with answers
byte-identical, measured with the tools of #246 (`request-peak` natively, `wasm-peak.mjs` in WASM), and the estimate
(`estimate`) recalibrated where the measurement moved it.

## Machine, build, load

- Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0, Node v24.21.0.
- Revisions: "main" is `e27db45` (origin/main, 2026-12-01); "this change" is that revision with this pull request's
  changes. The same `request-peak` and `wasm-peak.mjs` (with the correction below) measured both: the main column is
  main's runtime built under the corrected tool, never an older number.
- Native: `benchmarks/session-memory`, `request-peak`, `--release`, counting allocator (heap bytes requested and not
  yet freed, exact, so the load does not change them). WASM: `arqlet-wasm`, `--release --features query`, Node, a fresh
  instance per request; a stateless edit's number is the growth of the linear memory (or the counted peak when larger),
  a session's edit the counted peak (`heapPeakBytes`) of the edit after a `load`.
- Load: one-minute load averages recorded per row of the calibration rows: 2.5 to 15.9 (native), 1.6 to 4.2 (WASM). Other
  agents' builds ran beside the sweeps. Counted memory does not depend on load; **no times are given here**.
- Graphs: `benchmarks/memory-estimate/datasets.py` (synthetic-20k and -50k, full-3000, code-50000 and the others of the
  calibration), `benchmarks/datasets/` (seeds in those scripts). Requests as in `memory-estimate-20261127.md`: the import
  and, on its snapshot, `toggle`, `direction`, a `patch` of ten nodes and ten edges, each through `dispatch` (the text with
  its snapshot) and in a resident session (the import, then each edit on the session's view, `scene: false`).
- Raw rows: `memory-edit-20261201-native.jsonl` (160) and `-wasm.jsonl` (124), field `variant`;
  `memory-estimate-20261201-native.jsonl` (570) and `-wasm.jsonl` (513), the recalibration's rows.

## Finding 1: the premise of #248 was a measurement error of `request-peak`

#246 reported a session's edit above the stateless one (114 000-node graph, `direction`: 541 MB in a session, 339 MB
through `dispatch`). The native stateless rows were taken with the base (the heap live before the request) read **before**
the request text was built, from a JSON value of the snapshot that was freed right after: the peak was counted above a base
that included that value, so it fell short by the value's size (several times the text; the text counted again). Taking the
base after the text is built and the value freed (`live() - text.len()`, the text counts) changes only the native stateless
rows. WASM rows were not affected (the text is built outside the module and counted by the linear memory).

The same request, same code, before and after the correction (synthetic-50k, limit 100, depth 0; MB):

| Edit | stateless, old base | stateless, corrected | session |
|---|---|---|---|
| toggle | 370.6 | 677.9 | 540.9 |
| direction | 327.5 | 616.0 | 523.4 |
| patch | 357.7 | 665.0 | 541.6 |

and the example of the issue (synthetic-114k, limit 100, depth 0, `direction`; rows of the first calibration against
this sweep, both revisions' own code): stateless 339.0 → **582.5**, session 541.1 → **472.2**. A session's edit does not
peak above the stateless one: in 40 of 41 rows above 8 MB of the new sweep it peaks below it (3 to 19 % on the views
measured here, 100 to 3 300 nodes), and far below it where the source is large and the view small (code-100000, `toggle`: 273.6 MB stateless, 8.1 MB session). The one exception is the `patch` of synthetic-20k at limit 1 000
(session 293.3 MB, stateless 241.5 MB): the session's patch is the third edit of a sequence, on a view of 1 698 nodes with one
container collapsed (the stateless one patches the import's view of 1 710 nodes, none collapsed). Not investigated; the
same row was 297.3 MB before this change.

## What a session keeps alive during an edit (#248)

Read from the code (`engine_session.rs`, `protocol.rs`) and from allocation traces of the 50k `direction`
(a counting allocator that records the allocations of 1 MB and more with their call stack; not kept: it was a probe):

| Held during an edit | Needed? | What was done |
|---|---|---|
| the snapshot of the session **and a deep copy of it** (`Request::from_value_on(&v, Box::new(current.clone()))`) | the first, to put back on a refusal; the copy, no | the edit runs on the session's snapshot itself, read against an empty one first, and the snapshot is handed back when the edit is refused (below) |
| the kept structure (the source graph's structured view and index) | by `toggle`, `reveal`, `direction`, `configure`: it is what they project from; `patch` builds its own (released since #268) | unchanged |
| the columns (`columns` request) | no, they are the drawing before the edit and are dropped when the edit answers | taken out for the duration and put back on a refusal (not built in the measured runs, so no number here) |
| overview session, content, change log, kept snapshots (`keep`) | yes: later requests continue from them, an answer changes if they go | unchanged |
| the layout's own working memory (placement, ordering of the whole structured view: 57 000 nodes for a 98-node first view of synthetic-50k) | it is the peak (492 of 523 MB) | not touched: the same layout code runs for the stateless edit |

The in-place edit: `handle_keeping` (`protocol.rs`) answers an edit of the snapshot in the request and hands the snapshot
back with the answer (a macro in each of the 17 snapshot-edit arms); the session reads the request first against an empty
snapshot, so a request it cannot read changes nothing, then moves its snapshot in. Not for `add` (its snapshot does not come
back) and not for a snapshot with bus lines (the edit expands them in place first, which would change the snapshot kept for
a refusal): those clone as before.

Peak of an edit, main against this change (MB, native counted heap, this machine; the `change` column is relative):

| Graph (limit) | Way | Edit | before | after | change |
|---|---|---|---|---|---|
| code-50000 (100) | dispatch | direction | 138.7 | 132.9 | -4.2 % |
| code-50000 (100) | dispatch | patch | 137.4 | 137.4 | +0.0 % |
| code-50000 (100) | dispatch | toggle | 144.7 | 137.3 | -5.1 % |
| code-50000 (100) | session | direction | 23.2 | 22.8 | -1.4 % |
| code-50000 (100) | session | patch | 35.1 | 34.8 | -1.0 % |
| code-50000 (100) | session | toggle | 5.1 | 5.0 | -3.2 % |
| full-3000 (3300) | dispatch | direction | 325.1 | 325.0 | -0.0 % |
| full-3000 (3300) | dispatch | patch | 325.1 | 325.0 | -0.0 % |
| full-3000 (3300) | dispatch | toggle | 346.9 | 346.8 | -0.0 % |
| full-3000 (3300) | session | direction | 303.0 | 284.9 | -6.0 % |
| full-3000 (3300) | session | patch | 321.6 | 303.5 | -5.6 % |
| full-3000 (3300) | session | toggle | 320.4 | 302.4 | -5.6 % |
| synthetic-20k (100) | dispatch | direction | 103.9 | 103.2 | -0.7 % |
| synthetic-20k (100) | dispatch | patch | 106.1 | 106.1 | +0.0 % |
| synthetic-20k (100) | dispatch | toggle | 106.3 | 104.5 | -1.7 % |
| synthetic-20k (100) | session | direction | 41.8 | 39.1 | -6.5 % |
| synthetic-20k (100) | session | patch | 48.9 | 46.2 | -5.5 % |
| synthetic-20k (100) | session | toggle | 37.6 | 35.0 | -7.1 % |
| synthetic-20k (1000) | dispatch | direction | 302.6 | 302.6 | -0.0 % |
| synthetic-20k (1000) | dispatch | patch | 241.6 | 241.5 | -0.0 % |
| synthetic-20k (1000) | dispatch | toggle | 237.3 | 237.2 | -0.0 % |
| synthetic-20k (1000) | session | direction | 295.9 | 291.7 | -1.4 % |
| synthetic-20k (1000) | session | patch | 297.3 | 293.3 | -1.4 % |
| synthetic-20k (1000) | session | toggle | 231.1 | 226.7 | -1.9 % |
| synthetic-50k (100) | dispatch | direction | 616.0 | 603.0 | -2.1 % |
| synthetic-50k (100) | dispatch | patch | 665.0 | 652.0 | -2.0 % |
| synthetic-50k (100) | dispatch | toggle | 677.9 | 664.9 | -1.9 % |
| synthetic-50k (100) | session | direction | 523.4 | 492.5 | -5.9 % |
| synthetic-50k (100) | session | patch | 541.6 | 510.6 | -5.7 % |
| synthetic-50k (100) | session | toggle | 540.9 | 510.0 | -5.7 % |

WASM (linear memory growth for a stateless edit, counted heap peak for a session's edit after a `load`):

| Graph (limit) | Way | Edit | before | after | change |
|---|---|---|---|---|---|
| code-50000 (100) | dispatch | direction | 133.7 | 130.5 | -2.4 % |
| code-50000 (100) | dispatch | patch | 133.4 | 133.4 | +0.0 % |
| code-50000 (100) | dispatch | toggle | 137.6 | 133.6 | -2.9 % |
| code-50000 (100) | session | direction | 13.1 | 13.0 | -0.9 % |
| code-50000 (100) | session | patch | 21.2 | 21.1 | -0.5 % |
| code-50000 (100) | session | toggle | 8.7 | 8.5 | -1.3 % |
| full-3000 (3300) | dispatch | direction | 297.8 | 297.7 | -0.0 % |
| full-3000 (3300) | dispatch | patch | 281.5 | 281.4 | -0.0 % |
| full-3000 (3300) | dispatch | toggle | 309.1 | 309.0 | -0.0 % |
| full-3000 (3300) | session | direction | 224.8 | 208.4 | -7.3 % |
| full-3000 (3300) | session | patch | 225.1 | 208.6 | -7.3 % |
| full-3000 (3300) | session | toggle | 241.8 | 225.3 | -6.8 % |
| synthetic-20k (100) | dispatch | direction | 95.6 | 95.2 | -0.4 % |
| synthetic-20k (100) | dispatch | patch | 97.0 | 97.0 | +0.0 % |
| synthetic-20k (100) | dispatch | toggle | 97.1 | 96.1 | -0.9 % |
| synthetic-20k (100) | session | direction | 29.8 | 27.6 | -7.5 % |
| synthetic-20k (100) | session | patch | 36.1 | 33.8 | -6.2 % |
| synthetic-20k (100) | session | toggle | 31.7 | 29.4 | -7.1 % |
| synthetic-20k (1000) | dispatch | direction | 280.9 | 280.8 | -0.0 % |
| synthetic-20k (1000) | dispatch | patch | 222.7 | 222.7 | +0.0 % |
| synthetic-20k (1000) | dispatch | toggle | 218.2 | 218.2 | +0.0 % |
| synthetic-20k (1000) | session | direction | 267.6 | 264.5 | -1.1 % |
| synthetic-20k (1000) | session | patch | 209.4 | 206.4 | -1.5 % |
| synthetic-20k (1000) | session | toggle | 204.9 | 201.8 | -1.5 % |

The session's edit saves the copy: 5 to 7 % of the peak for views from 100 to 3 300 nodes (native `direction` of
synthetic-50k 523.4 → 492.5 MB; full-3000 303.0 → 284.9 MB) and 1 to 2 % where the layout dominates (synthetic-20k at limit
1 000). The stateless rows change by under 1 % except where the trim below applies. The 6 % is what a copy of a view's
routes and geometry costs; it does not close the gap to a minimal edit, because the peak is the layout of the whole
structured view, which a session and a stateless call share.

## #247: reading what is left of the requests into their types

Since #268 a stateless edit with a whole snapshot is read into its types in one pass (`split_typed`). Two things were left:

1. **A snapshot that left its source out (`omitSource`/`sourceDigest`), with the graph beside it as `source`**, which is
   what a host that keeps the source graph and a backend without sessions send, went the general way: the whole request,
   the large source graph included, as a `serde_json::Value` first. It is now read in one pass too, snapshot and source graph
   both into their types (`split_typed_two`), with the checks of `attach_source` (digest, `resolved_source`), and anything the
   one pass refuses goes the general way, so errors are those of before (test
   `an_edit_with_a_lean_snapshot_is_answered_as_ever`, which also compares each request with the same request forced through
   the general way).
2. **Slack of lists read from text** (a list grows by doubling and keeps up to twice its room): the source graph of a
   stateless edit is held through the whole edit, so it is trimmed to its length after reading (`Graph::shrink_to_fit`),
   as an import's already was: 13 MB (2.1 %) off the 50k stateless peaks.

Stateless edits of a host that keeps the source (native counted heap, WASM linear memory; MB):

| Graph (limit) | Way | Edit | before | after | change |
|---|---|---|---|---|---|
| code-50000 (100) | dispatch | direction | 120.7 | 47.9 | -60.3 % |
| code-50000 (100) | dispatch | patch | 137.4 | 137.4 | +0.0 % |
| full-3000 (3300) | dispatch | direction | 322.8 | 325.0 | +0.7 % |
| full-3000 (3300) | dispatch | patch | 322.8 | 325.0 | +0.7 % |
| full-3000 (3300) | dispatch | toggle | 344.6 | 346.8 | +0.6 % |
| synthetic-20k (100) | dispatch | direction | 105.7 | 103.7 | -1.9 % |
| synthetic-20k (100) | dispatch | patch | 106.3 | 106.3 | +0.0 % |
| synthetic-20k (1000) | dispatch | direction | 308.3 | 308.2 | -0.0 % |
| synthetic-20k (1000) | dispatch | patch | 247.3 | 247.2 | -0.0 % |
| synthetic-20k (1000) | dispatch | toggle | 242.9 | 242.8 | -0.0 % |
| synthetic-50k (100) | dispatch | direction | 603.1 | 604.2 | +0.2 % |
| synthetic-50k (100) | dispatch | patch | 652.2 | 653.2 | +0.2 % |

| Graph (limit) | Way | Edit | before | after | change |
|---|---|---|---|---|---|
| code-50000 (100) | dispatch | direction | 106.4 | 42.7 | -59.8 % |
| code-50000 (100) | dispatch | patch | 131.7 | 133.3 | +1.2 % |
| full-3000 (3300) | dispatch | direction | 296.4 | 297.7 | +0.4 % |
| full-3000 (3300) | dispatch | patch | 280.3 | 281.4 | +0.4 % |
| full-3000 (3300) | dispatch | toggle | 307.7 | 309.0 | +0.4 % |
| synthetic-20k (100) | dispatch | direction | 98.2 | 97.6 | -0.6 % |
| synthetic-20k (100) | dispatch | patch | 99.2 | 99.4 | +0.1 % |
| synthetic-20k (1000) | dispatch | direction | 289.8 | 288.0 | -0.6 % |
| synthetic-20k (1000) | dispatch | patch | 230.6 | 230.6 | +0.0 % |
| synthetic-20k (1000) | dispatch | toggle | 226.0 | 226.0 | +0.0 % |

Where the parse is the peak (a large graph and a small view: code-50000, `direction`) the peak falls by 60 % natively
(120.7 → 47.9 MB) and in WASM (106.4 → 42.7 MB). Where the layout of the view is the peak (every other row) the parse is
no longer the maximum and the peak does not move; that is the answer to "close to the same edit in a session": a lean
stateless edit now costs its text and its types, and the layout. Not measured: the 1M graph, the Node adapter, resident
memory. Other stateless requests that carry a snapshot (`scene`, `trace`, `find`, `details`, `intent`, …; reads, not
edits) still read it as a value: left open.

`patch` through `dispatch` is unchanged (code-50000: 137.4 MB both ways): its peak is the patch applied to the graph
(a new source graph), not the reading.

## The estimate: model 2

Measuring again with the corrected base showed that the first calibration had **measured the native stateless edits too
low**, and, since the layout and runtime code had changed since 6aee0e3 (#232, #240, #243 and later), that the other rows
had drifted too. The estimates of model 1 (the engine of this branch before the recalibration) against the peaks of the
new sweep:

- native: 54 of 508 rows with an estimate below the peak (`fit.py check`), minimum 0.39 (stateless `direction`), 0.44 (`toggle`),
  0.47 (`patch`); the code indexes' stateless edits: code-50000 `direction` estimate 56.3 MB against 132.9 MB measured;
- WASM: 4 of 432 rows below, minimum 0.44 (stateless `direction`), 0.53 (`patch`), 0.56 (`toggle`).

Recalibrated on the sweep of the final code (native: 288 stateless rows, 282 session rows; WASM: 513 rows with the 114k
graphs now included; `fit.py report`, Python 3.13.2; `check_tables.py` confirms the engine's tables are what it prints), the
tables of both targets and `MODEL_VERSION` 2 are in `estimate.rs`. Layout model and class coefficients are new; the
`MARGIN` (1.15), the floor definition and the rest of the model are unchanged.

Native (counted heap), in-sample:

| Way | Operation | Rows | above 4 MB | estimate / measured above 4 MB: min | median | max | all rows: min | largest measured |
|---|---|---|---|---|---|---|---|---|
| dispatch | direction | 46 | 20 | 1.14 | 1.35 | 3.86 | 1.14 | 603 MB |
| dispatch | import | 47 | 20 | 1.14 | 1.73 | 3.89 | 1.14 | 562 MB |
| dispatch | overview | 6 | 6 | 1.14 | 1.14 | 1.15 | 1.14 | 633 MB |
| dispatch | patch | 45 | 20 | 1.14 | 1.37 | 3.33 | 1.14 | 652 MB |
| dispatch | refine | 38 | 11 | 1.27 | 1.55 | 2.47 | 1.27 | 264 MB |
| dispatch | toggle | 37 | 19 | 1.14 | 1.35 | 3.37 | 1.14 | 665 MB |
| session | direction | 46 | 16 | 1.15 | 1.72 | 4.49 | 1.15 | 492 MB |
| session | import | 47 | 19 | 1.12 | 1.53 | 5.72 | 1.11 | 562 MB |
| session | patch | 45 | 17 | 1.15 | 1.45 | 4.42 | 1.15 | 511 MB |
| session | toggle | 37 | 14 | 1.15 | 1.57 | 5.48 | 1.15 | 510 MB |

WASM (linear memory growth of a fresh instance; a session's edits: counted heap peak), in-sample:

| Way | Operation | Rows | above 4 MB | estimate / measured above 4 MB: min | median | max | all rows: min | largest measured |
|---|---|---|---|---|---|---|---|---|
| dispatch | direction | 46 | 20 | 1.14 | 1.36 | 3.89 | 1.14 | 519 MB |
| dispatch | import | 47 | 20 | 1.14 | 1.77 | 3.93 | 1.14 | 507 MB |
| dispatch | overview | 6 | 6 | 1.14 | 1.14 | 1.14 | 1.14 | 514 MB |
| dispatch | patch | 45 | 20 | 1.14 | 1.33 | 3.40 | 1.14 | 567 MB |
| dispatch | refine | 38 | 11 | 1.17 | 1.45 | 1.97 | 1.17 | 260 MB |
| dispatch | toggle | 37 | 19 | 1.14 | 1.34 | 3.51 | 1.14 | 599 MB |
| session | direction | 46 | 14 | 1.15 | 1.67 | 5.84 | 1.15 | 376 MB |
| session | import | 47 | 18 | 1.11 | 1.54 | 6.06 | 1.10 | 508 MB |
| session | patch | 45 | 16 | 1.15 | 1.51 | 5.32 | 1.15 | 411 MB |
| session | toggle | 37 | 14 | 1.15 | 1.43 | 6.04 | 1.15 | 426 MB |

(The session `refine` rows, calibrated with a small work budget, stay several times above their peaks, as before.)

**The final build against fresh measurements** (the build with model 2's tables; native and WASM, code-50000 at limit 100
and the graphs of the tables above): native every one of 32 rows at 1.12 to 2.16 times the peak; WASM code-50000 (import,
toggle, direction, patch, overview, and the session's import and edits) 1.11 to 1.42. The sweep's own rows carry model 1's
estimates (they were made by the build before the tables changed), so this check is a separate run.

**Leave one shape out** (`fit.py shapes`; with the floor; requests above 4 MB), and the hold-out of the review (code
indexes and synthetic-50k left out, with the margin). With the corrected stateless rows and the 114k WASM rows in the data
the shapes not in the fit are covered **less** than in the first calibration:

| Family left out | Target | Rows | with the floor: min | median | max |
|---|---|---|---|---|---|
| reference datasets | native64 | 7 | 1.19 | 2.27 | 12.31 |
| reference datasets | wasm32 | 6 | 0.88 | 1.47 | 2.60 |
| synthetic graphs | native64 | 125 | 1.10 | 2.97 | 375.55 |
| synthetic graphs | wasm32 | 112 | 1.06 | 3.02 | 33.94 |
| full layouts | native64 | 16 | 0.36 | 0.68 | 1.00 |
| full layouts | wasm32 | 16 | 0.36 | 0.68 | 1.42 |
| code indexes | native64 | 32 | 0.79 | 1.30 | 15.25 |
| code indexes | wasm32 | 27 | 0.57 | 1.25 | 6.24 |

Hold-out (code-10000, code-50000, code-100000, synthetic-50k left out): native dispatch `import` falls to 0.85 (code-50000 and
code-100000, 118.6 against 137.3 and 233.8 against 275.6 MB), every other native row at 1.04 or above; WASM dispatch `import` 0.74. The estimate is
still only as good as the shapes in its calibration (see the first results file); a host with another shape recalibrates.

## What changed in the code, and what did not

- `crates/runtime/src/protocol.rs`: `split_typed_two`, the one-pass read of a lean snapshot with its source, the trim of a read
  source graph, `handle_keeping` (the 17 snapshot-edit arms hand their snapshot back through the `edit!` macro).
- `crates/runtime/src/engine_session.rs`: the in-place edit, `empty_snapshot`.
- `crates/runtime/src/estimate.rs`: model 2 (tables, `MODEL_VERSION`), comments.
- Tools: `request-peak.rs` (the base correction, `REQUEST_PEAK_LEAN`), `wasm-peak.mjs` (`WASM_PEAK_LEAN`).
- Answers: unchanged. `tools/platform-parity.mjs --digest --node`: 65 requests, native = WASM = Node, 18 session requests
  byte for byte; against main's build 61 of the 65 digests are identical, and the four that differ are the `estimate`
  requests (model 2). A session sequence of 24 requests (import, toggles, directions, patches, refused edits, columns,
  `change`, `reveal`, `configure`, `filter`, `settle`, `pin`, `shape`, `refine`, `scene`) through `layout-command --sessions`
  gives the same output lines from main's and this build. Default fingerprints: 13 of the 15 views compared
  (`fingerprint_compare.py`, one repetition, threads 1 and 4), all identical; layerweave-code and synthetic-2k at limit 100 were not run.

## Checks run

- `cargo fmt --all -- --check`, `cargo check --workspace --locked`, `cargo test --workspace --profile fast --locked`: 1 391 passed, 0 failed
  (before and after the recalibration). The new tests (`an_edit_with_a_lean_snapshot_is_answered_as_ever`,
  `an_edit_in_place_gives_the_snapshot_back_when_refused`) and the estimate tests also ran in the debug profile.
- `sh apps/playground/build.sh examples/fixtures/small.json`: passed (smoke, revisions, UI regression, server tests, `node --test` 10/10).
- `node tools/platform-parity.mjs --digest --node` (release builds, Node module built with `--features query`): see above.
- `packages/engine-client` `node --test`: 178 passed. `examples/worker-pool`: its three tests pass; `node --test` in that folder does not
  exit afterwards (the file-level test stays pending until it is killed) with or without this change.
- The `layerweave-code` graph of the sweeps is the locally regenerated one (it drifts, see the project notes), as in the first calibration.

## Open

- A text-scan estimate, the RSS variant, the refinement's work budgets: as in the first results file.
- Stateless reads that carry a snapshot (`scene`, `trace`, `find`, `details`, `intent`) still go through a JSON value.
- The peak of an edit is the layout of the whole structured view (57 000 nodes for a 98-node first view of synthetic-50k):
  an edit that continues the layout of the view only, and not of the structure it was projected from, would cut it, and
  is a layout change, not a memory fix. Measured here: `set_direction` alone on a copy of the snapshot peaks at 492.8 MB, the
  session's edit at 523.4 MB before this change and 492.5 MB after.
- Not measured: 1M nodes, the Node adapter, resident memory, several sessions per process, a stateless edit at 114k in WASM
  (the module's 4 GiB; the 114k rows of the WASM sweep are imports and edits that fit).
