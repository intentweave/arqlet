# Interned ids for the source graph, step 2: the import's structure and index (#262, 2026-11-29)

The import's hierarchy and structure work moved from copies of the graph, ordered maps and repeated id lookups to one id table
and positions. A pure speedup: answers are byte-identical (below). Provisional. Step 1: [interned-ids-20261129.md](interned-ids-20261129.md);
design and order of work: ADR 0019, addendum of 2026-11-29.

## Machine, build, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0. **Shared and loaded**: other agents built and ran on it. The
  1-minute load before each row is in the table (3.3 to 4.5); the profile runs of step 0 ran at 4 to 7.
- **Before:** origin/main `fa08361`, `cargo build --release --locked -p arqlet-runtime --bin layout-command` (thin LTO). **After:**
  branch `interned-ids-2`, commit `7e56836` (the rows say `dirty`: untracked files only, the binary was built from the commit's
  sources), same build.
- **Graphs, first view, driver:** as in [throughput-1m-20261128.md](throughput-1m-20261128.md) (code-index shaped, seed 1, same
  SHA-256 `29444589...`), native sessions, `--mode session --no-overview`, the driver waited for load below 4 before each run.
  **Interleaved** before/after per repetition: 100k and 300k three rounds, 1M six rounds (three more were added after the first
  three showed a wide spread in `patch-large`). Medians, (min-max), then the range of the 1-minute load before the rows.

```sh
python3 benchmarks/scaling/throughput.py --sizes 100000 300000 1000000 --reps 1 --mode session --no-overview --max-load 4 \
  --max-wait 240 --binary BINARY --out ROUND-FILE.jsonl     # one call per binary and round, alternating
```

Raw rows: `interned-ids-step2-20261129-{before,after}.jsonl` (all rounds concatenated).

## Step 0: where the 1M import went (main `fa08361`, before)

Temporary `Instant` timers around the stages of `prepare_import` and `select_visible` (not committed; `sample` through the
driver's `--profile` wrote no samples on this machine), one 1M import in a native session, release, load 4 to 7, so the figures
are indicative. The import answered in 7.96 s wall at that load (5.93 s median at a load of 3.4 to 4.0 in the table below). Milliseconds:

| stage | ms | what |
|---|---|---|
| `validate` | 310 | node and edge id tables, parent walk, endpoint checks |
| `structured` | 1 220 | **`with_given_groups`, `with_community_containers_except` (hierarchy of all 1M ids, a set of all ids, a second build) and `with_partial`: three copies of the 1M-node graph when nothing is divided** |
| `GraphIndex::of(view)` | 400 | owned `BTreeMap<String, usize>` (clones every id) and a table |
| `initially_collapsed_indexed` (budget collapse) | 460 | per edge end walks up; two `Vec` allocations per lifted edge |
| ranks + outer | 50 | |
| neighbours of the units | 350 | `BTreeMap<u32, BTreeSet<u32>>`, 3M id lookups |
| seeds, selection back to ids | 360 | a `BTreeSet<String>` of all 1M selected ids |
| flags for the selection (`prepare_import`) | 305 | a third id table, 1M parent lookups, 3M end lookups |
| `collapsed` set | 100 | a `BTreeSet<&str>` of all view ids |
| `validate` of the view again | 300 | the view is the source graph itself |
| projection and merge | 440 | `merge_aggregated_pairs` puts all 1.5M source edges into an ordered map |
| layout of the bounded view | 2 160 | not touched here |
| request parse, answer, process (wall minus the above) | about 1 200 to 1 500 | derived, not measured directly |

Hierarchy build in the sense of #249's correction: the `structured` row (1.2 s) plus the index, the budget collapse and the
selection that read it. The communities' Louvain does not run here (the first view's `communities` divides nothing).

## What changed

1. `structured` hands the graph on as it is (`Cow`) when nothing is divided; `with_community_containers_cow` first checks by
   position whether any container has more children than the threshold (`has_container_over`), so no hierarchy is built.
2. The index is made from what `validate_resolved` found (its id table, each node's parent and each edge's ends by position):
   `GraphIndex::resolved`. `NodeLookup::Shared` holds that table (`ids::Table`, 8 bytes a node) instead of the node indices in
   id order, so no sort of all ids (**breaking, provisional**: `get` returns `Option<usize>`, `values()` sorts, the `Index` impl
   is gone; CHANGELOG).
3. `select_visible` returns flags by position, orders only the units the first view shows, keeps neighbours in vectors, and
   reads the ends from the index; `prepare_import` applies the selection with the selection's index (no new table), skips
   the second validation when the view is the source graph, and keeps the source graph and its index as one `Arc` when the
   selection keeps every node.
4. `initially_collapsed` (budget collapse): `container` from the index, the lifted ends found by a climb on depths (no `Vec`).
5. `merge_aggregated(_pairs)`: the original ends of the few projected edges found by hashing their ids and one pass over the
   source edges, not an ordered map of all of them.
