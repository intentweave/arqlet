# Kept blocks in the accounting, the cost of `now` appends, chunk entry (#1219), 2026-12-24/25

Provisional. `cargo build --release` (thin LTO), rustc 1.99.0, Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2). **Not idle: load
average 65 to 145** (other agents building). Figures are instructions retired per request by the whole process
(`proc_pid_rusage`, millions); times are not compared. Driver `crates/runtime/examples/regress_551.rs`, synthetic graph of #551,
180,000 nodes, 400,000 edges, import limit 10,000, `levelOfDetail.depth` 0, unless said otherwise. Base: `integration-022-write`
823b38bc. Median of 9 repetitions.

## The accounting costs nothing measurable

| Request (`layout: "now"`) | base | with the accounting |
|---|--:|--:|
| add 10 nodes | 775 | 774 |
| change 10 nodes, flat source | 773 | 775 |
| change 10 edges, flat source | 896 | 898 |
| remove 10 edges, flat source | 930 | 933 |
| change 10 nodes, after deferred writes | 774 | 774 |
| change 10 edges, after deferred writes | 895 | 897 |
| remove 10 edges, after deferred writes | 929 | 932 |

Answer hash `5b8a5fa105bab29b` (add 10 nodes) for both builds.

`memory` after the `s2` writes of the driver reports `keptBlocks` 61.9 MB (the report of #580 measured a rise of the peak footprint
of about 75 MB and estimated about 60 MB of header arrays).

## Appends with `layout: "now"`: where the instructions go

`patch` adds 10 nodes (`patch_add_10_now` alone, two runs each, instructions agree within 1 %).

| Build | copy (default) | inPlace |
|---|--:|--:|
| v0.14.1 | 654 to 657 | |
| v0.21.0 | 770 | 697 |
| base | 772 to 773 | 698 to 700 |
| base, newer layout options off (`spreadPorts`, `keepPortsOffCorners`, `alignPorts`, `uncrossTracks`, `borderOrderByPeers`, `loopSpace` all `false`) | 661 to 665 | 588 |

- **About 110 M: layout options that became defaults after 0.14.1.** With them off the copy path is at the 0.14.1 figure and the
  in-place path 10 % below it. These are accepted output changes, not overhead.
- **About 75 M: the `copy` path** (copy against in place): the snapshot copy and the replaced revision, the price of publishing
  (ADR 0041, decision 5).
- A `sample` of the base build (main thread): layout (`lay_out_with`) 89 %, `stage` 2.4 %, the session weight after the write
  (`heap_estimate`, a walk over the whole graph; 2.7 % in 0.14.1 too) 2.3 %.
- **The ~910 M of #580 is not the request alone.** With `import` in the same op list and 3 repetitions the same v0.21.0 binary
  reports 886 to 891 for the same request; without `import` 782, and with 9 repetitions 773 with or without it. The cause of that
  difference was not examined.

Nothing contained and avoidable was found, so no code changed for this item.

## Entering the chunked state

Flat session at the largest size the import limit allows (10,000 nodes, 400,000 edges, limit 10,000), eight deferred writes that
add one node each (one run):

| Write | 1 | 2 | 3 | 4 | **5** | 6 | 7 | 8 |
|---|--:|--:|--:|--:|--:|--:|--:|--:|
| `copy` | 30 | 22 | 16 | 15 | **438** | 14 | 15 | 15 |
| `inPlace` | 80 | 6 | 6 | 6 | 6 | 6 | 6 | 6 |

The fifth write copies both lists with their strings (about 420 M above its neighbours), once per stretch. The flat writes before it
cost what the chunked writes after it cost (since #580 a flat append copies no string), so for node appends the chunked state does
not repay the entry here. Not changed: chunks that share strings with the flat lists would be a change of `ChunkedVec`, and the
threshold (`CHUNK_AFTER` = 4) would have to be tuned over changes and removals as well, which were not measured.

An in-place write through `DerefMut` on a linked list copies the list once, strings included. It was not measured on its own: it is
at most the copy above (one list of the two or both), and the in-place stream above never had a linked list.
