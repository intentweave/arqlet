# Fixed port order (#1136), 2026-12-22

Option `orderByFixedPorts` (off by default). Machine: Apple M3, macOS, heavily loaded while measuring (1-minute load 50 to 700), so times are upper bounds; crossings, bends and hits do not depend on load. Build: `fast` profile (`target/fast`), base revision e02dc7f8 plus this change. No seed (deterministic). Gate: `benchmarks/eval/ports-tracks-gate.mjs --limit 100 --arm 'fixed={"orderByFixedPorts":true}'`, results in `fixed-port-order-1136-20261222.jsonl` (15 views, import and refine, arms `off` and `fixed`).

## The 15 fingerprint views

None of the 15 views declares ports (`ports` empty in each graph), so the option has nothing to read there: the drawings are identical, as the totals show (sum over the 15 views, import = refine).

| arm | crossings | shared-endpoint crossings | bends | line-node hits | import ms (load) |
|---|---|---|---|---|---|
| off | 3145 | 309 | 3889 | 0 | 619 |
| fixed | 3145 | 309 | 3889 | 0 | 648 |

The time difference is noise (refine: 373 against 335 ms). The one local graph that declares ports, `benchmarks/datasets/fixed-ports.json` (5 nodes, 4 ports), is also identical (1 crossing, 1 shared, 12 bends, 0 hits in both arms).

## Synthetic block diagrams (through `dispatch`, same builds)

A column of sources (ids in one order) feeds fixed ports of a box on its west side (offsets in another order, a scrambled permutation), or a box feeds a column of targets from its east ports. `crossings | shared` are the metric's crossings and the crossings at a shared endpoint; every case has all edges drawn, 0 line-node hits, 0 geometry issues in both arms.

| case | arm | crossings | shared | bends |
|---|---|---|---|---|
| 12 sources, plain box, west | off | 0 | 0 | 22 |
| 12 sources, plain box, west | on | 0 | 0 | 22 |
| 12 sources, open container, west | off | 0 | 30 | 24 |
| 12 sources, open container, west | on | 0 | 0 | 24 |
| 40 sources, open container, west | off | 0 | 344 | 80 |
| 40 sources, open container, west | on | 0 | 0 | 80 |
| 5 sources x 3 ports, plain box, west | off / on | 0 / 0 | 0 / 0 | 24 / 24 |
| 5 sources x 3 ports, open container, west | off | 0 | 45 | 30 |
| 5 sources x 3 ports, open container, west | on | 0 | 10 | 30 |
| 12 targets, plain box, east | off / on | 0 / 0 | 0 / 0 | 22 / 22 |
| 12 targets, open container, east | off | 0 | 30 | 24 |
| 12 targets, open container, east | on | 0 | 0 | 24 |

Findings:

- A plain node with declared ports already gets its column in the order of the ports in the default drawing (the placement honours the declared offsets for a leaf), so the option changes nothing there. The reported failure is the open container: the default leaves the column in id order against the ports (30 crossings at the container for 12 sources, 344 for 40), the option removes them all and adds no bend.
- Fan-out (one source into three adjacent ports of an open container): 45 shared-endpoint crossings fall to 10. The remaining 10 are between the three edges of one source, whose order at the source is not set by this option.
- Not read: ports on a row, nodes with `nodeOrientation`, flows right to left and bottom to top, ports on the sides across the flow.

## Could it become the default?

On the measured views it cannot be worse, because it does nothing without declared ports. A change is kept only when the crossings of the two rank pairs it touches (counted at the ports' places) fall; the node-level crossings are not part of that count, so a case where it trades a node-level crossing for fewer port-level ones is possible but was not found. No view with declared ports and a mixed layout (more than one rank of ports) exists among the fingerprint views to test that; the owner's block diagrams are the evidence still needed. Recommendation: default on after one run on such a diagram, since the cost is zero without declared ports.

Default fingerprints: `bench` (fast profile build with `benchmark-timings`, threads 1 and 4, limit 100, one repetition) against `fingerprints-20261222-default-0.21-uncross-tracks.jsonl` with `fingerprint_compare.py`: 14 identical, layerweave-code "input changed" (the drifted local input, as in earlier files).
