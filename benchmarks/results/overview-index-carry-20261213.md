# Hierarchy index carried across structural patches (#531), 2026-12-13 (provisional)

Machine: Apple M3, 16 GB, macOS (Darwin 27.2), under heavy load from other builds (load average 10 to 50 during the runs), so wall
times are noise and only instructions retired are compared. Build: `--profile fast` (`target/fast`, no LTO), 1 thread, native.
Revision: base 3de79caf (origin/main) with the change of this branch; "before" is the same tree with the carry switched off at
`Source::carried` (one line), "after" is the branch. Command: `EDIT_KIND=add|none|remove ./overview_floor edit NODES 0 1`
(`crates/runtime/examples/overview_floor.rs`, mode `edit`: a source with one lens without groups, the first request, a focus, one write,
the same focus again; synthetic graph of the example, seed fixed). `instructions retired` is `/usr/bin/time -l` of the whole process.
`none` is the control: a content-only write (the index stays), so `add - none` is what the one-node edit and the focus after it cost
beyond the same requests without a rebuild.

`add` is one node with one edge (a patch the carry derives); `remove` is one leaf removed (built again, so it must be equal before and after).

## 100,000 nodes, n = 3 per cell (instructions retired, millions)

| Run | before add | before none | after add | after none | add - none before | add - none after |
|---|---|---|---|---|---|---|
| 1 | 87,415 | 85,914 | 86,946 | 85,654 | 1,501 | 1,292 |
| 2 | 87,460 | 85,916 | 86,825 | 85,823 | 1,544 | 1,002 |
| 3 | 87,288 | 85,696 | 86,949 | 85,703 | 1,592 | 1,246 |
| mean | | | | | 1,546 | 1,180 |

- The edit and the focus after it cost 24 % fewer instructions (1,546 M to 1,180 M, about 370 M saved: the base hierarchy build, the
  `hierBase`, `hierGroups` and `hierShare` marks, no longer appear in the focus after the edit). The 1.2 G left is the write itself (the
  source clones and validates the whole graph) and the clustering of the focus, neither of which this change touches.
- Whole process, `remove` (not derived): 87,829 / 87,826 / 87,717 M before and 87,662 / 87,725 / 87,577 M after: unchanged within noise,
  as it must be (same path).
- Wall time of the focus after the edit (ms, under load, not comparable): before 653 / 370 / 437, after 387 / 787 / 725. Not a result.

## 999,000 nodes (the limit is 1,000,000 nodes with the added one)

One pair only, before: add 902,508 M instructions, none 886,000 M (difference 16,508 M; focus after the edit 6,028 ms against 4,091 ms,
`hierBase` 752 ms, load high). The runs of the branch at this size did not finish: the process was starved for hours by the load on
the machine (it held 4 to 7 GB of a 16 GB machine beside other builds) and was stopped. There is no after figure at 1M.
The saving expected from the 100k run is the build of the base (`hierBase` + `hierGroups` + `hierShare` is 0.9 s at 1M
in the same run family, #527), not measured here.

## Not measured

WASM, a quiet machine, 1M after, `carry` and `expand` requests after a patch.
