// Measurement (provisional, #521 step d2): the operations of crates/query-model/examples/chunked_access.rs in WASM, timed here.
//
//   cargo build --profile fast -p arqlet-query-model --example chunked_access_wasm --target wasm32-unknown-unknown
//   node tools/chunked-access-wasm.mjs SIZE [REPS]
//
// One JSON line per measure and variant (flat, chunks of 256, 1024, 4096): median ms of REPS runs, ns per operation.
import { readFileSync } from "node:fs";
import { loadavg } from "node:os";

const size = Number(process.argv[2]);
const reps = Number(process.argv[3] ?? 5);
if (!size) throw new Error("usage: chunked-access-wasm.mjs SIZE [REPS]");
const path = new URL(
  "../target/wasm32-unknown-unknown/fast/examples/chunked_access_wasm.wasm",
  import.meta.url,
);
const { instance } = await WebAssembly.instantiate(readFileSync(path), {});
const { setup, run } = instance.exports;
const nodes = setup(size);
const edges = Math.floor((size * 22) / 10);
const ops = [
  ["index_build", 1],
  ["scan_nodes", nodes],
  ["scan_edges", edges],
  ["seek_id", 50000],
  ["probe_label", 100000],
  ["probe_property", 100000],
  ["expand", 100000],
];
const variants = ["flat", "k256", "k1024", "k4096"];
// `ORDER=reverse` runs them the other way round (to tell what a variant costs from what its place in the run costs).
const order = [...variants.keys()];
if (process.env.ORDER === "reverse") order.reverse();
console.log(
  JSON.stringify({ measure: "environment", target: "wasm32", node: process.version, size, reps, load: loadavg()[0] }),
);
for (const [o, [name, count]] of ops.entries()) {
  // `ONLY=scan_nodes,scan_edges` measures those alone.
  if (process.env.ONLY && !process.env.ONLY.split(",").includes(name)) continue;
  for (const v of order) {
    const variant = variants[v];
    run(v, o);
    const times = [];
    for (let r = 0; r < (o === 0 ? Math.min(reps, 3) : reps); r++) {
      const t = performance.now();
      run(v, o);
      times.push(performance.now() - t);
    }
    times.sort((a, b) => a - b);
    const ms = times[times.length >> 1];
    console.log(
      JSON.stringify({
        size, variant, measure: name, ops: count, target: "wasm32",
        msP50: Math.round(ms * 1000) / 1000,
        nsPerOpMin: Math.round(((times[0] * 1e6) / count) * 1000) / 1000,
        nsPerOp: Math.round(((ms * 1e6) / count) * 1000) / 1000,
        load: Math.round(loadavg()[0] * 1000) / 1000,
      }),
    );
  }
}