6. `lookup_after` (patch, reveal): the old table with the new ids placed in a copy when no node moves, otherwise a new table.

## Result

Seconds, before: main `fa08361`; after: `7e56836`. Medians (min-max) and the load range; the last column is the number of
repetitions (before/after).

| nodes | message | before: s (min-max) · load | after: s (min-max) · load | after / before | reps |
|---|---|---|---|---|---|
| 100,000 | import | 0.84 (0.83-0.94) · 3.6-4.0 | 0.71 (0.70-0.72) · 3.5-4.0 | 0.84 | 3/3 |
| 100,000 | toggle-open | 0.58 (0.58-0.61) · 3.7-4.1 | 0.58 (0.56-0.58) · 3.5-4.0 | 0.99 | 3/3 |
| 100,000 | toggle-close | 0.54 (0.53-0.57) · 3.7-4.1 | 0.53 (0.51-0.53) · 3.5-4.0 | 0.99 | 3/3 |
| 100,000 | reveal | 0.59 (0.59-0.62) · 3.7-4.1 | 0.58 (0.57-0.59) · 3.5-4.0 | 0.98 | 3/3 |
| 100,000 | patch-small | 0.63 (0.62-0.68) · 3.7-4.1 | 0.61 (0.60-0.62) · 3.4-4.0 | 0.97 | 3/3 |
| 100,000 | patch-large | 0.82 (0.81-0.87) · 3.7-4.1 | 0.80 (0.78-0.81) · 3.4-4.0 | 0.98 | 3/3 |
| 300,000 | import | 2.00 (1.97-2.14) · 3.7-4.0 | 1.50 (1.50-1.51) · 3.4-4.0 | 0.75 | 3/3 |
| 300,000 | toggle-open | 1.23 (1.22-1.26) · 3.7-4.2 | 1.20 (1.16-1.20) · 3.3-4.0 | 0.97 | 3/3 |
| 300,000 | toggle-close | 1.05 (1.04-1.08) · 3.7-4.2 | 1.03 (1.03-1.03) · 3.3-4.0 | 0.98 | 3/3 |
| 300,000 | reveal | 1.18 (1.16-1.19) · 3.7-4.3 | 1.14 (1.13-1.15) · 3.3-4.0 | 0.96 | 3/3 |
| 300,000 | patch-small | 1.27 (1.26-1.33) · 3.7-4.3 | 1.24 (1.23-1.26) · 3.3-4.2 | 0.98 | 3/3 |
| 300,000 | patch-large | 1.29 (1.28-1.32) · 3.7-4.3 | 1.25 (1.25-1.30) · 3.5-4.2 | 0.97 | 3/3 |
| 1,000,000 | import | 5.93 (5.45-6.75) · 3.4-4.0 | 3.83 (3.52-4.14) · 3.6-4.1 | 0.65 | 6/6 |
| 1,000,000 | toggle-open | 2.53 (2.36-2.82) · 3.4-4.2 | 2.50 (2.40-2.66) · 3.6-4.1 | 0.99 | 6/6 |
| 1,000,000 | toggle-close | 2.00 (1.86-2.25) · 3.4-4.4 | 1.96 (1.88-2.12) · 3.6-4.1 | 0.98 | 6/6 |
| 1,000,000 | reveal | 2.50 (2.34-2.81) · 3.3-4.4 | 2.40 (2.26-2.68) · 3.6-4.1 | 0.96 | 6/6 |
| 1,000,000 | patch-small | 3.02 (2.77-3.31) · 3.3-4.5 | 2.91 (2.75-3.23) · 3.7-4.3 | 0.96 | 6/6 |
| 1,000,000 | patch-large | 2.94 (2.72-3.12) · 3.5-4.5 | 3.14 (2.72-3.55) · 3.7-4.3 | 1.07 | 6/6 |

Peak resident during the import and resident after `patch-small` (MB, polled `ps`, medians; noisy, allocator-dependent):
- 100000 before import peak MB 221 resident after patch-small MB 362
- 100000 after import peak MB 172 resident after patch-small MB 319
- 300000 before import peak MB 555 resident after patch-small MB 924
- 300000 after import peak MB 398 resident after patch-small MB 797
- 1000000 before import peak MB 1576 resident after patch-small MB 2018
- 1000000 after import peak MB 1011 resident after patch-small MB 2043

The 1M import goes from 5.93 to 3.83 s (-35 %; the step-1 report had 4.96 s for its "after" on a quieter machine and 8.71 s
for main, so this machine is slower at this load: compare the rows of one table only), 300k from 2.00 to 1.50 s, 100k from
0.84 to 0.71 s. Toggle, reveal and the small patch are unchanged to 4 % faster (probably because the projection finds ids by hash, not by a binary search over strings; not isolated). **`patch-large` at 1M is 7 % slower in the median (2.94 against 3.14 s) with a wider spread after
(2.72 to 3.55 s, before 2.72 to 3.12 s) and no change at 100k and 300k: not resolved by these six repetitions (load 3.5 to
4.5)**; a suspect is the copy of the 32 MB table in `lookup_after`/`Table::extended` plus a table build in the patch's own
structure, to be measured separately before it is called a regression or noise. The import's remaining time at 1M after this
step, from the same timers (ms): request parse and answer about 1 100, layout 1 550, validation 260, budget collapse 220,
projection and merge 230, the rest under 120.

