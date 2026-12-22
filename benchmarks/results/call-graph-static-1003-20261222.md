# Static call graph, back edges marked (#1003)

Fixture: the synthetic call graph of `crates/runtime/tests/call_graph.rs` (10 functions, 16 calls: mutual recursion
`expr -> term -> factor -> expr`, self-calls, parallel calls, a call back to the entry). Build: `fast` profile, import with
default options, `limit` 100, one thread. Machine: Apple M3, loaded (counts and sizes only, no timing).

| direction | crossings | bends | scene size (w x h) | marked back edges |
| --- | --- | --- | --- | --- |
| lr | 0 | 26 | 936 x 468 | self-calls (2), one edge per cycle (2) |
| tb | 0 | 26 | 1006.5 x 456 | same |

`markBackEdges` only reads the finished drawing: the snapshot's boxes and routes are equal with and without it (tested), so
crossings, bends and area are those of the default layered view by construction. No comparison against ELK layered with
partitions was made (no lanes exist yet, criterion 8 is open). Line-node hits: 0 in both directions.
