# Controller resync on `cache.view(...).refresh()` (#403), 2026-12-10

Question: when the source moved on, `refresh()` handed the controller the whole `exportSnapshot()` (`controller.adopt`: the engine
exports it, the client parses it, `load` puts it back into the same session, then the scene is drawn). Does that matter next to the
rest of the refresh, and is a lighter hand-over worth building?

**Machine and load: Apple M3 (8 cores), macOS, heavily shared. The 1-minute load average was 165 to 226 during the runs (other agents'
builds and tests), so every time below is wall time under heavy contention and carries a factor of several; read the ratios, not the
milliseconds.** One run of three repetitions per size, no warm-up run; medians of the three, all three in the jsonl.
Revision: `45f4651` plus the working tree of branch `small-0-15-403-481` (before its commit). Build: `node packages/node/build.mjs
--profile fast --features query` (release optimisation level, no LTO, `CARGO_INCREMENTAL=0`), native engine (`@arqlet/node`), Node 24.21.
Driver: `benchmarks/controller-resync.mjs --nodes 10000,100000,1000000 --reps 3 --out ...` (raw rows:
[controller-resync-20261210.jsonl](controller-resync-20261210.jsonl)). WASM was not measured.

Input: generated hierarchical graph (quaternary containment tree, 2.2 random edges per node, fixed seed), a source cache with the
default on-demand layout and `importLimit` 1,000 (so the view is a levelOfDetail of 997 boxes and the session holds the whole graph). Five writes
(a new leaf under a container with an edge to an old leaf) make one new revision per repetition. Two `cache.view` handles on the one
entry take each revision, one with `resync: 'snapshot'` (what `refresh()` did until now) and one with `resync: 'log'` (the new
default). The diff and the layout it leaves pending are done first, on their own (`cache.use`), so that each handle times only its
hand-over: `refresh()` from the call to the controller's published scene.

| nodes | snapshot as JSON | diff (own) | layout (own) | hand-over, whole snapshot | of it: export, load | hand-over, from the log |
|---|---|---|---|---|---|---|
| 10,000 | 2.5 MB | 47 ms | 727 ms | 85 ms | 39 ms, 40 ms | 5.9 ms |
| 100,000 | 22.4 MB | 1.34 s | 6.65 s | 3.64 s | 2.35 s, 1.32 s | 21.9 ms |
| 1,000,000 | 231 MB | 19.6 s | 33.0 s | 43.4 s | 31.7 s, 11.3 s | 96.9 ms |

Reading:
- **It matters.** The whole-snapshot hand-over is 9 % of the refresh at 10k (85 of 859 ms), 31 % at 100k (3.6 of 11.6 s) and 45 % at 1M
  (43 of 96 s), where refresh is the diff, the layout and the hand-over. It grows with the source graph, not with the view: the view is
  997 boxes at every size, the snapshot carries the whole graph (231 MB at 1M). An earlier unpaired pass (same machine, load 100 to
  180) showed the same shape; there the layout fell inside `exportSnapshot`, which is why this run makes it first on its own.
- The lighter hand-over is 6 ms, 22 ms and 97 ms: one `changesSince` (a few bytes when nothing but the five writes is in the log)
  and the controller's own redraw. It no longer scales with the graph. It still costs the scene read at the end (`settle`), which both
  ways pay and which is in both columns.
- One more cost, once: the handle reads the log's head when it is created (`content({nodeIds: []})`, 0.8 ms, 22 ms, 0.9 s at 10k, 100k,
  1M; the first bounded read builds the source's id tables, which a query would build as well).
- Order: the `log` handle runs first in each repetition because the whole-snapshot hand-over loads into the shared session, which
  clears its change log at that point (a handle behind it then falls back to the snapshot, correct but not what is measured). The
  second handle may profit from caches the first warmed; with 6 to 97 ms against 85 ms to 43 s that cannot change the reading.

What was built (provisional, `@arqlet/engine-client`): `cache.view(id, {resync: 'log' | 'snapshot'})` (default `'log'`) and
`controller.resync()`. With `'log'` and a refresh that took a new revision of the same entry (not an import, a load or a recovery),
the cache asks the session's change log whether it covers the gap since the controller last took it (`changesSince(sequence)` with
`ok`, no `resync`, `changes` present); then the controller is not handed a snapshot but draws again from the session
(`controller.resync()`: highlight, details and scene are asked as after any change; history stays). Where the log does not cover the
gap (released log, an engine without it, a `load` into the session in between) the whole snapshot is handed over as before and the
log's head is read again. `refresh()` answers which one it was (`resync: 'log' | 'snapshot'`). Stale steps stay stale: a step that
started on the older revision is refused by the engine's revision check as after `adopt`, and a step queued before the refresh is
cancelled by `cancel()` as before (tests `cache-view-resync.test.mjs`, in both modes with the same outcomes). All three deployment
modes: the cache works on whatever session it is given; the operations it calls (`content`, `changesSince`) are session operations
that go through `dispatch`, in the WASM engine, `@arqlet/node` and the backend's session process alike. The WASM engine was not
measured (the saving there is not the export alone: the snapshot also crosses the worker boundary).

Not covered: the resync from the patch contents (the log is used to prove continuity, not to apply changes: the controller shares
the entry's session, so there is nothing to apply); a controller that holds its own session apart from the entry (it has no log to
ask and keeps `adopt`); idle-machine times.
