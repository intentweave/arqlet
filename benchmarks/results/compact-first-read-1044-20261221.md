# Compact sessions: peak memory of the first read (`CompactIndex::order`, #1044)

Machine: Apple M3, macOS. Load: **very high** (1-minute load average 45 to 420 from other jobs during the runs), so wall times are
not comparable between runs; the primary figures are allocator bytes and calls (exact, independent of load) and instructions retired
(`/usr/bin/time -l`, which still moves by up to about 1 G between two runs at 800k). Build: `--profile fast`; base revision ac1bf4c4
(main), the change on branch `compact-paths-1044-1035`. Bench: `crates/runtime/tests/compact_delta_bench.rs` with a counting allocator
(new: live bytes, peak above the live bytes before the read, bytes allocated, calls), `ARQLET_S3_FORM=compact ARQLET_S3_WRITES=0
ARQLET_S3_READS=2`, synthetic graph (short ids, 100 nodes per tree, two edges per node), `exportRows` limit 100. The first read after
an import is the one that makes the order.

Change: the ids are collected into one byte buffer with their ends (8 bytes a position) and the positions are sorted by comparing
slices of the buffer. The old version held a `(String, u32)` per node and per edge (32 bytes and one allocation each), and the nodes'
vector was still alive while the edges' was built. Now the nodes' order is finished and their buffer dropped before the edges' is
collected. Later reads and the answers are unchanged (the order is the same permutation: test
`the_order_is_the_bytewise_order_of_the_ids` compares it with the string sort).

## Allocator figures of the first read (exact, one run is as good as three: the three runs agreed to the byte)

| nodes (edges) | peak above before: old | peak above before: new | allocated: old | allocated: new | calls: old | calls: new |
|---|--:|--:|--:|--:|--:|--:|
| 50,000 (100k) | 9,982,372 B | 4,254,606 B | 19,711,143 B | 23,135,494 B | 393,433 | 293,468 |
| 200,000 (400k) | 40,685,872 B | 17,012,142 B | 78,725,824 B | 92,156,703 B | 1,551,434 | 1,151,473 |
| 800,000 (1.6M) | 164,645,872 B | 68,042,286 B | 317,766,337 B | 370,823,328 B | 6,183,434 | 4,583,477 |

The peak is 2.4 times lower at every size (the kept bytes after the read are the same: 1.65 MB, 6.15 MB, 24.2 MB, which
are the two permutations, 4 bytes a node and edge, plus the page). Total bytes allocated rise by 17 % (the buffer and the ends are
grown by doubling), calls fall by 25 to 26 %.

## Time of the first read

Instructions retired, (1 read) minus (0 reads), same binary pair per size, two runs each:

| nodes | old | new | change |
|---|--:|--:|--:|
| 50,000 | 0.477 G, 0.477 G | 0.504 G, 0.525 G | +6 % to +10 % |
| 200,000 | 1.91 G, 1.94 G | 2.12 G, 2.21 G | +11 % to +14 % |
| 800,000 | 6.2 G, 9.7 G (noisy) | 7.7 G, 7.9 G | not resolved: the old figures differ by 3.5 G between two runs |

In-process, old and new side by side on one synthetic base with shared prefixes and multi-byte ids (200,000 nodes, 400,000 edges, five
repetitions each, load about 200): median 826 ms (old, string sort) against 918 ms (new), best 631 against 702 ms: +11 %. The absolute
times are inflated by the load (the issue measured 70 ms on an idle machine at this size); only the ratio is meaningful.
Within the 20 % bound of the issue at 50k and 200k; at 800k the instruction counts are too noisy to say more than "not above 25 %".
Wall times of the new version, for the record: 37 ms at 50k, 161 to 172 ms at 200k, 769 to 1082 ms at 800k, at load 100 to 250.

## Not done

- A sort of 4-byte positions that decodes ids in place (#1034 review, 5x slower) was not re-measured.
- The peak of the id table (`CompactIndex::build`) and of the import itself is not part of this figure.
