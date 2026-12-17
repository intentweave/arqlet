# Source from a binary record, transient peak (#905)

Machine: Apple M3, macOS, machine loaded by other builds, so times are indicative; peak RSS is what is reported.
Build: `--profile fast`, runtime test binary (`crates/runtime/tests/source_from_record.rs`, the `#[ignore]` tests `peak_write`,
`peak_from_record`, `peak_from_graph`), one process per measurement, peak resident set from `/usr/bin/time -l`.
Revision: branch `source-record-905` on `origin/main` plus the change of this issue.
Data: generated, 100,001 nodes (100 containers, a two-level hierarchy), 100,000 edges, one long edge per node, no seed (deterministic
formula in `peak_write`). Graph JSON 12.7 MB, binary record (layout pending) 6.7 MB.

| open a source from | peak resident set | wall time |
|---|---|---|
| the graph JSON (`open_source`, file read into a string) | 168.0 MB | 1.8 s |
| the binary record (`open_source_record`, file read into a buffer) | 156.8 MB | 2.5 s |

The record's transient peak is the loading session (decoded snapshot) plus the source's own session built from the graph taken out of
it; it is not above the peak of opening from the JSON text. A single run each; not repeated. The store's limit (`with_limit`) is
checked against the record's length before decoding and given to the loading session as its byte cap (refusal `tooLarge`).
