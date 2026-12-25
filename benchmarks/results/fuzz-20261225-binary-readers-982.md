# Fuzzing of the binary readers (#982), 2026-12-25

- Machine: Apple M3, 8 cores, 16 GB, macOS 27.3.1, shared with other builds (1-minute load from 3 to over 200), on battery.
- Toolchain: `nightly-2026-10-25`, cargo-fuzz 0.13.2, libfuzzer-sys 0.4.13, AddressSanitizer, overflow checks and debug
  assertions on. One job per target, at most two processes, `-max_len=65536 -timeout=25 -rss_limit_mb=2048
  -malloc_limit_mb=1024`. Seeds from `crates/model/tests/fuzz_seeds.rs`; the second round kept the first round's corpus.
- Revisions: first round `0697fc61`, second round `0ffde3ac` (only `fuzz/` and a document differ).
- "cov" and "ft" are libFuzzer's own counts of covered edges and features of the target binary; not a line coverage.

**Only `record` and `graph` completed a clean, uninterrupted hour.** The others ran for less, as listed.

| Target | Round | Time | Executions | cov | ft | End |
|---|---|---|---|---|---|---|
| record | 2 | 3,601 s | 6,506,387 | 7,064 | 20,328 | time limit, no finding |
| graph | 2 | 3,601 s | 19,152,226 | 4,592 | 9,747 | time limit, no finding |
| page | 2 | about 33 min | 31,645,817 | 2,674 | 6,385 | stopped from outside (SIGTERM), no finding |
| lookup | 2 | about 33 min | 33,637,628 | 941 | 2,729 | stopped from outside (SIGTERM), no finding |
| lookup | 1 | 4,251 s wall, machine asleep for part of it | 9,801,961 | 927 | 2,660 | time limit, no finding |
| roundtrip | 1 | 3,913 s wall, machine asleep for part of it | 63,043 | 5,618 | 10,736 | time limit, no finding |
| checkpoint | 1 | about 14 min | 4,107,693 | 2,502 | 5,479 | harness bug (below) |
| record | 1 | about 4 min | 282,800 | 5,970 | 16,226 | reader difference (below) |
| page | 1 | about 9 min | 2,211,800 | 2,403 | 5,514 | harness bug |
| graph | 1 | about 2 min | 377,916 | 3,807 | 7,209 | harness bug |

`checkpoint` and `roundtrip` did not start in the second round. Afterwards every target replayed its saved corpus once on
`0ffde3ac` without a failure.

Findings of the runs:

- An arithmetic overflow in the targets' own size estimate (`fuzz/src/lib.rs`), not in a reader. Fixed; the three inputs run.
- The streaming reader read a `LENS` section flagged as of the source graph, which the whole-file reader ignores (ADR 0046,
  "Fuzzing of the readers"). Not changed.
- "Slow units" of about 900 s in the first round replay in a few milliseconds: the machine slept (power log).
