# Incremental structure and validation for patch (#260, 2026-11-28)

A patch used to rebuild everything that depends on the whole source graph: validate it, put its nodes and edges into
string-keyed sets, structure it twice (communities, once for the collapsed containers and once for the projection) and
index the structure. It now updates the structure the session kept (`ViewStructure`, with its index) and validates only
what the patch adds. Answers are byte-identical (see below). Provisional.

## Machine, build, load

- **Machine:** Apple M3 (8 cores, 16 GB), macOS 26.0, rustc 1.99.0, Node v24.21.0. **Shared and loaded**: other agents
  built and tested on it; the 1-minute load before every row is in the raw files and below (2.6 to 4.6, once 7.6; the driver
  waited up to 180 s for it to fall below 4). Memory was tight at 1M too.
- **Revision:** `8a0a1c3` (origin/main). *Before*: that tree, clean (`/tmp/lc-260-before`). *After*: the same tree with this change
  (`/tmp/lc-260-after2`; the raw rows say `dirty`). Both `cargo build --release --locked -p arqlet-runtime --bin layout-command`
  (thin LTO).
- **Graphs, first view, driver:** as in [throughput-1m-20261128.md](throughput-1m-20261128.md) (same files, same SHA-256),
  native sessions, three repetitions, medians, overview left out. The patches come after the toggles and the reveal, so the
  view is shown in part when they arrive.

```sh
python3 benchmarks/scaling/throughput.py --sizes 100000 300000 1000000 --reps 3 --mode session --no-overview \
  --max-load 4 --max-wait 180 --binary /tmp/lc-260-{before,after2} --out benchmarks/results/incremental-structure-20261128-{before,after}.jsonl
python3 benchmarks/scaling/reveal_compare.py benchmarks/results/incremental-structure-20261128-before.jsonl benchmarks/results/incremental-structure-20261128-after.jsonl
```

## Result

Seconds, median of three (min-max), and the range of the 1-minute load before the rows. Before ran first, then after (not
interleaved), so the load is similar but not equal.

| nodes | message | before: s (min-max) · load | after: s (min-max) · load | after / before |
|---|---|---|---|---|
| 100,000 | toggle-open | 0.63 (0.62-0.64) · 3.9-3.9 | 0.57 (0.57-0.57) · 3.6-3.7 | 0.91 |
| 100,000 | toggle-close | 0.57 (0.56-0.58) · 3.9-4.0 | 0.51 (0.51-0.51) · 3.6-3.7 | 0.90 |
| 100,000 | reveal | 0.70 (0.69-0.71) · 3.8-4.0 | 0.59 (0.58-0.59) · 3.6-3.7 | 0.83 |
| 100,000 | patch-small | 1.45 (1.41-2.30) · 3.8-4.0 | 0.64 (0.64-0.64) · 3.6-3.7 | 0.44 |
| 100,000 | patch-large | 1.58 (1.58-1.83) · 3.8-4.0 | 0.83 (0.82-0.83) · 3.6-3.7 | 0.52 |
| 300,000 | toggle-open | 1.23 (1.22-1.37) · 3.4-3.9 | 1.20 (1.19-1.20) · 2.9-3.4 | 0.98 |
| 300,000 | toggle-close | 1.00 (1.00-1.14) · 3.4-3.8 | 1.01 (1.00-1.01) · 2.9-3.4 | 1.00 |
| 300,000 | reveal | 1.30 (1.29-1.42) · 3.4-3.8 | 1.14 (1.14-1.14) · 2.9-3.4 | 0.88 |
| 300,000 | patch-small | 3.28 (3.25-3.47) · 3.4-3.8 | 1.31 (1.30-1.50) · 2.9-3.2 | 0.40 |
| 300,000 | patch-large | 3.27 (3.24-3.48) · 3.4-3.9 | 1.32 (1.31-1.32) · 2.9-3.2 | 0.40 |
| 1,000,000 | toggle-open | 2.42 (2.39-2.53) · 3.6-4.6 | 2.41 (2.39-2.46) · 2.6-4.4 | 1.00 |
| 1,000,000 | toggle-close | 1.89 (1.88-1.92) · 3.9-4.5 | 1.89 (1.88-1.90) · 2.6-4.4 | 1.00 |
| 1,000,000 | reveal | 2.97 (2.94-3.02) · 3.9-4.5 | 2.40 (2.40-2.52) · 2.6-4.2 | 0.81 |
| 1,000,000 | patch-small | 11.30 (10.91-12.08) · 3.9-4.3 | 3.21 (3.17-3.35) · 2.6-4.2 | 0.28 |
| 1,000,000 | patch-large | 10.90 (10.30-11.24) · 3.8-4.6 | 3.02 (2.97-3.08) · 3.4-7.6 | 0.28 |

