#!/usr/bin/env node
// Provisional (#767): N reads of one native session, sent one after the other (what a session did for the rows and the content
// before #767, and for every read before #353) and sent all at once (the loader runs the reads together on the read threads).
// Wall time and CPU time (user + system, the whole process) of each, by kind of read, repeated; the answers of both are compared.
//
//   node packages/node/build.mjs --features query
//   node benchmarks/parallel-reads.mjs --nodes 180000 --reads 8 --reps 5 > results.jsonl
//
// The two settings alternate within a repetition so that a loaded machine hits both alike. One line per kind and repetition.
import {loadNativeEngine} from '../packages/node/index.js';

const args = process.argv.slice(2);
const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
const nodes = Number(option('--nodes', 180000));
const edgeCount = Number(option('--edges', Math.round(nodes * 2.22)));
const reads = Number(option('--reads', 8));
const reps = Number(option('--reps', 5));
// One setting per process (--mode serial|parallel) makes instructions retired of `/usr/bin/time -l` per setting; --kinds picks the reads.
const only = option('--mode', null);
const picked = option('--kinds', null)?.split(',');

function graph(n, m) {
  let s = 7;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const ns = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`}));
  const es = Array.from({length: m}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes: ns, edges: es};
}

const engine = loadNativeEngine();
const session = await engine.openSession();
const imported = await session.run({op: 'import', graph: graph(nodes, edgeCount), limit: 400, scene: false});
if (!imported.ok) throw Error(imported.error);

const at = i => `n${(i * 104729 + 17) % nodes}`;
const kinds = {
  // A pass over all the edges (the out-degree of every node), the limit differs so that no two requests are the same.
  query: i => ({op: 'query', query: `MATCH (a)-[:calls]->(b) RETURN a.id AS id, count(b) AS c ORDER BY c DESC LIMIT ${5 + i}`}),
  // A walk from one node (cheap: a fraction of a millisecond).
  queryWalk: i => ({op: 'query', query: `MATCH (a {id: '${at(i)}'})-[:calls*1..6]->(b) RETURN count(DISTINCT b) AS c`}),
  exportRows: i => ({op: 'exportRows', limit: 2000 + i}),
  diffRows: i => ({op: 'diffRows', limit: 2000 + i}),
};
const cpu = () => { const u = process.cpuUsage(); return (u.user + u.system) / 1000; };

for (const [kind, make] of Object.entries(kinds)) {
  if (picked && !picked.includes(kind)) continue;
  const texts = Array.from({length: reads}, (_, i) => JSON.stringify(make(i)));
  // Warm: the structures the reads build once.
  for (const t of texts.slice(0, 2)) await session.text(t);
  const expected = [];
  for (const t of texts) expected.push(await session.text(t));
  for (let rep = 0; rep < reps; rep++) {
    const row = {nodes, edges: edgeCount, kind, reads, rep};
    for (const mode of (rep % 2 ? ['parallel', 'serial'] : ['serial', 'parallel']).filter(m => !only || m === only)) {
      const c0 = cpu();
      const w0 = performance.now();
      let got;
      if (mode === 'serial') { got = []; for (const t of texts) got.push(await session.text(t)); }
      else got = await Promise.all(texts.map(t => session.text(t)));
      row[`${mode}WallMs`] = +(performance.now() - w0).toFixed(1);
      row[`${mode}CpuMs`] = +(cpu() - c0).toFixed(1);
      if (JSON.stringify(got) !== JSON.stringify(expected)) throw Error(`${kind} ${mode}: an answer differs`);
    }
    console.log(JSON.stringify(row));
  }
}
console.log(JSON.stringify({exclusiveReads: engine.exclusiveReads(), cores: (await import('node:os')).availableParallelism(), load: (await import('node:os')).loadavg()}));
