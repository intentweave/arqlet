# `diff` of an unchanged or slightly changed revision (#354, 2026-12-01)

Before and after the row comparison and the row-by-row payload comparison, on the same machine, same inputs, binaries built
the same way. Answers are identical (twin tests, `crates/runtime/src/diff.rs`, module `twin`).

## Machine, build, inputs, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared and loaded**: `load1` is recorded in every raw row
  (`graph-diff-20261201.jsonl`); it ranged from 5 to 28 during the 200k rows and 6 to 24 during the 1M rows, so wall times are
  indicative only (the base and new runs of a pair alternate, so they see similar load; the counted heap is exact).
- **Revisions:** base = `c411191` (main when started, binary `graph-diff` built from it with this branch's
  `benchmarks/session-memory/src/bin/graph-diff.rs`), new = this branch (`diff-354`). Release, thin LTO, `CARGO_INCREMENTAL=0`.
- **Inputs:** the #249 graphs, seed 1 (SHA-256 in the rows), first view `limit 10000`, level of detail 1000/3000. Revision made by
  the tool: "empty" = the graph itself, "10 changes" = about 10 nodes changed (4 kinds of change), "1 %" = 1 % of the nodes.
  `payload` = every node has two properties, loaded as a payload after the import; the revision's payload is the complete table
  again, `tier` changed on every 1000th node. Medians of the runs shown (n in the raw rows; 2 runs at 200k, 1 to 2 at 1M, no
  payload rows at 1M: the runs took 4 min each under the load).
- **Tool:** `benchmarks/scaling/diff_compare.py` (one process per run), `graph-diff` modes `diff` (import, `payload`, `diff` without
  apply, `diff` with apply). Phase split (parse / validate / compare) from `graph-diff ... phases`.

## Results (seconds; peak MB above the baseline in brackets), step `diff` without apply

| Nodes | Payload | Revision | base | new |
|---:|---|---|---:|---:|
| 200 000 | no | empty | 0.171 (133) | 0.126 (112) |
| 200 000 | no | 10 changes | 0.172 (133) | 0.130 (112) |
| 200 000 | no | 1 % | 0.174 (134) | 0.132 (112) |
| 200 000 | yes | empty | 0.661 (385) | 0.224 (256) |
| 200 000 | yes | 10 changes | 0.651 (385) | 0.420 (362) |
| 200 000 | yes | 1 % | 0.866 (452) | 0.423 (436) |
| 1 000 000 | no | empty | 1.105 (569) | 0.697 (473) |
| 1 000 000 | no | 10 changes | 1.049 (569) | 0.762 (473) |
| 1 000 000 | no | 1 % | 1.086 (571) | 0.829 (473) |

`diff` with `apply` on an empty revision costs the same as without (nothing is applied): 200k 0.168 to 0.121 s, 1M 1.053 to 0.687 s.
With changes, apply is dominated by the patch path (1M: 4.7 to 4.6 s with 10 changes), which this change does not touch.

Phases at 1M, single process (load 10 to 12, indicative): reading the revision's JSON 0.32 s, `validate` and preparing 0.18 s,
comparison 0.425 s before and 0.07 s after for an unchanged revision (0.19 to 0.23 s with changes before the lookahead fix; the
final binary's phases were not repeated).

## Reading

- The comparison itself is no longer the largest part: 0.43 s to 0.07 s at 1M for an unchanged revision. What remains for 1M is
  parsing the revision's JSON (about 0.3 s) and validating it (about 0.2 s), both of the incoming graph and not avoidable by a
  faster comparison. The cost of "nothing changed" is therefore still O(revision) when the graph is sent: 0.7 s at 1M here against
  1.1 s (the external measurement of 1.3 s at 176k nodes was a different machine, graph and path, not reproduced here).
- With a payload the old path built the whole new content (a table and columns) and compared through copies of every row: 0.66 s to
  0.22 s at 200k for an unchanged payload, with 130 MB less peak. The payload is still parsed as a JSON value of the whole request
  (about 250 MB at 200k nodes), the remaining peak.
- The way to make an unchanged source cost nothing is not to send it: `revisionKey` (engine) and `SourceRevision.key` /
  `GraphSource.latestKey` (cache). That path was tested (`crates/runtime/tests/graph_diff.rs`, `source-cache.test.mjs`), not
  measured: it does no parsing and no comparison (an O(1) string compare in the session).
- Not measured: WASM, 300k, payload at 1M, repetitions beyond those listed, a quiet machine.

```sh
python3 benchmarks/scaling/diff_compare.py --base BASE_BIN --new NEW_BIN --out benchmarks/results/graph-diff-20261201.jsonl
python3 benchmarks/scaling/diff_compare.py --base BASE_BIN --new NEW_BIN --sizes 1000000 --reps 1 --payloads 0 --changes "10 changes" "1 %" --out benchmarks/results/graph-diff-20261201.jsonl
```
