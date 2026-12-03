// Probe: small reads beside the FIRST slow query after an import / a patch (structures cold).
import {loadNativeEngine} from '../packages/node/index.js';
const nodes = 200000;
const [slowQuery, mode] = [process.argv[2], process.argv[3] ?? 'cold'];
function graph(n) {
  let s = 7;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const ns = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const es = Array.from({length: Math.round(n * 1.5)}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`}));
  return {nodes: ns, edges: es};
}
const engine = loadNativeEngine();
const session = await engine.openSession();
await session.run({op: 'import', graph: graph(nodes), limit: 400});
for (let from = 0; from < nodes; from += 20000) {
  const set = {};
  for (let i = from; i < Math.min(nodes, from + 20000); i++) set[`n${i}`] = {name: `name${(i * 7919) % nodes}`, uid: i};
  await session.run({op: 'payload', set: {nodes: set}, scene: false});
}
if (mode === 'warm') { await session.text(JSON.stringify({op: 'query', query: 'MATCH (n) RETURN count(n)'})); await session.text('{"op":"details","nodeId":"n5"}'); }
const slow = JSON.stringify({op: 'query', query: slowQuery, limit: 300000});
const lat = [];
let done = false;
const t0 = performance.now();
const slowP = session.text(slow).then(a => { done = true; return a.length; });
let i = 0;
while (!done) {
  const t = performance.now();
  await session.text(`{"op":"details","nodeId":"n${(i++ * 104729) % nodes}"}`);
  lat.push([+(t - t0).toFixed(0), +(performance.now() - t).toFixed(1)]);
}
const bytes = await slowP;
const slowMs = performance.now() - t0;
const lats = lat.map(x => x[1]).sort((a, b) => a - b);
console.log(JSON.stringify({slowQuery, mode, slowMs: +slowMs.toFixed(0), bytes, smallCalls: lat.length, p50: lats[Math.floor(lats.length / 2)], max: lats[lats.length - 1], longest: lat.filter(x => x[1] > 20).slice(0, 5)}));
