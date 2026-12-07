# Writes the view does not show, in place, after the review and the shared collapsed set (#249), 2026-12-07

Provisional, indicative. Continues `patch-in-place-20261206.md` (same driver, same dataset, same options). Driver
`crates/runtime/examples/patch_stream.rs` with `PHASES_ONLY=1`, `STREAM=1` (the writes applied one after the other to the snapshot
the host owns, through `patch_snapshot_in_place`) or `QUERY=1` (the writes go through an `EngineSession` that has answered a query:
`patchMs` is the session's `patch` operation with its query index carried, `queryMs` a query after it). Config `lp`, variant
`bind` (communities 431), `synthetic:N`, seed 7, `--release` (thin LTO) at revision 881aa84 plus the driver change (`QUERY=1`) of this
file's commit, Apple M3 (8 cores), macOS 26.0, rustc 1.99.0.

**Machine load.** The machine was shared. `uptime` during the runs: 1 minute load average 9.1 to 15.5 at the 1M runs and 9.7 at
the 100k runs (5 minute average 20 to 25 falling, the contacts sync that loaded it earlier had ended). Not a quiet machine: the
times are those of a machine with the load of about one process per core, one stream per size, 5 samples per kind.

## What changed since the first record

- A refused patch puts the source back into the allocation it came from (a `Weak` revision key, an index of the graph's address and
  the diff by key keep working); a snapshot whose graph is shared (clone, mark, stash, `Weak`) takes the other path.
- A session that answered a query (the query cache held the source `Arc`) and one that recorded a revision key (a `Weak`) take the
  path now: the cache and the key let go of the graph for a patch that only adds, and take the new one (or the old one back).
- The collapsed set is shared: the projection the last patch kept carries its collapsed set by `Arc` with a stamp (revision,
  layout version, source sizes, and the buffer and length of the snapshot's list of collapsed ids). A patch that finds the stamp
  continues it without reading, filtering or comparing the ids and moves the list from the snapshot it spends into the result.

## Result (write at the first view, nothing shown changes), total ms of the `patch` call

| size | write | first record (06 Dec, before the review) | after (stream) | after, session with a query | phases after: stage / project / view_options / local |
|---|---|---|---|---|---|
| 100k | add_edge | 8 to 9 | 4.0 | 5.4 to 5.7 | 0.01 / 0.9 / 0.25 / about 2 |
| 100k | add_node | 8 to 9 | 4.9 | 6.2 to 6.5 | 0.9 / 0.9 / 0.24 / about 2 |
| 100k | property | 8 to 9 | 3.9 | 5.3 | 0.01 / 0.9 / 0.22 / about 2 |
| 1M | add_edge | 38 to 40 | 4.6 to 5.5 | 5.7 to 7.3 | 0.01 / 0.9 to 1.4 / 1.6 / 1.1 to 1.4 |
| 1M | add_node | 46 to 50 | 12.1 to 16.4 | 13.2 to 17.1 | 7.4 to 11.2 / 0.9 to 1.0 / 1.6 / 1.1 to 1.2 |
| 1M | property (label) | 39 to 40 | 4.8 to 5.0 | 6.0 | 0.02 to 0.07 / 0.9 / 1.6 / 1.2 |

The first write of a session builds the cache (children, degrees, edge ids, first projection): at 1M 116 to 123 ms once (37 ms of
staging, 60 to 80 ms of the full projection); 100k 13.6 to 15 ms. The query session built its index once (`builds` 1 after 15
writes, `carried` 15; 232 ms at 1M, 12 ms at 100k) and answered a query after each write in 0.02 to 0.08 ms from it.
The target of the issue (20 to 30 ms for a small write the view does not show at 1M) is met by every kind measured, `add_node`
being the largest at 12 to 17 ms.

## What remains O(source) on the in-place path

- `add_node` renumbers the communities (the view's nodes are the source's, then the communities): one pass over the parents and the
  id table's slots, 7 to 11 ms at 1M. A patch that adds no node does not pay it.
- `view_options` scans the structured graph for bus lines (`any` over every node): 1.6 ms at 1M.
- The first write of a session (the cache).
- Writes that change the view (a visible new node, a new node under an open container) or turn a node into a container take the
  full projection; removals, moves, `changeEdges` and memberships take the old path (0.15).

## Checks that go with it

`fast_tests` (11 tests, also with `--features query`): the in-place path against the other on random streams with self-loops,
reverse and unresolved edges, weight 0, kind changes, lifting on and off; a refusal after the edit (the allocation of the source
and the structure as they were, the cache against a fresh one); the gate (clone, `Weak`, extra `Arc` of the source or the
structure); a session twin that holds a mark before every write (so the other path runs) over additions, removals, moves, changed
edges, toggles, option changes and queries; a query session that stays in place and carries its index; a refused patch that keeps
the query index and the revision key.
