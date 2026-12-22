# Removals in place, order-preserving (#1046, option A), 2026-12-22

Provisional. Driver `crates/runtime/examples/inplace_unbounded_528.rs`, mode `removals` (`NODES EDGES REPS 0 removals`; 5 repetitions, p50),
`cargo build --profile fast -p arqlet-runtime --example inplace_unbounded_528`, rustc 1.99.0, Apple M3 (8 cores), macOS 27.2.1, flat session
(`communities` 0), branch `inplace-removals-1046` (build "after": commit `5a120419`; build "before": the same driver on `src/` of the base
`8e820ee4`, the head of PR #1073, whose removals take the copying path). Raw lines: `inplace-removals-1046-20261222.jsonl`.
Allocator bytes and calls (a counting `GlobalAlloc`) and instructions retired are the figures; the 1-minute load was 36 to 80 during these
runs (shared machine), so the milliseconds are not comparable between rows. Each request is the first write of a stretch: a `layout` follows it.

Requests: `removeEdges` of 10 edges; `removeNodes` of 10 leaves spread over the graph (each with its edges, so the edges at them go with them);
`removeNodes` of one container with a subtree of 20 to 200 nodes.

## What a removal costs: copying path against in place

180k nodes, 400k edges:

| request | alloc bytes before | after | alloc calls before | after | Minstr before | after | ms before / after | layout Minstr before / after |
|---|---|---|---|---|---|---|---|---|
| `removeEdges` of 10 edges | 124 346 699 | 3 878 029 | 1 655 665 | 55 732 | 731 | 89 | 38 / 8 | 721 / 722 |
| `removeNodes` of 10 leaves | 173 572 563 | 3 883 611 | 2 374 876 | 55 837 | 1 005 | 187 | 53 / 13 | 717 / 719 |
| `removeNodes` of a subtree | 173 386 221 | 3 900 956 | 2 373 085 | 56 132 | 1 004 | 247 | 52 / 17 | 717 / 719 |

1M nodes, 2.2M edges:

| request | alloc bytes before | after | alloc calls before | after | Minstr before | after | ms before / after | layout Minstr before / after |
|---|---|---|---|---|---|---|---|---|
| `removeEdges` of 10 edges | 694 842 237 | 28 048 305 | 9 108 723 | 308 790 | 4 010 | 514 | 220 / 172 | 9 430 / 9 483 |
| `removeNodes` of 10 leaves | 965 957 803 | 28 053 959 | 13 106 657 | 308 889 | 5 544 | 1 063 | 302 / 245 | 9 427 / 9 459 |
| `removeNodes` of a subtree | 965 758 067 | 28 066 212 | 13 104 115 | 309 091 | 5 548 | 1 308 | 394 / 194 | 9 436 / 9 455 |

Output: the digest of every answer and of the state after the layouts (`export`, `content`) is the same on both builds, `c7ab6250a428da35`
at 180k and `85bd0a8fd24a351a` at 1M. The layout after a removal costs what it did (within 1 %).

What is left in the "after" bytes and calls is the answer, not the removal: they equal the figures of an in-place write that adds 10 nodes and
10 edges (`inplace-writes-528-20261221.md`: 3.99 MB and 57 167 calls at 180k, 28.2 MB and 310 225 calls at 1M), where the answer's list of
collapsed ids is made (5.7k calls per write at 180k). The removal itself allocates the places that go and the ids it answers (a few
hundred bytes for 10 elements; the subtree's `removed` set for a subtree); nothing the size of the graph. Where the instructions go at 1M
(`phasesMeanMs`, the same rows): the compaction of the edge list (104 bytes an edge) and of `ends`, the renumbering of the edge lookup's slots
(8.4M) and of the node lookup's (2.1M), and for nodes the pass over `ends` (when a removed node has edges) and over the nodes (a subtree).

## Is A enough?

For allocation: yes. A removal no longer allocates anything the size of the graph (695 MB and 9.1M calls down to 28 MB and 0.31M at 1M, the
answer's own floor; 124 MB and 1.66M calls down to 3.9 MB and 56k at 180k), so it is on a par with what the chunked state served as tombstones
(`inplace-removals-1046-20261221.jsonl`, last row: 3.9 MB and 56k at 180k, 28 MB and 0.31M at 1M).

For instructions: the O(E) and O(N) passes remain. 4 010 down to 514 Minstr (`removeEdges`), 5 544 down to 1 063 (10 leaves) and 1 308 (subtree)
at 1M; the tombstones of the chunks cost 39 and 219 Minstr at 180k and 1M (earlier file), so A is about 2 to 6 times that at 180k and 1M. Whether that matters is the owner's call (B, tombstones for the flat lists, would take the passes out); it needs no change of output.

## What declines, and why (measured)

- A view with communities (the session's view holds `community` containers): the copying path makes the communities of every affected container
  again (detection over its members and links, the community nodes renumbered, their labels made again); that is not an update of a count.
  Measured at 180k, `communities` 40, the same three requests: 205.7 MB / 2.38M calls / 1 164 Minstr (`removeEdges`), 252 MB / 3.10M calls / 1 461
  Minstr (leaves), 252 MB / 3.09M calls / 1 396 Minstr (subtree), equal on both builds, digest `dc3e2903e86c6da8` on both. Not cheap, so left.
- A container that has more than `communities` members and that the removal touches (a node's container, the lowest common container of a
  dropped edge): its communities might be made again. A view of its own without any community (the copying path makes a copy of the nodes for
  `communities` above 0) is edited with the source.
- A removal together with an addition, a change, a membership or a `changeEdges` in one patch: the copying path judges the whole patch before it
  changes anything.
- An id that is not there, a graph with ports, edge ports or buses (its structure is not the incremental one; twin test
  `removals_leave_ports_and_edge_ports_to_the_copying_path`), a removal of an edge that the session keeps open (unresolved), a snapshot that
  anything else holds (read from `QueryCache::hold`, not measured: a kept query index holds the graph during a removal).
