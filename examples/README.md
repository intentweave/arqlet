# First demonstration (planned)

Load a precomputed nested graph, add a node or back edge in the browser, repair
locally, request a broader refinement, then edit again before that result arrives.
Show accepted updates without losing focus or overwriting the newer edit.

This directory currently documents the scenario; it contains no running demo.

`worker-pool/` is a runnable example of a different kind: a Node pool of WASM engine workers with admission by estimated
peak memory (ADR 0024, C3), see its README.

`graph-store/` is a runnable example of the session as an in-memory graph for views next to a database (#276, ADR 0031): a
file-backed `GraphSource`, a source cache under a byte budget, a new revision applied, eviction and reload. See its README.

`view-cache/` is a stateless HTTP host over the view cache with leases (#368, ADR 0033 step 4): `QUERY` (or `POST`) with a
descriptor or a `viewKey` in the body, copy on write, leases on the host's clock, catch-up on a new source revision. See its README.

`write-path/` is a runnable writer (#252, ADR 0023 step W1): one layout session per view, a directory as the version store, a restart and a reader.

`e2e-store/` is a harness for the storage adapter (#607, ADR 0042 and 0043): an SQLite store (`node:sqlite`) answers the engine's block demands, and a Node host runs scenarios (open, expand, page a hub, evict, refusals) checked against `referenceBlocks` on the whole graph. See its README.
