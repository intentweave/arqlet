# First demonstration (planned)

Load a precomputed nested graph, add a node or back edge in the browser, repair
locally, request a broader refinement, then edit again before that result arrives.
Show accepted updates without losing focus or overwriting the newer edit.

This directory currently documents the scenario; it contains no running demo.

`worker-pool/` is a runnable example of a different kind: a Node pool of WASM engine workers with admission by estimated
peak memory (ADR 0024, C3), see its README.

`graph-store/` is a runnable example of the session as an in-memory graph for views next to a database (#276, ADR 0031): a
file-backed `GraphSource`, a source cache under a byte budget, a new revision applied, eviction and reload. See its README.
