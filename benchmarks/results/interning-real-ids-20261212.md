# Id interning, stage 2 step 1: the compact form on real ids (#605, 2026-12-12)

Stage 1 was measured on the generator's ids only (`interning-20261212.md`), a shape that suits front coding. This is the gate
before stage 2 step 1 builds on it: the same `scopes_memory memory compact` run on an Intentweave export of real code.

## Input

- **What:** an Intentweave export of this repository (tree of `d29a161e`, from `git archive`, so no untracked or ignored file),
  indexed with `iw index build` and exported with `tools/intentweave-export` (schema 23 reader; no `--claims`, no `--memberships`).
  Made and kept **outside the repository**; the export is not committed.
- **Size: 3,956 nodes and 4,214 edges, 8,170 elements. That is below the 10,000 elements this gate asks for, so the figures are a
  first reading, not a result for a graph of this project's size or of a larger one.** The graph file is 5.45 MB (667 B of JSON per
  element). 1,057 files, 2,825 symbols, 1,563 import and 2,651 call edges; 3,490 edge targets are `null`, so the foreign table stays empty here (no unresolved id, no dangling parent).
- **Id shape differs from the generator's.** Directory and file ids are `directory:<path>` and `file:<path>` (the path of the parent
  is a prefix of the child's: form 1 front coding applies); symbols and edges are `symbol:<16 hex>`, `call:<16 hex>` and
  `import:<16 hex>` (a hash: nothing to share, stored whole). The export has no `<source>::<type>:` head, so the head sharing of
  stage 1 does not apply to it. Mean id length 29.3 B for nodes and 21.7 B for edges. 3 node kinds and 2 edge kinds; 3,955 of 3,956
  nodes have a parent and none dangles; no edge source is unresolved; 3,490 edge targets are `null` (external callees and imports).

## Machine, build, load, revision

- **Machine:** Apple M3 (8 cores, 16 GB), macOS (Darwin 27.2.0), rustc 1.99.0. **Shared and loaded**: 1-minute load average 31 at the run.
  Heap bytes (the driver's counting allocator) do not depend on load; instructions retired are used for cost.
- **Build:** `--release`, feature `query`: `SCALE=0.01 GRAPH_FILE=<export>/graph.json target/release/examples/scopes_memory memory compact`.
  `GRAPH_FILE` is a small addition to the driver (variant `compact` reads that file instead of the generated graph; the generator
  still runs at `SCALE=0.01` for the counters' baseline and is dropped before the measurement).
- **Export identity:** sha256 of `graph.json` `7971a8d31335fae06e9bab3b409ba69eeaaa432691d3d0338637abf84573cacb`; the exported tree is the git tree `268388f8acd154f209bbfeaf678a82595ae4a2bc` (of `d29a161e`).
- **Revision:** the PR head `96b5df06` (`origin/main` `d29a161e` plus the driver change and the column API of this branch; the measured code, `compact.rs`'s columns, is unchanged by later commits of the PR) (the compact columns are those of stage 1, unchanged).
- **Units:** bytes; per element = bytes / 8,170.

## Results

| what | bytes | per element |
|---|---|---|
| as parsed: the typed lists (`Vec<Node>`, `Vec<Edge>`; live; serde's growth slack included: 3,956 nodes in a capacity of 4,096, 4,214 edges in 8,192) | 1,858,225 | **227.4 B** |
| trimmed (`shrink_to_fit`) | 1,429,953 | **175.0 B** |
| `CompactGraph` (live; `heap_bytes()` 388,818 agrees to 48 B) | 388,866 | **47.6 B** |
| change against trimmed (like for like) | -1,041,087 (-72.8 %) | |
| change against as parsed | -1,469,359 (-79.1 %) | |

`roundTripEqual` is `true`.

The 47.6 B is likely mostly what cannot be shared: the ids of the 2,825 symbols and 4,214 edges look like hashes (`symbol:<16 hex>`),
which would be stored whole (this was not isolated by a measurement of the id bytes), against the paths of the synthetic graph that front-code to a segment.

Against the synthetic graph (366.2 / 324.5 / 30.9 B per element, -90.5 % against trimmed) the saving is smaller, as expected from
shorter shared paths and from a typed form that is itself cheaper per element here (ids are shorter): **the real figure is 47.6 B per
element, 1.5 times the synthetic one, and -72.8 % against the trimmed lists instead of -90.5 %.** It is still "well under 100 B per
element". The estimate of the ADR (-92 %) does not hold for this graph; it is a property of the synthetic shape.

## Instruction cost (millions of instructions retired; one run, one process, at load 31; not repeated)

| step | Minstr | per element |
|---|---|---|
| JSON parse into the typed lists | 68.2 | 8,345 |
| build the compact columns | 9.4 | 1,154 |
| materialize every node and edge back | 17.6 | 2,153 |

Build is 0.14 of a parse (0.57 on the synthetic graph), materialization 0.26 of a parse (3.5 there): ids are shallower here, so decoding
walks fewer parent links.

## What this does not say

- **The reference columns are barely exercised by this input.** Of 4,214 edges only 724 resolve their target (3,490 are `null`), no
  source is unresolved, no parent dangles, and the foreign table is empty: the edge `source`/`target` columns and the foreign path
  are tested by the unit tests, not by this measurement.

- 8,170 elements, one repository, one language mix (Rust, TypeScript, JavaScript, Python, shell, Markdown). Other codebases (deeper
  trees, longer identifiers, many unresolved ends) may differ in either direction. The gate is a floor of evidence, not a bound.
- Excluded as in stage 1: the id table, the query index, the peak, RSS and wall time.
