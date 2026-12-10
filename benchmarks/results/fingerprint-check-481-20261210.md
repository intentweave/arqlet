# Default fingerprints after the second detail gate (#481), 2026-12-10

The option `levelOfDetail.detailSecondGate` is off and omitted by default, so the default path must not change. Checked with a
release `bench` (`cargo build --release -p arqlet-runtime --bin bench --features benchmark-timings --locked`, revision `1c5454f`
plus the working tree of branch `small-0-15-403-481`, Apple M3, shared machine) on the 15 views of
`fingerprints-20261207-default-0.14.0.jsonl` at threads 1 and 4 (`--limit 100 --reps 1 --threads 1,4`, as that file was recorded),
compared with `benchmarks/fingerprint_compare.py`:

```
summary: identical 14, input changed 1
```

The 14 are identical (geometry and the full snapshot, at both thread counts: the compare reads `refineFingerprint` and
`geometryFingerprint`). The 15th, `layerweave-code`, is the known dataset drift: the graph in this checkout's
`benchmarks/datasets/` (copied from the main checkout, not regenerated here) has 2,778 nodes and 8,235 edges, the recorded one
2,679 and 7,489, so it is not the same input. That view was not comparable and is not claimed.
