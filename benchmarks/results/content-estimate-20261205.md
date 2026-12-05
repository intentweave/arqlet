# Content estimate recalibrated for the columnar store (#344 item 1), 2026-12-05

`CONTENT_PER_PAYLOAD_BYTE` in `crates/runtime/src/estimate.rs` is the heap a session keeps per byte of the JSON text of a `change`'s
payload. It was 16.0, taken from the map form of the content (about 750 B per node against about 50 B of JSON, not calibrated with
`change` itself). Since #339 the content is stored in columns, so the figure over-estimated it. `MODEL_VERSION` goes from 2 to 3
(only the `content` part of `estimate` changes; the layout classes, floors and overview terms are as calibrated in
`memory-estimate-20261201.md`).

## Machine, build, inputs

- Apple M3 (arm64), macOS 26.0, rustc 1.99.0, Python 3.13.2, `--release`. Revision 49b9af6 plus this change (the measuring tool prints the
  payload bytes). The machine was shared; the figures are counted at the allocator and do not depend on load.
- Measurement: `benchmarks/session-memory/src/bin/content-memory.rs` (`ROW` lines): the counted heap the session keeps for the content
  (change log released, as the content alone is the question) against the JSON text of the payloads
  (`{"set": {"nodes": {...}}}`, in chunks of 10 000 nodes). Schemas as in `content-columns-20261201.md`: `uniform5`, `uniform20`, and
  `mixed` (10 kinds with keys of their own), the last with the nodes of the kinds taking turns (`interleaved`) and one kind after another
  (`blocks`); 10k, 100k and 1M nodes. Rows: `content-estimate-20261205-rows.jsonl`.
- Fit: `python3 benchmarks/memory-estimate/fit.py content benchmarks/results/content-estimate-20261205-rows.jsonl 16`. The constant is the
  highest ratio over the rows, rounded up to 0.5, so that with `MARGIN` (1.15) the estimate is at or above every row, as the layout
  classes are.

## Result

Highest counted/payload ratio 3.455, lowest 0.960; `CONTENT_PER_PAYLOAD_BYTE` 16.0 to 3.5.

| nodes | schema | order | counted / payload bytes | estimate / counted, before (16.0) | after (3.5) |
|---|---|---|---|---|---|
| 10 000 | uniform5 | interleaved | 1.88 | 9.81 | 2.15 |
| 10 000 | uniform20 | interleaved | 1.06 | 17.36 | 3.80 |
| 10 000 | mixed | interleaved | 3.45 | 5.33 | 1.17 |
| 10 000 | mixed | blocks | 3.45 | 5.33 | 1.17 |
| 100 000 | uniform5 | interleaved | 1.60 | 11.47 | 2.51 |
| 100 000 | uniform20 | interleaved | 0.96 | 19.16 | 4.19 |
| 100 000 | mixed | interleaved | 3.27 | 5.62 | 1.23 |
| 100 000 | mixed | blocks | 1.04 | 17.65 | 3.86 |
| 1 000 000 | uniform5 | interleaved | 1.80 | 10.20 | 2.23 |
| 1 000 000 | uniform20 | interleaved | 0.99 | 18.56 | 4.06 |
| 1 000 000 | mixed | interleaved | 3.31 | 5.56 | 1.22 |
| 1 000 000 | mixed | blocks | 1.10 | 16.74 | 3.66 |

Before: 5.3 to 19.2 times the counted heap; after: 1.17 to 4.19 times, never below. The spread comes from the content, not the
estimate: kind-specific keys under interleaved kinds cost about 3.3 B of heap per JSON byte (pages of 1 024 rows for each key), the
same keys in blocks about 1 B. The constant is set by the worst row, so the estimate stays safe for admission; an admission
that wants it tighter for a known schema can measure that schema with the tool above.

## Limits

- The rows are content of nodes set into a fresh session; a payload that changes existing values, or one for edges, is sized by the
  same constant without a measurement of its own.
- Only the `content` part changed: the estimate of a `change` without payload is as before. The estimate of a request that carries
  no payload is unchanged, so the admission and eviction numbers in tests that use no payload stay as they were (the runtime tests
  with payloads assert relations, not figures; a new test, `a_payloads_content_is_estimated_near_what_the_session_keeps`, asserts the
  estimate is at or above and within 4 times of what the session reports).
