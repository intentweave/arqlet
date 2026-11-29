# Interned ids for the source graph, step 1 (#262, 2026-11-29)

Validation, the `GraphIndex` build, the import's selection and the communities' lookups moved from ordered maps of
strings to an interned id table (`arqlet_model::ids::IdIndex`, hashing, `u32` positions). A pure speedup: answers are
byte-identical (below). Provisional. Design and the order of the next steps: ADR 0019, addendum of 2026-11-29.

## Machine, build, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0, Node v24.21.0. **Shared and loaded**: other agents ran
  on it; the 1-minute load before each row is below (2.0 to 4.0; the profile runs and the identity scripts ran at a load up
  to 9).
- **Revision:** before = origin/main `f9c4cb3`, clean, `cargo build --release --locked -p arqlet-runtime --bin layout-command`
  (thin LTO). After = commit `ea793d1` (branch `interned-ids`, first commit of the PR; the rows of `interned-ids-20261129-after.jsonl` say `dirty` because the binary was built before it was committed, from the same sources), same build. The review fix (probe bound with a sorted-list fallback, see below) was measured again at 1M: `interned-ids-20261129-after-fix.jsonl`, built from the tree of the fix commit (uncommitted when measured; the commit is the one after `ea793d1`).
- **Graphs, first view, driver:** as in [throughput-1m-20261128.md](throughput-1m-20261128.md) (code-index shaped, seed 1,
  same SHA-256), native sessions, three repetitions, medians, overview left out. Before ran first, then after (not
  interleaved).

```sh
python3 benchmarks/scaling/throughput.py --sizes 100000 300000 1000000 --reps 3 --mode session --no-overview \
  --max-load 4 --max-wait 180 --binary BINARY --out benchmarks/results/interned-ids-20261129-{main-base,after}.jsonl
```

## Where the string keys cost (before; profile of one session at 1M)

