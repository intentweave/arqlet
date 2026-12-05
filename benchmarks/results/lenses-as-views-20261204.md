# Lenses as views over a shared source: memory, open, switch, export, import (#430), 2026-12-04

Provisional; single runs, not a claim for other hardware or graphs. Synthetic data only.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0). `UV_THREADPOOL_SIZE=16`. **Load average at the runs: 32 to 35** (other work on the machine, several agents), so times are inflated and noisy; the 100k run was done twice (the first run
  had a 136 s "open source from the full set", which was the lens-set reader holding the 94 MB set as a JSON value; fixed by reading it as text, see below; the other lines of both runs agree within the noise: first overview 6.7 s and 9.6 s, 15.1 s and 16.2 s, 14.5 s and 14.8 s).
- Build: `node packages/node/build.mjs --profile fast` (optimisation level of release, no LTO; same arithmetic as release), branch `lenses-as-views-430` on origin/main 7750115, the tree of the commit that adds this file.
- Driver: `benchmarks/lenses-as-views.mjs --graph FILE` (raw lines: `lenses-as-views-20261204-10k.jsonl`, `-100k.jsonl`).
- Data: the leaves (`n*`) of a `benchmarks/generate.py` graph without containers and without edges to containers or unresolved ones. 10k: `synthetic(10000, seed 13)` from `generate.py` (10 000 nodes, 29 095 edges; written outside the repository, not a stored dataset). 100k: `benchmarks/datasets/synthetic-100k.json` (100 000 nodes, 290 522 edges).
  Three lenses of the same nodes: `containers` (the dataset's own groups, up to three levels), `hashed` (two levels, 16 and 128 groups), `blocks` (groups of 200 consecutive ids). Overview options `{communities: 0}`, one thread.
- Memory is the live heap of the native module (its counting allocator, read with a `memory` request on a probe session: bytes allocated and not freed, not the resident size of the process), as a difference. Times are the wall clock of one call.

## Memory

| nodes | source (graph, read structures) | open a lens view (idle) | lens view after its first overview, per view (containers / hashed / blocks) | 3 lens views together | one session that holds a lens (graph and overview) |
|---|---|---|---|---|---|
| 10k | 10.2 MB | 0 MB | 11.1 / 9.2 / 9.3 MB | 29.6 MB | 21.0 MB |
| 100k | 108.1 MB | 0 MB | 118.7 / 97.1 / 100.6 MB | 316.4 MB | 233.7 MB |

An open lens view that has not laid out holds nothing of the graph (0 MB, the lens definition is the registry's). After its overview it holds the cluster hierarchy, which is the graph with the groups added (a copy of about
the graph's size: this is most of the figures above), the places and the last answer as text (the drawing: 0.7 to 0.95 MB at 10k, 7.9 to 11.3 MB at 100k). So an extra lens view costs about as much as the source itself on these graphs, not a
fraction of it: what it saves against an extra *session* is the second copy of the graph that a session keeps (one session 233.7 MB, source plus one lens view 108.1 + 118.7 = 226.8 MB, but each further lens view is 97 to 119 MB and
each further session another 234 MB). Making the hierarchy share the graph's nodes is not done; it would be the next lever (not measured).

## Time

| nodes | open a lens view (no overview) | first overview, per view (containers / hashed / blocks) | session: first overview with its graph | session: switch to another lens (new overview; hashed, blocks, back to containers) | kept drawing of an open lens view (`exportLens`) |
|---|---|---|---|---|---|
| 10k | 1.8 to 2.9 ms | 0.67 / 0.88 / 1.42 s | 0.75 s | 1.48 / 2.54 / 1.60 s | 27 to 31 ms |
| 100k | 19 to 29 ms | 6.7 / 15.1 / 14.5 s | 7.4 s | 18.1 / 15.6 / 6.6 s | 0.31 to 0.42 s |

The first overview of a lens view is what a session pays for the same lens (a lens view's 6.7 s against 7.4 s, 15.1 s against 18.1 s, 14.5 s against 15.6 s at 100k, within the noise of the load). **Switching between open lens views costs the
host nothing**: it keeps the drawings it was given. A host that has to ask the engine for a view's kept drawing gets it with `exportLens` (0.3 to 0.4 s at 100k, which is the serialization of 16 to 25 MB: a snapshot, not a layout); a session shows another lens by a
new overview (6.6 to 18 s at 100k). Opening another lens view lays out only that view (the 100k lines above: each first overview is one lens, the earlier views are untouched, checked by the byte-identical `exportLens` in the test `switching_between_open_lens_views_lays_nothing_out`).

## Snapshots

| nodes | lean snapshot of one view (the drawing, its state, the source's name) | export | import (same revision) | export of the restored view | full set (graph, lenses, 3 views) | export | open a source from it |
|---|---|---|---|---|---|---|---|
| 10k | 2.2 MB (graph 2.5 MB) | 48 ms | 56 ms | 49 ms, identical | 8.6 MB | 216 ms | 312 ms (3 views, 22.9 MB) |
| 100k | 24.6 MB (graph 26.2 MB) | 346 ms | 465 ms | 317 ms, identical | 94.0 MB | 1.85 s | 3.15 s (3 views, 251.7 MB) |

The lean snapshot names the source instead of copying the graph, but it holds the drawing and the clusters' ids and places, so it is of the size of the graph on these graphs (the first lens here: 24.6 MB against a 26.2 MB graph); the saving is the graph, which a host
that has the source does not need, and which the full set adds (94.0 MB for three lens views and the graph). Import restores the exported drawing: the restored view's export equals the original's bytes (the `identical: true` lines). A write to the source and a carry
overview of a lens view afterwards: 81 ms at 10k, 725 ms at 100k.

## Findings

- The full-set reader first took the 94 MB text as a JSON value, cloned the graph into the open request and each snapshot into a view request: 136.5 s at 100k on a machine under load (memory pressure, not an algorithm: 10k took 0.4 s). It now reads the set as text (the graph and the
  snapshots are handed on as raw text, and the set's export writes the graph straight to text): 3.15 s.
- Per-lens memory is dominated by the hierarchy's graph copy, not by the drawing; sharing it is open.
- No per-lens cache keyed by the source revision was built (#376): a lens view keeps its latest drawing; a host that wants an older revision's drawing keeps the snapshot.
