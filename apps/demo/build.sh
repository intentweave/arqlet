#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
# The browser engine with the operation `query` (ADR 0047, decision 2), built for size as the npm package ships it.
cargo build -p arqlet-wasm --target wasm32-unknown-unknown --profile wasm-size --features query --locked
node apps/demo/build.mjs
node apps/demo/smoke.mjs
node apps/demo/browser-walk.mjs
