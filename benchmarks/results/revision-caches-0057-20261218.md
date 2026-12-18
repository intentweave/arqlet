# Row-hash cache per held revision (ADR 0057 D3, #788)

Measured 2026-12-18. Machine: Apple M3, 8 cores, 16 GiB, macOS; rustc 1.99.0; `cargo build --release` (thin LTO), driver
`crates/runtime/examples/revision_caches.rs`. **The machine was loaded** (other agents building and testing; load average 4.6 to 9 while
measuring), so absolute times are noisy; before and after were run interleaved, twice, and repeat to within 1 ms.

Input: generated graph of 100000 nodes (a tree of fan-out 8) and 220000 edges, imported with `limit: 100`; `hold` at that revision (key A),
one node written, `hold` again (key B). Requests: `diffRows` with `limit: 1000`, `base: {hold: A}` (head: the live session) and with
`head: {hold: B}` as well; `exportRows` with `hold: A`. Each request five times in one process; the times are the calls in order (ms).

Before: revision `afc03c93` (no cache: a held revision is hashed on every call). After: this change (`ea8b66d6`). The fingerprints
(FNV-1a over the answer text) are equal before and after for all three requests: cold and warm answers are byte-identical.

| Request | Before (calls, ms) | After (calls, ms) |
|---|---|---|
| `diffRows`, base held, head live | 464, 435, 432, 431, 431 | 540, 269, 269, 269, 269 |
| `diffRows`, base held, head held | 431, 432, 432, 432, 432 | 346, 104, 104, 104, 105 |
| `exportRows` page of 1000, held | 5.7, 4.9, 4.9, 4.8, 4.8 | 4.8, 4.4, 4.4, 4.3, 4.4 |

Reading: the first call after a hold now builds the table of the revision (all 320000 row hashes of the revision: the first call is
+270 ms above the later ones with a live head, +240 ms with both ends held, about 120 ms for each table; the same hashing was done on
every call before). From the second call on, the base costs no hashing: a
repeated diff against the same held base is 1.6 times faster with a live head (the head's rows are still hashed on each call: a revision
that is written to has no cache) and 4.1 times faster with both ends held. What remains at 104 ms is the walk and sort of the rows by key,
not hashing. Memory: the table of this revision weighs, in the portable model, 104 bytes a row (48 for an entry, 32 hex digits of hash,
an id taken as 24 bytes), 33 MB for 320000 rows (reported as `hashes` in `memory`; charged at the hold, not when built).

Not measured: 1M nodes and 2.2M edges (not run on a loaded machine), the page scan of `exportRows` at 500k (step 0), several readers.
Table per revision, not per chunk (ADR 0057 D3 option 2 is not built): a written revision shares nothing with its predecessor's table.
