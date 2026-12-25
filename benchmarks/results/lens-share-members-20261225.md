# Lens views of one session share their member lists (#1132): live heap before and after

Machine: Apple M3 (arm64), 8 cores, macOS (Darwin 27.2.0). A shared machine, load average 145 to 260 during the runs. The figures
are allocator byte counts (a counting global allocator: live bytes), not times, so they do not depend on the load. Build:
profile `fast`. Revision: branch `lens-share-members-1132`; "before" is the same tree with the five source files of the change
reverted (base `b1bdb6f3`). Command:

```sh
LENS_SHARE_SIZES=1000,4000 cargo test --profile fast -p arqlet-runtime --test lens_share_heap measure -- --ignored --nocapture
```

Graph (no seed, fixed): a container `block` with `m` members of four kinds, a chain of `calls` and `reads` edges between every
second member and another (`crates/runtime/tests/lens_share_heap.rs`). Every view groups by kind, drawn `containers`. Sets:
`same`: k views of one definition with `subgraph` (the block, 0 hops); `filters`: the second and third view leave out one edge kind
each; `whole`: k views of one definition without `subgraph`. The bytes are what the k views added to the session after its import.

## Attribution before the change (one layered view of `same`, 1,000 members, 902,229 B; fields dropped one after the other)

A temporary hook, not committed. A field's figure is what was freed when it was dropped, so bytes shared between fields count
with the last of them.

| part of the view | bytes | copy of |
|---|---|---|
| derived source graph (`source_graph`: members, group nodes, member edges) | 494,510 | the session's members |
| drawn graph's nodes | 162,205 | equal to the derived graph's nodes |
| cached structure (`ViewStructure`, index) | 75,742 | a cache |
| boxes | 71,976 | own |
| layered plans | 48,171 | own |
| member id list | 37,029 | equal in every view of the same members |
| routes, ports, edges, the rest | 12,596 | own |

## Before and after

| views | strategy | members | k | allocator bytes before | after | change | `parts.lensViews` before | after |
|---|---|---|---|---|---|---|---|---|
| same | layered | 1000 | 1 | 902,390 | 664,443 | -26 % | 306,176 | 638,081 |
| same | layered | 1000 | 2 | 1,804,684 | 796,909 | -56 % | 612,352 | 744,441 |
| same | layered | 1000 | 4 | 3,609,144 | 1,061,713 | -71 % | 1,224,704 | 957,161 |
| same | layered | 4000 | 1 | 3,537,946 | 2,586,779 | -27 % | 1,219,988 | 2,549,393 |
| same | layered | 4000 | 2 | 7,075,796 | 3,045,581 | -57 % | 2,439,976 | 2,971,065 |
| same | layered | 4000 | 4 | 14,151,368 | 3,963,057 | -72 % | 4,879,952 | 3,814,409 |
| filters | layered | 1000 | 1 | 902,390 | 664,443 | -26 % | 306,176 | 638,081 |
| filters | layered | 1000 | 2 | 1,715,088 | 943,706 | -45 % | 612,352 | 891,294 |
| filters | layered | 1000 | 4 | 3,336,067 | 1,278,012 | -62 % | 1,224,261 | 1,177,653 |
| filters | layered | 4000 | 1 | 3,537,946 | 2,586,779 | -27 % | 1,219,988 | 2,549,393 |
| filters | layered | 4000 | 2 | 6,717,700 | 3,633,378 | -46 % | 2,439,976 | 3,558,918 |
| filters | layered | 4000 | 4 | 13,072,791 | 4,840,856 | -63 % | 4,879,509 | 4,696,401 |
| whole | layered | 1000 | 1 | 902,311 | 443,971 | -51 % | 306,176 | 417,728 |
| whole | layered | 1000 | 2 | 1,804,526 | 576,358 | -68 % | 612,352 | 524,088 |
| whole | layered | 1000 | 4 | 3,608,828 | 841,004 | -77 % | 1,224,704 | 736,808 |
| whole | layered | 4000 | 1 | 3,537,867 | 1,704,807 | -52 % | 1,219,988 | 1,667,540 |
| whole | layered | 4000 | 2 | 7,075,638 | 2,163,530 | -69 % | 2,439,976 | 2,089,212 |
| whole | layered | 4000 | 4 | 14,151,052 | 3,080,848 | -78 % | 4,879,952 | 2,932,556 |
| same | pack | 1000 | 1 | 510,062 | 509,580 | -0 % | 37,029 | 37,029 |
| same | pack | 1000 | 2 | 1,020,028 | 981,915 | -4 % | 74,058 | 37,029 |
| same | pack | 1000 | 4 | 2,039,832 | 1,926,457 | -6 % | 148,116 | 37,029 |
| same | pack | 4000 | 1 | 2,010,062 | 2,009,580 | -0 % | 148,029 | 148,029 |
| same | pack | 4000 | 2 | 4,020,028 | 3,870,915 | -4 % | 296,058 | 148,029 |
| same | pack | 4000 | 4 | 8,039,832 | 7,593,457 | -6 % | 592,116 | 148,029 |

## Reading

- A further layered view of the same definition adds 0.46 MB at 4,000 members, before 3.54 MB (`same` and `whole`): its boxes, routes
  and plans. Four views take 72 % (`same`) and 78 % (`whole`) less than before.
- One view alone takes less too (26 % less with `subgraph`, 51 % without): its drawn graph shares the derived graph's nodes, and
  without `subgraph` the derived edges are the source's own list.
- With `subgraph` the derived edges are ordered by id. Here the source's are not, so the first view copies them and the further ones
  share that copy. A source whose edges are in id order shares its own list (not measured separately).
- A view that leaves out more than an eighth of the edges copies its edge list (`filters`: the two filtered views): four views take 63 %
  less than before, not 72 %.
- **Pack views gain next to nothing** (6 % at k = 4): their drawing is the overview answer kept as a JSON value (about 500 B per member
  and view), which this change does not share and which `memory` does not count. Only the member list is shared.
- `memory`'s `parts.lensViews` was about a third of the allocator figure before (the derived source graph was not counted); it now
  counts it, each shared list once. Its figure for one view is therefore larger than before. It still leaves out layered plans and a
  pack view's overview.

## Not measured

- Native only, no WASM. Members above 4,000. Views with different groupings (their node lists differ in `parentId` and are copied).
- A lens without grouping (a flat layered view) holds about 35 MB of layered plans at 1,000 members, found during the attribution; not
  part of this change and not counted by `memory`.