## Byte identity

| check | against | result |
|---|---|---|
| default fingerprints, 15 views, `bench --reps 1 --threads 1,4`, datasets generated from a v0.11.0 worktree | `fingerprints-20261129-default-0.11.0.jsonl` | 13 identical, `layerweave-code` and `synthetic-2k` metadata only (`sourceBounded`), as on main; new file `fingerprints-20261129-interned-ids-2.jsonl` |
| `patch_identity.py`, 10 first views, 23 answers each | release build of main `fa08361`, `--nodes 20000` and `--nodes 100000` | every view identical |
| `reveal_identity.py`, 6 first views | same, 20000 and 100000 | every view identical |
| `tools/platform-parity.mjs --node` (profile `fast` builds with `query`) | native = WASM = Node module | 60 of 60 identical, 13 session requests byte for byte |
| import answer size at 1M (driver, every round) | before and after | 2 191 790 bytes in both |

Not run: a Linux or Windows build (the parity script compares native with WASM on one platform, as CI does per platform).

## After review: the table without a copy, patch-large re-measured (same day)

Review found three things, all fixed: `Table::extended` skipped the long-run check (a patch could add ids that merge clusters), a
patch with removals hashed all 1M ids again, and every pure add copied the 32 MB table. Now `Table::extended` keeps the base
table shared and gives the added ids a tail of their own (built with `build_keep`, so with its flood check and sorted
fallback; a tail over a quarter of the base builds everything anew); `Table::renumbered` renumbers the slots of the old table in
one pass (removed ids leave a `GONE` slot, only the new ids are hashed, with the run check afterwards); `lookup_after` is told by
the patch whether anything moves (`!any_gone` and no old communities) instead of testing every position; `NodeLookup::len` is O(1).
New tests: colliding ids added later (by `extended` and by `renumbered`) end in the sorted fallback, and both functions equal a
new build.

Re-measured at 1M, **main `ead547c`** (which now contains the deferred layout of #297) against this branch merged with it
(commit after `7e56836` plus the merge; release, thin LTO), six rounds, main first in each round, not alternated in order; load
2.6 to 3.8 (the machine was quieter than for the table above). Medians (min-max), load range. Raw rows:
`interned-ids-step2-20261129-review-{main,branch}.jsonl`.

| nodes | message | main: s (min-max) · load | branch: s (min-max) · load | branch / main | reps |
|---|---|---|---|---|---|
| 1,000,000 | import | 5.35 (5.19-5.56) · 2.8-3.8 | 3.41 (3.28-3.57) · 2.7-3.6 | 0.64 | 6/6 |
| 1,000,000 | toggle-open | 2.39 (2.31-2.44) · 2.8-3.6 | 2.33 (2.25-2.44) · 2.7-3.7 | 0.97 | 6/6 |
| 1,000,000 | toggle-close | 1.90 (1.85-1.95) · 2.8-3.6 | 1.82 (1.78-1.89) · 2.7-3.7 | 0.96 | 6/6 |
| 1,000,000 | reveal | 2.31 (2.26-2.59) · 2.8-3.4 | 2.20 (2.15-2.38) · 2.8-3.7 | 0.95 | 6/6 |
| 1,000,000 | patch-small | 2.86 (2.80-3.19) · 2.6-3.4 | 2.67 (2.53-3.14) · 2.8-3.5 | 0.93 | 6/6 |
| 1,000,000 | patch-large | 2.69 (2.64-5.03) · 2.6-3.5 | 2.71 (2.52-2.92) · 2.7-3.5 | 1.01 | 6/6 |

`patch-large` shows no regression here: main's runs were 2.78, 2.74, 5.03 (an outlier), 2.64, 2.64, 2.64 s, the branch's 2.70,
2.71, 2.57, 2.75, 2.92, 2.52 s. The 7 % in the first table was therefore not reproduced; whether it was noise or the 32 MB copy
(now gone) is not separable from these data, and the earlier run of that table stays as recorded. Byte identity again, on the
review build: default fingerprints 13 identical and 2 metadata only (`fingerprints` run of this build, same as main), `patch_identity.py`
(10 views) and `reveal_identity.py` (6 views) at 20,000 nodes against main `ead547c` identical, `platform-parity.mjs --node`
60 of 60 (profile `fast`). `cargo test --workspace --locked --profile fast` (54 test binaries) and
`cargo test -p arqlet-runtime --features query --profile fast` pass; the model tests also in debug.
