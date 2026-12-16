# Pinned reads and held revisions, S0 of ADR 0054 (#788 step 1)

Date: 2026-12-16. Provisional. Branch `write-s0-788`, based on `52407ad1`.

## What was measured

`shared_sessions::tests::pinned_readers_do_not_slow_a_write` (ignored test, `ARQLET_S0_NODES`, `ARQLET_S0_FACTOR`):
a session of 200,000 nodes (bounded import, limit 200, whole graph in chunks, deferred writes), revision budget of 64 kept
revisions. Eight threads read the revision they pinned as hard as they can (`diffRows` and `exportRows`, limit 1000, named by
`expectedRevision`, answers checked byte for byte against the first answer). One writer thread does 15 deferred single-node
patches (`layout: "defer"`); medians of 15, after a warm-up round of 15.

```
cargo test --release --locked -p arqlet-runtime --lib -- --ignored --nocapture pinned_readers
```

## Machine and load

Apple M3 (8 cores), macOS, `cargo test --release` (thin LTO), revision `52407ad1` plus the S0 change. **Not idle:** load average
29 to 55 during the run (other agents' builds), so the figures are an upper bound on the interference and not a clean result.
One run, no repetition.

## Result

| | median | min | max |
|---|--:|--:|--:|
| write alone | 1.14 ms | 1.02 ms | 6.77 ms |
| write with 8 pinned heavy readers | 1.18 ms | 1.02 ms | 3.51 ms |

Factor 1.04 (stated limit of the test: 3). 50 pinned reads were answered while the 15 writes ran; each equalled the serial
answer. The writer takes no lock the readers hold: the reads clone an `Arc` of the revision under the short lock and answer from it.

Also measured, node adapter (`packages/node/pinned-reads.test.mjs`, fast profile, loaded machine, 20,000-node `query`
that runs for minutes on the loaded machine): the write sent after the slow read finishes before it, and the read answers byte for
byte as the same read on an untouched session. Wall times of that test are not a measurement (load).

## Weights by part (test `a_kept_revision_weighs_what_it_does_not_share_by_part`, 3,072 nodes, chunks of 1,024 / 2,048)

A kept revision beside the published one, `RevisionWeight`:

- after one deferred add: one node chunk and one edge chunk unshared (`chunks` between one and two chunk allocations of each list,
  `tails` the spines, tombstone bits and non-list parts of the graph), `flat` 0, `dense` 0; total under half of the whole graph.
- after a write that changes every node: `chunks` at least three node chunks; the kept revision before it, weighed again beside the
  new published one, also at least three.
- the flat form (a reader made it) and the compact twin (tombstones, read by position) are their own parts
  (`memory::tests::a_held_source_weighs_what_the_published_one_does_not_share_by_part`); a flat session weighs the entries of the
  lists after their shared prefix as `flat`.

Weighing again costs a pointer comparison per chunk (each revision remembers the weight of its own chunks); a flat-form change
that copies the lists is weighed once, O(entries).

## Checks

- Default fingerprints against `fingerprints-20261216-default-0.18.0.jsonl`: `target/release/bench`, 13 small datasets, limit 100,
  threads 1,4, one rep: `summary: identical 13` (`fingerprint_compare.py`). `synthetic-2k` and `layerweave-code` not run.
- Unit tests: `cargo test --profile fast -p arqlet-runtime --lib` 330 passed; the new tests also in the debug profile (51 passed in
  `shared_sessions` and `memory`).
- `packages/node`: `pinned-reads`, `heavy-reads`, `concurrent` tests pass (native module built with `--features query`).

## Known limit

Known limit: a pinned read whose structure is cold and cannot be built from the pinned revision alone (`prepare_read_shared` builds only into an empty store; a partial or stale store, an open build, a property index a query builds for itself) is answered by the writer under its lock, only while the session still stands at that revision, so it serializes with writes; otherwise it is refused `superseded` with the revision number. No writer-free build exists for those yet.

## Not done

A budget option of `openSession`; a read that waits when the budget is exceeded (the budget is soft for pinned revisions, they are
held until their reader ends); a handle other than a read in flight; an idle-machine repetition of the table above.
