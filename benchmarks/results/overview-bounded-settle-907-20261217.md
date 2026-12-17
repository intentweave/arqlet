# Overview settle bounded by the change (#907)

Machine: Apple M3, macOS. Revision: b9fe6471 plus the change of #907 (engine as in that revision). Build: `--profile fast`, `threads: 1`, `options.canonicalOrder: true`, no `communities`. Test: `crates/runtime/tests/overview_bounded_settle.rs`.

Graph: 8 groups of 8 files of 14 leaves (904 nodes), a ring per file, links between files and groups. Each revision removes 3 leaves, moves 2 to another file, relabels 2 and adds 2 (about 1 % of the leaves), on top of the earlier revisions. Each revision starts from the answer for the one before (`start.nodes`); "fresh" lays the revision out without a start. Work is `work.used` units (`workBudget` set, so it is counted).

| revision | fresh root / work | `start.nodes` root / work | `settle: true` root / work | `settle: "changed"` root / work |
|---|---|---|---|---|
| 1 | 479.3 / 3 566 034 | 519.6 / 154 857 | 459.4 / 566 212 | 481.8 / 200 058 |
| 2 | 421.7 / 3 553 020 | 519.6 / 94 411 | 457.9 / 563 145 | 481.6 / 192 606 |
| 3 | 453.4 / 3 537 661 | 522.8 / 142 320 | 458.8 / 601 641 | 481.6 / 244 142 |
| 4 | 459.7 / 3 522 495 | 544.4 / 111 947 | 454.9 / 594 215 | 480.9 / 258 101 |
| 5 | 455.2 / 3 515 811 | 544.4 / 126 700 | 453.6 / 596 828 | 480.9 / 281 700 |

Overlaps: 0 in every cell. Mean fresh root radius 453.9: `start.nodes` alone ends 19.9 % above it, `"changed"` stays within 6.2 % (the fresh radius itself varies by 12 % between revisions). Unchanged containers keep their arrangement exactly and, outside the changed groups, their absolute places (checked per revision, 239 to 480 nodes). No change at all: 1 928 units in every mode.
Work: `"changed"` is 0.34 to 0.47 of `settle: true` and below 0.08 of a fresh layout, and 1.3 to 2.3 times plain `start.nodes`, which only makes room. One added leaf costs less than a third of a revision's delta (test). One graph, one machine, one seed: a bound for this shape, not a general claim.
