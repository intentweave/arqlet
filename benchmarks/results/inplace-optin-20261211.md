# In-place writes as an opt-in per session (#551 follow-up), 2026-12-11

Driver: `crates/runtime/examples/regress_551.rs` (provisional, measures only), as in `regress-551-20261211.md`: a `SharedSessionStore` session
(what `createSession` on the native engine runs on) on a synthetic graph of 180 000 nodes (containment tree) and 400 000 edges, seed 551,
depth-0 view, import with `layout: "defer"`. Operations: `patch` adding 10 nodes and `changeNodes` of 10 labels, each with `layout` `now` and
`defer`; 5 repetitions, p50.

Builds compared (`fast` profile: optimisation level of release, no LTO):
- **default**: this branch, session opened with `Writes::Copy` (readers never wait, ADR 0041 decision 5);
- **opt-in**: this branch, `WRITES=inPlace` (`SharedSessionStore::open_with(Writes::InPlace)`);
- **v0.14.1** (d457f1b4): the driver copied in with the `Writes` lines removed (`store.open()`); its sessions edit in place.

Branch revision: head commit ad4ad157 of `inplace-optin` (base `origin/main` with #559 merged, plus the opt-in commits); the measured code equals 99679109 (ad4ad157 adds only the native test and these measurements). Machine: Apple M3, macOS, `CARGO_BUILD_JOBS=3`.
Two rounds, one after the other (not interleaved): within each round the three builds ran in sequence in the order default, opt-in, v0.14.1, one process each.

**Load: the machine was heavily shared (1-minute load average 22 to 39 during the runs), so wall time is not reliable. The instructions retired
(`proc_pid_rusage`, millions per call) are the figure to read.** Both rounds agree to within 2 %.

## Result (Minstr per call, p50; wall ms p50 of round 1 in brackets, at load 36 to 39)

| Operation | v0.14.1 | default | opt-in |
|---|---|---|---|
| `patch` add 10 nodes, `now` | 673 (50) | 1 189 (109) | 644 (48) |
| `changeNodes` 10 labels, `now` | 672 (51) | 1 157 (87) | 638 (48) |
| `patch` add 10 nodes, `defer` | 1 043 (63) | 450 (35) | 435 (31) |
| `changeNodes` 10 labels, `defer` | 1 015 (62) | 438 (30) | 422 (37) |

Round 2 (instructions): `patch` add 10 `now` 674 / 1 174 / 643; `changeNodes` `now` 675 / 1 159 / 641; `defer` rows 1 051 and 1 019 / 450 and 438 /
437 and 424 (v0.14.1 / default / opt-in).

## Reading

- With the opt-in the `now` rows cost what 0.14.1 cost (about 4 % fewer instructions: 644 against 673), against 1.75 times for the default.
  The gap of the default is the copy on write of ADR 0041 decision 5 (node list, community labels), which the take-out avoids.
- The `defer` rows were already below 0.14.1 in the default (the #551 fix); the opt-in takes a further 3 to 4 %.
- The opt-in costs readers: one that arrives during a write waits for it. This driver has no readers, which is the case the option is for.
  Concurrent reads and the held-reader fallback are tested in `shared_sessions.rs`, not measured here.

## Gates

- Default fingerprints: `sh benchmarks/run.sh` on a release build, compared with `fingerprint_compare.py` against
  `fingerprints-20261210-default-0.15.0.jsonl`: 14 of 15 views identical; `layerweave-code` is "input changed" (the dataset in this checkout is
  not the drifted 2778/8235 graph of the stored file; it is the local regenerated input and not touched by this change).
- The default path is unchanged: a session opened with `open()` takes the store-wide `in_place_from` value (`usize::MAX`) as before.
