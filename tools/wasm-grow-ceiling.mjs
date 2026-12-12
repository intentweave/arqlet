// Opt-in check (#615, not run in CI: it commits about 3.8 GiB): a large allocation near the 4 GiB ceiling of a WASM module
// still succeeds, as it did without the reserve after a grow (`crates/wasm/src/lib.rs`, `reserve_after_grow`).
//
//   node tools/wasm-grow-ceiling.mjs [path/to/arqlet_wasm.wasm]    (default: target/wasm32-unknown-unknown/release)
//
// Allocates 64 MiB blocks until the linear memory is at least 3.1 GiB, then one block of 700 MiB (the 450k `load` case), and
// prints one JSON line. Exit code 1 if the 700 MiB request fails (`lw_alloc` aborts on failure, so it shows as a trap).
// Run it with the module built before and after the change.
import {readFileSync} from 'node:fs';
import {join} from 'node:path';

const path = process.argv[2] ?? join(import.meta.dirname, '../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm');
const {instance} = await WebAssembly.instantiate(readFileSync(path), {env: {lw_now: () => performance.now(), lw_publish: () => {}}});
const api = instance.exports;
const MiB = 1 << 20;
const memory = () => api.memory.buffer.byteLength;
let blocks = 0;
while (memory() < 3.1 * 1024 * MiB) {
  api.lw_alloc(64 * MiB);
  blocks++;
}
const before = memory();
let ok = true;
try {
  api.lw_alloc(700 * MiB);
} catch (e) {
  ok = false;
}
console.log(JSON.stringify({module: path, blocks, memoryBeforeMiB: before / MiB, ok, memoryAfterMiB: memory() / MiB}));
process.exit(ok ? 0 : 1);
