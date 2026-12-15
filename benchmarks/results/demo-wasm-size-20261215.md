# Size of the demo page's engine module, re-measured (ADR 0047, 2026-12-15)

Machine: Apple M3 (arm64), macOS 27.2.1, rustc 1.99.0 (b940084d7 2026-09-28). Engine version 0.17.0, commit `fa7971de` (branch
`lens-carry-749` with `origin/main` merged; the change that crossed the budget). Exact sizes of one build; nothing here is a timing.

Command and file as in `demo-wasm-size-20261213.md`: `cargo build -p arqlet-wasm --target wasm32-unknown-unknown --profile wasm-size
--features query --locked`; `target/wasm32-unknown-unknown/wasm-size/arqlet_wasm.wasm`; gzip is `gzip -9`.

| Module | Raw bytes | gzip bytes |
|---|---|---|
| `arqlet-engine-query.wasm`, `wasm-size` profile, 2026-12-13 (engine 0.16.0) | 13 105 869 | 3 371 613 |
| `arqlet-engine-query.wasm`, `wasm-size` profile, 2026-12-15 | 14 505 488 | 3 690 634 |

Growth in two days: +1.40 MB raw (+10.7 %), +0.32 MB gzip (+9.5 %), from the capabilities merged since (lens renderings, lanes,
compact graph form and its reads, block-diagram shapes and ports, warm-start and write-path work). This result does not break the
growth down by feature.

Budget checked in CI (`apps/demo/figures.json`, `budgetBytes`): raised from 14 500 000 to 16 000 000 raw bytes, about 10 % above
this measurement, as before. The size shown on the page is this file's figure.