`sample`, 1 ms, one repetition (a hand-driven session of the driver's messages; the driver's own `--profile-only` run
recorded no samples here, its rows are kept in `interned-ids-20261129-profile-main.jsonl` for the timings only). Import,
8.65 s wall: `validate` about 1.7 s of samples (BTreeMap of nodes, BTreeSet of edge ids), `NodeLookup::get` 0.93 s,
`prepare_import` itself 0.56 s (a map of every id's parent with cloned strings, a set of selected ids), `overview::ends_of`
and `index_of` about 0.45 s, `GraphIndex::of` 0.38 s; string comparison 43 % and allocator 10 % of the samples. Toggle,
reveal and patch (1.8 to 2.8 s): 1.3 to 1.5 s layout of the view, 0.3 s projection, string comparison 27 to 32 %, the rest
spread over the layout's own maps; the source graph's keys are no longer the main cost there (after #260 and #263).

## Result

Seconds, median of three (min-max), and the range of the 1-minute load before the rows.

| nodes | message | before: s (min-max) · load | after: s (min-max) · load | after / before |
|---|---|---|---|---|
| 100,000 | import | 1.09 (1.08-1.12) · 3.6-4.0 | 0.77 (0.76-0.80) · 2.5-2.6 | 0.71 |
| 100,000 | toggle-open | 0.55 (0.55-0.55) · 3.4-4.0 | 0.54 (0.54-0.55) · 2.5-2.6 | 0.99 |
| 100,000 | toggle-close | 0.51 (0.51-0.51) · 3.4-3.8 | 0.50 (0.50-0.51) · 2.5-2.6 | 0.99 |
| 100,000 | reveal | 0.56 (0.56-0.56) · 3.4-3.8 | 0.56 (0.56-0.56) · 2.5-2.6 | 0.99 |
| 100,000 | patch-small | 0.59 (0.59-0.60) · 3.4-3.8 | 0.58 (0.58-0.59) · 2.5-2.6 | 0.98 |
| 100,000 | patch-large | 0.77 (0.77-0.77) · 3.4-3.8 | 0.77 (0.76-0.77) · 2.5-2.6 | 0.99 |
| 300,000 | import | 2.83 (2.82-2.86) · 2.6-3.2 | 1.84 (1.83-1.86) · 2.4-2.4 | 0.65 |
| 300,000 | toggle-open | 1.16 (1.16-1.16) · 2.5-3.2 | 1.15 (1.14-1.16) · 2.4-2.4 | 0.99 |
| 300,000 | toggle-close | 0.99 (0.99-1.00) · 2.5-3.2 | 0.99 (0.98-0.99) · 2.4-2.4 | 0.99 |
| 300,000 | reveal | 1.10 (1.09-1.12) · 2.5-3.0 | 1.08 (1.08-1.08) · 2.3-2.4 | 0.99 |
| 300,000 | patch-small | 1.19 (1.19-1.22) · 2.5-3.0 | 1.18 (1.17-1.19) · 2.3-2.4 | 0.99 |
| 300,000 | patch-large | 1.22 (1.22-1.23) · 2.4-3.0 | 1.21 (1.20-1.21) · 2.3-2.4 | 0.99 |
| 1,000,000 | import | 8.71 (8.70-9.14) · 2.0-2.8 | 4.96 (4.91-5.15) · 2.3-2.5 | 0.57 |
| 1,000,000 | toggle-open | 2.37 (2.37-2.50) · 2.3-3.0 | 2.29 (2.28-2.31) · 2.3-2.6 | 0.96 |
| 1,000,000 | toggle-close | 1.89 (1.88-1.90) · 2.3-3.0 | 1.83 (1.82-1.83) · 2.4-2.6 | 0.97 |
| 1,000,000 | reveal | 2.26 (2.25-2.29) · 2.3-2.9 | 2.21 (2.19-2.25) · 2.3-2.7 | 0.98 |
| 1,000,000 | patch-small | 2.74 (2.71-2.81) · 2.2-2.8 | 2.67 (2.64-2.81) · 2.3-2.7 | 0.97 |
| 1,000,000 | patch-large | 2.67 (2.65-2.67) · 2.2-2.8 | 2.59 (2.57-2.61) · 2.3-2.7 | 0.97 |

Peak resident during the import (MB, polled, median):
- 100,000: import peak before 257 after 229; resident after patch-small before 388 after 373
- 300,000: import peak before 636 after 548; resident after patch-small before 1065 after 995
- 1,000,000: import peak before 1870 after 1784; resident after patch-small before 2664 after 2101

The import at 1M nodes goes from 8.71 to 4.96 s (-3.8 s), at 300k from 2.83 to 1.84 s, at 100k from 1.09 to 0.77 s. Toggle,
reveal and patch change by 1 to 4 % at 1M (within the noise of a loaded machine; their cost is the layout). The issue
estimated -3 to -5 s for import and patch: the import is there; the patch had already lost its source-graph work in #260, so
it has nothing left here, and its remaining 2.7 s is layout and projection (next steps 3 and 4 of the addendum).

Memory: the resident figures above are the process's (`ps`), which follows the allocator's behaviour and is noisy; the peak
of the import is 4 to 14 % lower (no cloned id strings for the selection). The heap a session keeps is unchanged by step 1
by construction (no table is kept; `benchmarks/session-memory` was not rerun). The 1M "resident after patch-small"
difference (2664 against 2101 MB) is allocator noise, not a result. Halving the heap needs the kept table and a shared id
store (steps 2 and later).

### After the review fix (1M, three repetitions, load 2.9 to 3.6)

Import 4.93 s (4.83-5.38) against 4.96 s before the fix and 8.71 s on main; toggle 2.29, reveal 2.21, small patch 2.70 s: the
probe bound (`MAX_RUN` 256) and the one pass over each table to find its longest run cost nothing visible.

## Byte identity (all against main f9c4cb3 unless noted)

- `benchmarks/scaling/patch_identity.py` and `reveal_identity.py`, release builds of main and of this tree, `--nodes 6000`
  (the default 20 000 did not finish within 20 minutes at a load of 9): all ten and six first views, every answer line identical.
- Default fingerprints: `bench` on the 15 views of `fingerprints-20261129-default-0.11.0.jsonl` (`--reps 1 --threads 1,4`),
  `fingerprint_compare.py`: identical 15 of 15.
- Rerun after the review fix: identity scripts (identical), fingerprints (14 of 15 identical; `layerweave-code`'s input had drifted in this worktree, so it was compared between release `bench` builds of main and of this tree on the same graph: identical), platform parity (51 of 51), workspace tests (fast) and model tests (debug).
- `tools/platform-parity.mjs --node` (native layout-command, WASM, native Node module): 51 of 51 identical, 11 session
  requests identical.
- `cargo test --workspace --locked --profile fast`: passes; `cargo test --locked -p arqlet-model` (debug) passes (the new
  `ids` tests included).
