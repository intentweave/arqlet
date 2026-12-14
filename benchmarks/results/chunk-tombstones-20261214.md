# Node removal as tombstones on the chunks (ADR 0053 slice 5, #778)

Machine: Apple M3, 16 GB, macOS (Darwin 27.2), heavily shared (1-minute load average 10 to 100 during the runs, other agents compiling and
measuring), so instructions retired (`proc_pid_rusage`) are the figure; CPU ms are only context.
Build: `--release` (`cargo build --release --locked -p arqlet-runtime --example regress_551`), both binaries from the same driver
(`crates/runtime/examples/regress_551.rs`, new scenario `removal`).
Revision: base = `beba8b56` (origin/main) plus the driver; new = branch `chunk-tombstones-778` on `beba8b56` (working tree, before the
commit; a later edit of `cap.rs` only, which a session without a cap never reaches, came after the binary was built).
Sessions: the shared store (what `createSession` runs on), `limit` 10,000, levelOfDetail depth 0, `layout: "defer"`, `scene: false`.

## What is measured

Driver scenario `removal`: per repetition, a layout; one write adds W x K leaf nodes (each with two edges: one to an old node and one to
the next added node, so each removal drops its edges too) and a layout (setup, outside the figure); then the figure starts: W deferred
writes that each remove K of those nodes, and one layout. K = 10 or 1,000 nodes a write, W = 1, 10 or 100 writes per layout. The layout is
in the figure (it makes the flat form again and, on the new path, drops the tombstones). The first four writes of a stretch take the flat
path (`CHUNK_AFTER`), so a stretch of 1 write is the flat path on both sides.

## 180,000 nodes / 400,000 edges, Minstr per stretch (p50 of 3 repetitions in each of 5 interleaved rounds, base then new)

| K nodes x W writes | base (5 rounds) | new (5 rounds) | median change |
|---|---|---|---|
| 10 x 1 | 1,649 to 1,659 | 1,648 to 1,654 | +0.1 % (unchanged) |
| 10 x 10 | 7,077 to 7,106 | 6,292 to 6,386 | -10.7 % |
| 10 x 100 | 28,628 to 28,826 | 10,972 to 10,990 | -61.8 % |
| 1,000 x 1 | 1,670 to 1,679 | 1,671 to 1,676 | 0.0 % (unchanged) |
| 1,000 x 10 | 7,783 to 7,936 | 6,705 to 6,753 | -13.9 % |
| 1,000 x 100 | 69,622 to 70,576 | 22,413 to 23,404 | -67.3 % |

Medians: 10 x 100 28,778 to 10,984; 1,000 x 100 69,767 to 22,840. What is left of the 100-write stretches is not the removal alone: the
fixed cost of a chunked deferred write (about 63 Minstr, `node-writes-chunks-20261214.md`), the entry into the chunks, and the layout
(1,000 to 1,400 Minstr each at 180k); the 1,000 x 100 stretch also lays out 100,000 more nodes in the setup's graph. A per-write figure is
not derived here.

## 1,000,000 nodes / 2,200,000 edges (one round, p50 of 2 repetitions; K x W = 1,000 x 100 left out, 100,000 added nodes)

| K nodes x W writes | base | new | change |
|---|---|---|---|
| 10 x 1 | 15,136 | 15,150 | unchanged |
| 10 x 10 | 46,862 | 40,848 | -12.8 % |
| 10 x 100 | 171,877 | 66,981 | -61.0 % |
| 1,000 x 1 | 14,864 | 14,768 | unchanged |
| 1,000 x 10 | 47,147 | 41,320 | -12.4 % |

## Reading the table

- A stretch of one write is unchanged by design (the flat path). A stretch of 10 gains 11 to 14 %: four flat writes, the entry into the
  chunks, then six writes that no longer scan or renumber.
- The long stretches are where removal was O(N): the base cost grows with W by about one pass over the lists per write, the new cost by
  the cost of a chunked write.
- Not measured: the removal of a container with a large subtree (the walk goes through the index; the depth bound of 8 levels is
  unchanged), a stretch that mixes reads (each read of the lists drops the tombstones: O(N) once, which is what the base paid per
  removal), a refusal while chunked (still one flat copy per revision), WASM, Linux.

## Not changed, measured elsewhere

Default fingerprints (`benchmarks/fingerprint_compare.py`, `bench` of the base and of the new build on the same datasets, 19 views
(13 datasets at limit 100, layerweave-code 25 / 50 / 100, synthetic-2k 25 / 50 / 100), one repetition, threads 1 and 4): 19 of 19
identical. The tombstones are only on the deferred-write path, which `bench` does not take: the check shows that the shared types
(`ChunkedVec`, `Table`, `SourceGraph`) did not change what layout reads.

## Review follow-ups (PR #791)

- `compact_chunks` takes the source out of the snapshot and moves its strings (`Arc::try_unwrap`, a clone only when a revision is held).
  Peak resident set of a whole `removal` run at 180k/400k (`/usr/bin/time -l`, one repetition, release, loaded machine; the largest
  stretch is 1,000 x 100): 1,605 MB before, 1,591 MB after (-0.9 %), instructions of that stretch 22,357 against 22,372 Minstr. The
  scenario ends each stretch with the layout, whose flat form (`SourceGraph::flat`, `to_graph`) is a copy that this change does not touch,
  and which sets the peak; the move saves memory where `compact_chunks` runs (a query, payload or content request after removals), which this
  driver does not do. `SourceGraph::dense` cannot move out of a shared reference and still clones.
- A removal that names an id that is not there (or twice) no longer builds the index before it is refused. Driver scenario
  `refused_removal` (6 valid deferred writes behind a layout, then three refused removals): 678 Minstr for the three at 180k/400k with this
  change; that is the copying path of a refusal while chunked (one flat copy per revision, unchanged, see above), not the index. Not
  measured against the version before this change (it needs a build of the earlier commit).
