# Lens views that share the graph (#376): memory and first overview, 2026-12-05

Provisional; single runs, not a claim for other hardware or graphs. Synthetic data only.

- Machine: Apple M3, 8 cores, 16 GB, macOS (Darwin 25.0). `UV_THREADPOOL_SIZE=16`. **Load average at the runs: 10 to 16** (other work on the machine), so times are inflated and noisy; the memory figures are the live heap and do not depend on the load.
- Build: `node packages/node/build.mjs --profile fast` (optimisation level of release, no LTO), branch `lenses-shared-376` on origin/main e108c87.
- Driver: `benchmarks/lenses-as-views.mjs --graph FILE [--memory-only]` (the `--memory-only` flag is new: it stops after the lens views' first overviews; raw lines in `lenses-shared-20261205-*.jsonl`).
- Data and lenses as in `lenses-as-views-20261204.md`: the leaves of a `benchmarks/generate.py` graph, three lenses (`containers`, `hashed`, `blocks`), overview options `{communities: 0}`, one thread.
  100k: `benchmarks/datasets/synthetic-100k.json` (100 000 nodes, 290 522 edges). 500k: `synthetic(500000, seed 14)` from `generate.py`, written outside the repository
  (500 000 nodes, 1 452 843 edges).
- Memory is the live heap of the native module (its counting allocator, a `memory` request on a probe session), as a difference.

## 1. Baseline (before the shared hierarchy, origin/main e108c87)

| nodes | source | + 1 lens view laid out | + 3 lens views laid out | per lens view (containers / hashed / blocks) | first overview (containers / hashed / blocks) |
|---|---|---|---|---|---|
| 100k | 108.1 MB | 118.7 MB (110%) | 316.4 MB (293%) | 118.7 / 97.1 / 100.6 MB | 7.7 / 17.5 / 15.7 s |
| 500k | 530 MB | 592.6 MB (112%) | 1570.9 MB (296%) | 592.6 / 478.1 / 500.2 MB | 41.5 / 132.4 / 81.4 s |

An open lens view that has not laid out holds 0 MB. Each laid-out lens view costs about as much as the source, at both sizes (the 100k lines reproduce `lenses-as-views-20261204.md`).

## 2. The hierarchy shares the graph (this branch, step 2)

What a laid-out lens view held before, and what it holds now (live heap, per view, after its first overview; same driver, data and options):

| nodes | source | + 1 lens view | + 3 lens views | per lens view (containers / hashed / blocks) | before: + 3 lens views |
|---|---|---|---|---|---|
| 100k | 108.1 MB | 39.7 MB (37% of the source) | 110.5 MB (102%) | 39.7 / 30.3 / 40.4 MB | 316.4 MB |
| 500k | 530 MB | 194.7 MB (37%) | 533.2 MB (101%) | 194.7 / 141.7 / 196.7 MB | 1570.9 MB |

An extra lens view now costs about a third of the source (it cost the whole source), and three together about one source (they cost three). First overview times (100k: 7.6 / 17.0 / 16.2 s against 7.7 / 17.5 / 15.7 s; 500k: 43.8 / 146.8 / 88.1 s against 41.5 / 132.4 / 81.4 s) are within the noise of the load: no change is claimed either way.
The peak while the first overview is built is unchanged (the hierarchy is made on the graph with its groups, and the copy of the nodes is dropped afterwards).

Where the memory went (one lens view of 20k nodes: 18.9 MB counted before, 6.9 MB after):

1. **The hierarchy key held the lens's groups**, as a JSON value, twice (the session's key and the last layout's): the largest part. Now they are kept as a digest (length and 64-bit hash of their text); an older snapshot's key is read in the same form.
2. **The graph with its groups** (a copy of every node: id, kind, label, parent) is gone; the view keeps the groups, the references and, as positions in the source graph's edge list, the resolved edges (4 bytes each).
3. **The ids of the hierarchy** name the source's nodes by index (they were a second copy of every id).
4. **The places** (`x`, `y`, `r` of the last layout) are kept as numbers (8 bytes) and not as a JSON value (32 bytes a number).

What is left per view: the hierarchy (parents, children, edges and links as index lists), the places, the last drawing as text (8 to 11 MB at 100k, 43 to 62 MB at 500k: kept for the snapshot) and the groups.

## 3 and 4. Reads on a lens view, focus on switch (not timed)

Behaviour only, no measurement: `find` and `details` of a lens view scan the hierarchy of its last overview (one step per item, `maxSteps` as for the layered reads) and `details` scans the source's edges for the counts at an item, so their cost grows with the lens's items and
the source's edges; none of it was timed here and no figure is claimed. `carryFrom` copies the places of the other view as a JSON value for the opening request (transient, of the size of the places). Tests: `lens_views::` (find, details, a read after a write, `query` with the feature, `carryFrom` against a
session's switch, focus and depth state), `packages/node/views.test.mjs`, `packages/engine-client/views.test.mjs`.

An observation, not changed here: the focus of a switch is held only when the new lens leaves the node's containers in place; in the test graph (a lens that adds groups inside the source's containers) the engine reports `focusHeld: false` with a displacement of 27 units, as a session does.
Another, also existing before: an unresolved edge (no target) is dropped when a source is opened, so a lens view's `stats.unresolvedEdges` is 0 where a session given the same graph counts it.
