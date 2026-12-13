# First lens with the default of a large scope (#693, ADR 0051 section 6), 2026-12-13

Before and after of the default (`liftEdges: true` and `levelOfDetail.nodes: 1500` for a scope of 1,000 members or more) on the
`scopes_memory` lens case. **Not a quiet-machine result:** the machine was shared with other agents (see the load below), so milliseconds are upper bounds
and the ratio is what to read; memory and round counts are exact.

## Setup

- **Machine and build:** Apple M3, 8 cores, 16 GB, macOS 27.2, rustc 1.99.0; `cargo build --release --locked -p arqlet-runtime --features query --example scopes_memory` (thin LTO), native, no WASM.
- **Revision:** origin/main `ffc63795` plus the change of #693. Synthetic seed 586, scale 1.0 (176,000 nodes, 385,605 edges); `scopes_memory ops 3 lens`, n = 3, one fresh session per repetition.
- **Before:** the same binary with `LENS_OPTIONS='{"liftEdges":false,"levelOfDetail":null}'` (the request names the old defaults off; new driver variable, it changes nothing else), which is the drawing of main.
  **After:** no options, so the default applies.
- **Load (`uptime`, 1 / 5 / 15 min):** before block start 13.97 / 28.81 / 47.10, end 12.50 / 28.01 / 46.60; after block start 17.52 / 31.40 / 48.85, end 13.97 / 28.81 / 47.10. Per case (`load` field): 14.66 (before) and 13.33 (after) for the 3,000 case.
  The blocks ran back to back; the load is far above the 4 of the earlier quiet baselines.

## Result (median ms of n = 3, min to max in brackets)

| Case | Members | Default applies | First scene before | First scene after | First lens before (open + host + scene) | First lens after | Memory after first scene before / after |
|---|--:|---|--:|--:|--:|--:|--:|
| subtree | 3,000 | yes | 6,885 (6,664-8,278) | 127 (126-154) | 8,598 (8,102-9,569) | 1,570 (1,479-1,862) | 80.9 MB / 34.7 MB |
| subtree | 500 | no (below 1,000) | 484 (380-1,519) | 352 (339-363) | 729 | 462 | 12.1 MB / 12.1 MB |
| neighbourhood, 2 hops | 91 | no | 11.0 | 10.4 | 34.3 | 32.1 | 5.6 MB / 5.6 MB |

- The 3,000-member scene is 54 times faster at this load (6.9 s to 0.13 s); the first lens is now the structure part (open, 1.3 to 1.7 s at this load), as the budget measurement of 2026-12-13 predicted.
- The rows below the threshold run the unchanged path: same memory to the byte (the 500 case differs by 1 byte per node in one phase, within run-to-run variation of the allocator), same rounds; their millisecond differences are load.
  The correctness evidence for "unchanged" is the tests (`scope_default::`, the scope goldens unchanged), not these timings.
- Other measures of the default (nodes drawn, routes, containers closed) at the budget of 1,500 are in `first-lens-budget-20261213.md` (203 closed containers, 211 routes, 106 ms scene on a calm machine).
- Whole-graph default fingerprints: 15 views, threads 1 and 4, release, compared with `fingerprints-20261212-default-0.16.0.jsonl` by `fingerprint_compare.py`: identical 15.
