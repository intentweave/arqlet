# Writes the view does not show, in place (#249), 2026-12-06

Provisional, indicative. Driver `crates/runtime/examples/patch_stream.rs` with `PHASES_ONLY=1` and (after) `STREAM=1` (the writes are
applied one after the other to the snapshot the host owns, through `patch_snapshot_in_place`, as a session does; before: each
write on the same base with `patch_snapshot`). Config `lp` (`localPatch`), variant `bind` (nodes 1000, edges 3000,
`edgesBindCommunities`; communities 431), `synthetic:N`, seed 7, release build (thin LTO), Apple M3, **shared and loaded machine
(load 8 to 25 during the runs; the after runs at 1M had load 19)**, times in ms, one stream per size, samples 3 to 5 (not medians
of a quiet machine). First view: 99 792 nodes / 559 boxes; 999 999 nodes / 5 boxes.

## Where a write at 1M spent its time before (add_node, one sample, `r.*` laps of `incremental::restructure`)

| step | ms |
|---|---|
| clone of the node list (`s.clone()`) | 36 to 40 |
| growth of the node and edge lists on the extend (realloc and copy) | 45 to 60 |
| restructure: integer passes over every node and edge (ends, parents, degrees, view, lookup) | about 100 |
| projection (`shown_nodes`, one walk over every edge) | 51 to 74 |
| rest (result, collapsed set, drops) | about 30 |

Edge writes also copied the whole edge list (1M edges with four strings each) and scanned it for ids.

## Result (write at the first view of the 1M source, nothing shown changes)

| size | write | before total | after total | stage before / after | project before / after |
|---|---|---|---|---|---|
| 100k | property / add_node / add_edge | 47 to 94 | 8 to 9 | 30 to 52 / 0.0 to 1.0 | 7 to 22 / 2.0 |
| 1M | add_node | 323 to 387 | 47 | 233 to 289 / 7 to 12 | 60 to 67 / 17 |
| 1M | add_edge | 347 to 392 | 39 to 40 | 255 to 293 / 0.02 | 58 to 68 / 17 |
| 1M | property (label) | 313 to 355 | 88 to 109 (first of the stream also builds the cache) | 212 to 264 / 0.02 | 65 to 74 / 42 to 52 (loaded) |

The first write of a session after an import pays for the cache (children, degrees, edge ids, first projection): at 1M 70 to 80 ms
for staging and the full projection once. 500k was not run (the machine was loaded; one stream of 1M took minutes).
`remove_node`, `remove_edge`, `changeEdges`, moves and writes into a container over `communities` members or whose lowest common
container is one still take the old path (remove_edge at 1M: 400 to 660 ms under load 25).

## What remains O(source) on the in-place path

- `add_node` renumbers the communities (the view's nodes are the source's, then the communities): one pass over the parents and the
  id table's slots, 7 to 12 ms at 1M.
- The collapsed set: `collapsed_ids` holds every collapsed container (hundreds of thousands at 1M): the filter, the set compare
  and the copy into the answer are O(containers), about 17 ms of the projection and some of the rest.
- Writes that change the view (a visible new node, a new node under an open container) fall back to the full projection.
