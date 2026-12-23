# A mixed write group in place on a session with communities (#528), 2026-12-23

Provisional. Driver `crates/runtime/examples/inplace_unbounded_528.rs`, mode `mixed` (`180000 400000 5 COMMUNITIES mixed`; 5 repetitions, p50), `--profile fast`,
rustc 1.99.0, Apple M3 (8 cores, 16 GB), macOS 27.2.1, branch `write-communities-528` ("after": its head; "before": the same driver with `patch.rs` and `patch/fast.rs` of
its base, the head of `write-mixed-528`). Same group as `write-mixed-528-20261223.md` (10 edges and 10 leaves removed, 10 nodes and 10 edges added, 10 labels changed). The 1-minute load was 130 to 143 during all runs
(shared machine, far above an idle one), so the milliseconds mean little; bytes and instructions are the figures. 1M was not run (memory and swap were nearly full).

| communities | divided containers in the view | alloc bytes before / after | alloc calls before / after | Minstr before / after | layout Minstr before / after | digest of answers and state |
|---|---|---|---|---|---|---|
| 40 | yes (about 200 packages at the top, over 40) | 232,346,075 / 232,346,803 | 3,097,053 / 3,097,065 | 1,547 / 1,552 | 199 / 201 | `58d8bbd16ced9ccb` both |
| 1000 | none (the same graph, no container over 1000) | 179,159,290 / 4,078,474 | 3,096,423 / 57,869 | 1,469 / 190 | 758 / 754 | `8c5f9e0ad4490eb5` both |

Finding: the in-place group is taken where the view has no community. The generated 180k graph has about 200 top-level packages, so with `communities` 40 the top
level is divided and the write is the copying path's (no change, as expected: out of scope here). To take it there, the removal must renumber the communities that sit
after the nodes of the view, and keep their `below`, `best` and labels (the degrees change); that is a slice of its own.
