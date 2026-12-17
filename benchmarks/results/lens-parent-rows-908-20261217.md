# Lens as parent rows and a groups delta (#908, #909), 2026-12-17

What is measured: the request text and the time of `setLenses` on a source of 200,000 nodes (no edges: the lenses do not read them) with
three lenses. Each lens is a hierarchy of host containers four levels deep (10, 100, 1,000 and 10,000 containers, 11,110 per lens; the nodes
are dealt over the 10,000 leaves, differently in each lens). Driver: `crates/runtime/tests/lens_parent_rows_bench.rs` (ignored test,
`NODES=200000 RUNS=3`), native, `--profile fast` (release optimisation level, no LTO), through `SharedViewStore::source_run` (so no WASM and
no host-side JSON encoding; the request is parsed in the engine).

Machine: Apple M3, macOS, load average 140 to 170 during the runs (other agents' builds), so the times are loaded wall-clock times: read them
as orders of magnitude, not as figures. Revision: the parent of the commit that adds this file plus the working tree of the change. Median of 3 runs.

| Definition sent | Request text | `setLenses` |
| --- | --- | --- |
| `groups`: a full path of `{id, label}` per node (today) | 112,081,559 bytes | 13.4 s |
| `parents`: `[nodeId, parentId]` per node plus container rows | 16,111,247 bytes | 2.4 s |
| `parentsDelta`: 1 % of the nodes moved (2,000 rows per lens) and one container renamed | 146,047 bytes | 3.5 s |

Findings:

- The payload falls 7 times with rows (O(nodes) instead of O(nodes x depth)) and 770 times with a delta of 1 % of the rows.
- Rows are checked as rows (no paths are made of them at registration); the paths exist for one request. A first version expanded the paths
  at registration too: 27.8 s for the rows and 28.4 s for the delta in an earlier run under a similar load (single run of 5, request
  bytes the same), so that check was the cost.
- The delta does not save engine time against a full rows definition: the engine reads the registered text, applies the change, sorts, hashes
  and keeps the new text, all O(rows). What it saves is the host's encoding and the transport (146 KB against 16 MB here). A cost
  proportional to the change would need the registry to keep the rows as a structure, not as text; not built.
- Memory of the source with three lens views drawn once (200,000 nodes, 200,000 edges, the same three hierarchies; `MODE=... NODES=200000`
  of `lens_parent_rows_memory` in the same driver; `sharedSourceTotal` of the views' `memory`, heap bytes, structure only: the overview
  asks for 100 nodes; one run each, `--profile fast`). The views' own totals are 15.06 MB in every row; the difference is in what the
  source's hierarchy index keeps per lens.

  | Lenses | Before (a first version made a copy of the graph without `parentId` per rows lens) | After (the source's nodes are shared) |
  | --- | --- | --- |
  | `groups`, full paths | 317.2 MB | 317.2 MB (unchanged) |
  | `parents`, graph without `parentId` | 460.5 MB | 221.2 MB |
  | `parents`, source with `parentId` (replaced in the lens) | 463.9 MB | 224.6 MB |

  The copy (about 48 MB per lens) is gone: the hierarchy is built on a copy without `parentId` that lives for the build only, and the lens
  keeps the groups it added and the positions of the edges, as a `groups` lens does (`Grouped::Shared`); the source graph stays one `Arc`.
- Opening a lens view of such a lens takes no new copy of the source (test `lens_parent_rows::opening_a_parent_rows_lens_...`: the source's
  weight is unchanged) and closing the view returns the store's weight to what it was before it opened.

## Review fixes (PR #947)

The rows lens no longer clones the source graph in `build_base` (groups are built detached from the graph's `parentId`), and a `parentsDelta` merges typed sorted rows (O(rows), no JSON value of all rows). The peak memory of a delta at 200k nodes was not measured after this change: the machine was too loaded. The 200k figures above are from before it.
