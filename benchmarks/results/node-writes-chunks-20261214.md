# Node writes on chunks, deferred (ADR 0053 slice 4, #521/#528/#580)

Machine: Apple M3, 18 GB, macOS (Darwin 27.2), heavily shared (load average 20 to 80 during the runs), so instructions retired
(`proc_pid_rusage`) are the figure and CPU ms are only context.
Build: `--release`, `cargo build --release --locked -p arqlet-runtime --example regress_551`.
Revision: base `b3608eed` (origin/main) against the same revision plus the slice-4 working tree (branch `node-writes-chunks-0053`);
both built with the same driver (`crates/runtime/examples/regress_551.rs`, scenario `chunks`, `patch`, `change`).
Graph: `regress_551` synthetic graph, 180,000 nodes / 400,000 edges (3 interleaved rounds, base and new alternating, 5 reps each,
p50 per call), and 1,000,000 / 2,200,000 (one round, 3 reps). Sessions: the shared store (what `createSession` runs on) and,
marked "direct", an `EngineSession` without the store's weighing after each request.
Raw rows: `/tmp/rounds2_180k.jsonl` (not kept in the repository); the tables below carry the numbers.

## 180k / 400k, store mode, Minstr p50 per call (round 1 / 2 / 3)

| operation | base | new |
|---|---|---|
| patch add 10, defer | 328 / 325 / 327 | 63 / 63 / 70 |
| patch add 1000, defer | 372 / 365 / 365 | 93 / 92 / 93 |
| change 10 labels, defer | 330 / 327 / 327 | 65 / 64 / 65 |
| write add 10, defer (later writes of a stretch) | 334 / 343 / 341 | 64 / 64 / 64 |
| write add 1000, defer | 380 / 376 / 388 | 93 / 92 / 93 |
| write change 10 labels, defer | 326 / 347 / 346 | 68 / 67 / 68 |
| write remove 10, defer | 413 / 409 / 411 | 216 / 215 / 214 |
| first write of a stretch (enters chunks) | 218 / 218 / 225 | 1210 / 1120 / 1184 |
| first flat read after a write (materialise) | 192 / 193 / 180 | 709 / 815 / 708 |
| layout after one write | 857 / 853 / 853 | 1357 / 1415 / 1394 |
| patch add 10, now | 913 / 902 / 907 | 931 / 901 / 924 |
| patch add 1000, now | 964 / 956 / 962 | 960 / 956 / 975 |
| change 10 labels, now | 920 / 911 / 911 | 927 / 908 / 928 |

Direct session (no store weighing), same graph: add 10 deferred 311 against 36, add 1000 deferred 351 against 63,
change 10 deferred 312 against 36, remove 10 deferred 393 against 186, first write 313 against 469, first flat read
65 against 1,418, layout after one write 716 against 2,063. `now` unchanged (581 to 588 on both).

## 1M / 2.2M, store mode, one round, 3 reps, Minstr p50

| operation | base | new |
|---|---|---|
| write add 10, defer | 1,604 | 421 |
| write add 1000, defer | 1,939 | 395 |
| write change 10 labels, defer | 1,837 | 365 |
| write remove 10, defer | 2,059 | 1,181 |
| first write of a stretch | 1,485 | 7,401 |
| first flat read after a write | 646 | 4,844 |
| layout after one write | 10,297 | 14,185 |

## What this says

- A deferred node add or change is about 5 times cheaper at 180k (about 330 down to about 64 Minstr) and about 4 to 5 times
  cheaper at 1M. It is not yet independent of N: at 20k the same write costs 4 to 7 Minstr (direct), at 180k 35 to 64.
  Profiled residue (`sample`, add 10, direct): the clone and drop of `Pending` (its `BTreeSet<String>` sets grow with the
  length of the stretch, per write), the id table extension, and the store's weighing of the session (store mode only).
  These were not removed in this slice.
- Removal is NOT tombstoned. It halves the cost (the writes beside it no longer copy the flat graph) but `plan` still scans
  the node and edge lists and `take_sorted` renumbers: O(N). Tombstones are left to a follow-up.
- The first write of a stretch costs more than before (it cuts both flat lists into chunks), and the first flat read after a
  write costs more (it joins them again): both O(N), once per stretch of deferred writes. With a single write per layout the
  whole write-plus-layout pair is slower than the flat path (about 1,100 + 1,360 against 330 + 850 Minstr at 180k); it breaks
  even at about 2 writes per layout and wins from there. Hosts that write once and lay out at once should not use `defer`.
- `layout: "now"`, and sessions with communities, are unchanged (they keep the flat path).

## Fingerprints

`bench` release with `--features benchmark-timings`, `--limit 100 --reps 1 --threads 1,4`, 14 views, compared with
`fingerprint_compare.py` against `fingerprints-20261212-default-0.16.0.jsonl` and `fingerprints-20261210-default-0.15.0.jsonl`:
"metadata only 14" against both (geometry identical). `layerweave-code` not run (local dataset drift, not comparable).
