#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# The browser engine with the operation `query` (ADR 0047, decision 2), built for size as the npm package ships it.
cargo build -p arqlet-wasm --target wasm32-unknown-unknown --profile wasm-size --features query --locked
node apps/demo/build.mjs
node apps/demo/smoke.mjs
# The try-it page (#986): the parser, the live view, the link, with the engine module just built.
node --test apps/demo/flowchart.test.mjs apps/demo/live.test.mjs apps/demo/share.test.mjs apps/demo/check-links.test.mjs apps/demo/check-release.test.mjs apps/demo/scroll.test.mjs apps/demo/glide.test.mjs apps/demo/round.test.mjs apps/demo/look.test.mjs
node apps/demo/browser-walk.mjs
