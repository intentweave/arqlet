# Fuzzing of the binary readers with the bounded decoded size (#982), 2026-12-26

- Machine: Apple M3, 8 cores, 16 GB, macOS 27.3.1, on mains power, in ordinary use (1-minute load 4 to 6 at the start and end
  of the runs).
- Toolchain: `nightly-2026-10-25`, cargo-fuzz 0.13.2, libfuzzer-sys 0.4.13, AddressSanitizer, overflow checks and debug
  assertions on. One job per target, two targets at a time, `-max_total_time=3600 -max_len=65536 -timeout=25
  -rss_limit_mb=2048 -malloc_limit_mb=1024`. Seeds from `crates/model/tests/fuzz_seeds.rs`, and the corpus of earlier
  one-minute runs.
- Revision: `d4459e77`, built before the runs.
- "cov" and "ft" are libFuzzer's own counts of covered edges and features of the target binary; not a line coverage.

**Every target ran for an uninterrupted hour without a finding.**

| Target | Time | Executions | cov | ft | Peak RSS |
|---|---|---|---|---|---|
| record | 3,601 s | 11,961,928 | 7,215 | 20,501 | 456 MB |
| graph | 3,601 s | 33,347,857 | 4,638 | 10,040 | 544 MB |
| page | 3,601 s | 56,703,658 | 2,684 | 6,529 | 549 MB |
| lookup | 3,601 s | 62,351,212 | 816 | 2,002 | 514 MB |
| checkpoint | 3,601 s | 53,410,114 | 2,967 | 7,177 | 533 MB |
| roundtrip | 3,601 s | 3,328,425 | 7,055 | 21,476 | 450 MB |

The peak RSS is that of the fuzzer's process (corpus, sanitizer, quarantine); the bound on what a reader holds is asserted in
`fuzz/src/lib.rs`. The earlier runs, before the decoded size was bounded, are in `fuzz-20261225-binary-readers-982.md`.
