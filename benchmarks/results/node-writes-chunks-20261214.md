# Node writes on chunks, deferred (ADR 0053 slice 4, #521/#528/#580), adaptive switch

Machine: Apple M3, 18 GB, macOS (Darwin 27.2), heavily shared (load average 20 to 80 during the runs), so instructions retired
(`proc_pid_rusage`) are the figure and CPU ms are only context.
Build: `--release`, `cargo build --release --locked -p arqlet-runtime --example regress_551`.
Revision: base `b3608eed` (origin/main) against the same revision plus the slice-4 working tree (branch `node-writes-chunks-0053`);
both built with the same driver (`crates/runtime/examples/regress_551.rs`, scenario `chunks`, `patch`, `change`).
Graph: `regress_551` synthetic graph, 180,000 nodes / 400,000 edges (3 interleaved rounds, base and new alternating, 5 reps each,
p50 per call), and 1,000,000 / 2,200,000 (one round, 3 reps). Sessions: the shared store (what `createSession` runs on) and,
marked "direct", an `EngineSession` without the store's weighing after each request.
Raw rows: `/tmp/rounds2_180k.jsonl` (not kept in the repository); the tables below carry the numbers.

## Adaptive switch (the result that counts)

The first version entered the chunked state with the first deferred write of a stretch; one write per layout then cost 4 to 5
times what it did (tables further down, "always chunked"). The shipped version keeps the first `CHUNK_AFTER = 4` deferred writes
of a stretch on the flat path (a stretch ends at a layout or any other read of the source graph) and starts the chunks with the
fifth. Why 4: entering plus the first flat read costs about 1,400 Minstr at 180k, a flat deferred write about 330, a chunked one
saves about 250 to 270, so the chunks pay back after about 5 or 6 chunked writes; four flat writes first bound the loss of a
stretch that ends at the switch to about 2 times, and stretches of up to 4 writes are unchanged.

Whole stretch (W deferred writes of 10 nodes, then one layout), 180k nodes / 400k edges, release, Apple M3 (loaded), Minstr p50,
3 interleaved rounds (base = origin/main `b3608eed` + the same driver; new = this change). Driver scenario `stretch`.

| writes per layout | base (3 rounds) | new (3 rounds) | change |
|---|---|---|---|
| 1 | 1050 / 1055 / 1055 | 1054 / 1051 / 1053 | unchanged |
| 2 | 1380 / 1379 / 1379 | 1381 / 1372 / 1378 | unchanged |
| 10 | 4005 / 4003 / 4002 | 4239 / 4008 / 4146 | +4 % (inside the noise of the loaded machine; direct session +7 %) |
| 100 | 33731 / 33688 / 33827 | 9697 / 9844 / 9826 | -71 % |

Direct session (no store weighing): 1 write 1015 against 1016, 2 writes 1323 against 1324, 10 writes 3794 against 4047 (+7 %),
100 writes 31600 against 7198 (-77 %).

Single operations with the switch (store mode, per call): first write of a stretch 212 / 212 / 224 against 226 / 227 / 218, layout
after one write 841 against 841, first flat read 175 against 166 to 315: all unchanged within noise. After the switch (add 1,000
or change 10, with the chunks entered by the earlier writes of the run): add 1,000 357 against 91, change 10 labels 329 against 64,
remove 10 395 against 208. `write_add_10_defer` in this table is 3 reps behind a layout, so it is still on the flat path (writes 2
to 4): 313 against 311; it is not a measure of the chunked write, which the stretch of 100 shows.

The 10-write stretch is the weak point of the threshold: it sits at the break-even (4 flat writes, then the switch and 5 chunked
writes). A lower threshold would win there and lose on stretches of 3 or 4 writes; a higher one loses less on 10 but gains less on
100. 4 was kept because stretches of 1 to 4 writes are unchanged, which was the requirement.

1M nodes / 2.2M edges, store mode, one round of 2 reps (p50, Minstr), same stretch scenario:

| writes per layout | base | new | change |
|---|---|---|---|
| 1 | 11,830 | 11,727 | unchanged |
| 2 | 13,337 | 13,278 | unchanged |
| 10 | 27,659 | 28,509 | +3 % |
| 100 | 190,757 | 61,940 | -68 % |

Refused deferred writes (review follow-up; driver scenario `refused`: 4 or 6 valid writes behind a layout, then three refused writes
in a row, 180k/400k, 3 interleaved rounds, Minstr p50 for the three): after 4 valid writes (where the chunks would start) store mode
173 against 245, direct 41 against 114 (the first version of the switch made the chunks for the refusal and took them back: about
1,000); after 6 valid writes (chunked) store 173 against 571, direct 41 against 508: the first refusal makes the flat form of the
chunked whole graph (O(N), about 470 Minstr, memoised for that revision and reused by the layout), the others are cheap. Stretch
numbers re-measured with the same build (store: 1 write 1,054 against 1,052, 2 writes 1,381 against 1,376, 10 writes 3,922 against
4,166 (+6 %), 100 writes 33,112 against 9,813 (-70 %)).

Removal is not tombstoned: it stays O(N) (the node and edge lists are scanned for the subtree and renumbered). 400 down to 208
Minstr here is only the saving of the flat copy. It gets its own issue.

## Always chunked (the first version, kept for comparison)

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
