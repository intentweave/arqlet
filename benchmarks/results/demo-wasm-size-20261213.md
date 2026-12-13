# Size of the demo page's engine module (ADR 0047, 2026-12-13)

Machine: Apple M3 (arm64), macOS 27.2.1, rustc 1.99.0 (b940084d7 2026-09-28). Engine version 0.16.0, branch `demo-page-v1` on top of
`origin/main` ffc63795. Exact sizes of one build; nothing here is a timing.

Command: `cargo build -p arqlet-wasm --target wasm32-unknown-unknown --profile wasm-size --features query --locked`
(what `apps/demo/build.sh` runs); the file is `target/wasm32-unknown-unknown/wasm-size/arqlet_wasm.wasm`, served as
`arqlet-engine-query.wasm`. gzip is `gzip -9` (zlib level 9 in `apps/demo/build.mjs`).

| Module | Raw bytes | gzip bytes |
|---|---|---|
| `arqlet-engine-query.wasm`, `wasm-size` profile, engine 0.16.0 | 13 105 869 | 3 371 613 |

For comparison, the same kind of module at 0.10.0 was 8 572 478 raw and 2 177 835 gzip
(`engine-query-wasm-20261128.md`); the engine has grown since, and this result does not break the growth down.

Budget checked in CI (`apps/demo/figures.json`, `budgetBytes`): 14 500 000 raw bytes, about 10 % above this measurement. The size
shown on the page is this file's figure.
