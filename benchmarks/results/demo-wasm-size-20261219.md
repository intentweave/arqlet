# Size of the demo page's engine module, re-measured (ADR 0047, 2026-12-19)

Machine: Apple M3 (arm64), macOS 27.2.1, rustc 1.99.0 (b940084d7 2026-09-28). Engine version 0.19.0, commit `ac9961a6` (branch
`overlay-followups-836`, PR #1010, the change that crossed the budget). Exact sizes of one build; nothing here is a timing.

Command and file as in `demo-wasm-size-20261213.md`: `cargo build -p arqlet-wasm --target wasm32-unknown-unknown --profile wasm-size
--features query --locked`; `target/wasm32-unknown-unknown/wasm-size/arqlet_wasm.wasm`; gzip is `gzip -9`.

| Module | Raw bytes | gzip bytes |
|---|---|---|
| `arqlet-engine-query.wasm`, `wasm-size` profile, 2026-12-13 (engine 0.16.0) | 13 105 869 | 3 371 613 |
| `arqlet-engine-query.wasm`, `wasm-size` profile, 2026-12-15 (engine 0.17.0) | 14 505 488 | 3 690 634 |
| `arqlet-engine-query.wasm`, `wasm-size` profile, 2026-12-19 (engine 0.19.0, #1010) | 16 066 455 | 4 065 494 |

The CI build of the same commit (Linux x64) reported 16 063 764 raw bytes in the demo's smoke check.

Growth in four days: +1.56 MB raw (+10.8 %), +0.37 MB gzip (+10.2 %), from the capabilities merged since (orientation, hover path,
join and payload columns, bus taps, streamed and binary compact import, overlays and their session form). This result does not
break the growth down by feature; #1012 does.

Budget checked in CI (`apps/demo/figures.json`, `budgetBytes`): raised from 16 000 000 to 18 000 000 raw bytes (owner, 2026-12-19),
about 12 % above this measurement. #1012 measures where the bytes go and sets the budget back after shrinking the module.