A small patch at 1M nodes goes from 11.3 to 3.2 s, a 2 000-node one from 10.9 to 3.0 s; at 300k from 3.3 to 1.3 s; at 100k
from 1.45 to 0.64 s. A toggle of the same view costs 2.4 s at 1M, so the target of the issue (a small patch near toggle cost,
2 to 3 s) is **nearly reached, not quite** (3.2 against 2.4); of the 3.2 s, about 1.5 s is the layout of the view (not touched).
A reveal gains too (3.0 to 2.4 s at 1M) because the rests' index is derived from the structure's index now. Toggles are
unchanged within noise. A patch costs the same for 5 and for 2 000 nodes, as before.

## What was done

- *Validation.* The structure says that its source passed `validate` (`ViewStructure::source_validated`: set by the import,
  carried by the kept structure). A patch then checks only the new nodes (ids, parents, cycles among them), the new edges
  (ids, weight, ends) and the memberships it changes; a removed node takes its subtree and its edges with it, so what stays
  was valid. A source without that flag, one with ports, port bindings or bus data, and every refusal take the whole-graph path
  (which gives the message), so a refusal is the same by construction.
- *The new source graph* is made with the structure's index (nodes by id) and flags by position instead of string sets
  over the whole graph; ids of new edges are compared in one pass with a fast hash (membership only).
- *The structure.* Groups and rests were never the cost; communities were. Louvain/Leiden of a container depends only on its
  members (ids, in order), the links between them, the hubs and the algorithm, so the per-container step was split out
  (`container_clusters`) and is what the whole graph uses too. A patch marks the containers whose members or links changed
  (the container of every node added or removed, the lowest common container of every edge added or removed), computes
  exactly those, keeps the clusters of the others, orders them as the whole graph does, and names every cluster with the same
  function (`cluster_labels`, over degrees recomputed in one pass over the edges). Where this cannot be guaranteed it falls back
  to the whole-graph path: `groups`, a grouping priority, a compacting filter, ports/bus data, a new node whose id begins with
  `community:`, a structure that was never validated (a loaded snapshot: its first patch is the whole path and leaves a
  structure for the next).
- *The index* of the view is updated (node ids, parents, containers, edge ends), and the rests' index (reveal, patch after a
  reveal) is derived from the structure's index.
- *One structure per patch* instead of two; the result keeps it, so the toggle after a patch no longer rebuilds it either.

## Byte identity and tests

- `benchmarks/scaling/patch_identity.py BEFORE AFTER`: one session per first view (budget, depth, communities, hubs,
  budget-communities, Leiden, import with partial, plain) on the 20 000-node generated graph; a sequence of 17 messages (small
  patch, edges only with an unresolved one and a weight, edge and node removals, a new file of 400 symbols, toggle, reveal,
  filter, refused patches, a replaced node, a removed directory): every answer line is equal to the build of main, in all eight views.
  `reveal_identity.py` (#261) is also equal in all six views.
- In-crate tests (`patch::incremental::tests`): a sequence of ten patches (communities change, files and directories added and
  removed, patches after a toggle and a reveal) compares, after every step, the answer of the incremental path with the
  whole-graph path as JSON, the kept view with `structured`, and its index with `GraphIndex::of`; and 19 refused patches give
  the same message on both paths.
- Default fingerprints: `fingerprints-20261128-incremental-structure.jsonl` against `fingerprints-20261126-default-0.10.0.jsonl`:
  14 views identical; `layerweave-code` is "input changed" (the dataset is regenerated from its source by `generate.py` and
  differs from the one the file was recorded on: 1 612/3 415 against 1 362/2 673); on the same regenerated graph, the geometry and refinement fingerprints equal those of a build of main.

## Not done, not measured

- A patch still clones the source graph and the view once each (plus the index's node map): 0.1 to 0.3 s at 1M; in-place update
  needs the session to hand over its snapshot (a `change` and `keep` hold copies).
- The projection and the layout of the changed view run from scratch for an abstracting view (1.5 s at 1M, see #257/#267 for the
  others). Remaining wall time at 1M, small patch: about 1.5 s layout, the rest projection, clones and JSON.
- Ports, port bindings and bus data take the whole-graph path; so do `groups`, a grouping priority and a compacting filter.
- Memory (the structure's view is kept beside the rests' view as before) and WASM were not measured; the code has no native-only
  path. `tools/platform-parity.mjs`: 48 of 48 identical between native and WASM (it has no patch session); `tools/patch-parity.mjs
  GRAPH.json` (new): a session of an import, seven patches (one refused), a toggle and a reveal on an 8 000-node generated graph
  answers the same natively and in WASM, line by line.
