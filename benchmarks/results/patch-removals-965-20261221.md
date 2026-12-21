# A patch that removes on a loaded record (#965)

Machine: Apple M3 (arm64, macOS), load from other builds. Build: `cargo test --profile fast -p arqlet-runtime --test delta_on_loaded_record`
(test binary with a counting global allocator; one thread, no clock: bytes and calls are the same on every run).
Revision: 1eb2a32f (origin/main) plus the change of #965. Session: an import with `limit: 100` exported as a binary record and loaded
(a bounded view, the whole graph chunked behind it), a first additive patch, then the measured request with `scene: false`.
Leaves in containers of ten, 1.3 edges per leaf; the patch of the removing test adds 200 nodes and 260 edges and removes 40 edges.

Allocator bytes and calls of the measured request:

| leaves | before: bytes | before: calls | after: bytes | after: calls |
|---|---|---|---|---|
| 10,000 | 20,619,370 | 226,682 | 17,652,834 | 177,554 |
| 40,000 | 30,805,257 | 387,446 | 18,358,929 | 182,613 |
| 160,000 | 68,779,717 | 1,008,522 | 18,147,553 | 180,869 |

Before: about 320 bytes per leaf of the graph (the removal renumbered the chunks behind the first removed entry and the id tables). After: within
4.0 % in bytes and 2.9 % in calls across the sizes (the test asserts 5 %). The additive patch of #957, same harness: 17.64 MB / 177,244 calls,
18.34 MB / 182,303, 18.13 MB / 180,559 (the same shape).

A patch that removes ten leaves with the edges at them (`removeNodes`), after: 15,301,361 bytes / 147,868 calls, 15,846,223 / 151,648,
15,597,892 / 148,908 at the same three sizes (within 3.6 % and 2.6 %). Not measured before the change. These are allocations only: the plan
still reads the node and edge lists for the edges at a removed node (a pass over the lists, no allocation that follows the graph); the time of
that pass was not measured.

Tests: `a_removing_patch_on_a_loaded_record_costs_the_same_on_any_graph_size` and
`a_node_removing_patch_on_a_loaded_record_costs_the_same_on_any_graph_size` in `crates/runtime/tests/delta_on_loaded_record.rs`.
