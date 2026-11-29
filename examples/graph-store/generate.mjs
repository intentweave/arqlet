// Writes the example's "database": a folder per source with one JSON file per revision (and the properties of that
// revision in a file beside it). Deterministic: the same arguments give the same files.
//   node generate.mjs [folder] [nodesPerSource]
import {mkdirSync, rmSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';

const out = process.argv[2] ?? new URL('./data', import.meta.url).pathname;
const size = Number(process.argv[3] ?? 300);

// A small seeded generator (mulberry32), so no run depends on Math.random.
const rng = seed => () => {
  seed = (seed + 0x6d2b79f5) >>> 0;
  let t = seed;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

// Revision 1: modules (containers) with services in them and calls between services. Each later revision changes a few
// things, as a database would: a service is added, a call is removed, a label changes.
function revision(source, number) {
  const random = rng(source.length * 1000 + 7);
  const modules = Math.max(3, Math.round(size / 25));
  const nodes = [];
  const edges = [];
  for (let m = 0; m < modules; m++) nodes.push({id: `${source}:m${m}`, kind: 'module', label: `module ${m}`, parentId: null});
  const services = [];
  for (let i = 0; i < size - modules; i++) {
    const id = `${source}:s${i}`;
    services.push(id);
    nodes.push({id, kind: 'service', label: `service ${i}`, parentId: `${source}:m${Math.floor(random() * modules)}`});
  }
  for (let i = 0; i < services.length * 1.5; i++) {
    const a = services[Math.floor(random() * services.length)];
    const b = services[Math.floor(random() * services.length)];
    edges.push({id: `${source}:e${i}`, kind: 'calls', source: a, target: b});
  }
  // The changes of revisions 2, 3, ...: the same pseudo-random story for every source.
  for (let r = 2; r <= number; r++) {
    const id = `${source}:s${services.length + r}`;
    nodes.push({id, kind: 'service', label: `service new in ${r}`, parentId: `${source}:m${r % modules}`});
    edges.push({id: `${source}:n${r}`, kind: 'calls', source: id, target: services[r]});
    edges.splice(r, 1);
    nodes.find(n => n.id === services[r + 1]).label = `service renamed in ${r}`;
  }
  const props = {nodes: {}};
  for (const n of nodes) if (n.kind === 'service') props.nodes[n.id] = {owner: `team-${n.id.length % 4}`, doc: `Notes on ${n.label}, revision ${number}. `.repeat(3)};
  return {graph: {nodes, edges}, props};
}

rmSync(out, {recursive: true, force: true});
for (const source of ['orders', 'billing']) {
  mkdirSync(join(out, source), {recursive: true});
  const revisions = source === 'orders' ? 3 : 2;
  for (let r = 1; r <= revisions; r++) {
    const {graph, props} = revision(source, r);
    const name = String(r).padStart(4, '0');
    writeFileSync(join(out, source, `rev-${name}.json`), JSON.stringify({revision: r, graph}));
    writeFileSync(join(out, source, `rev-${name}.props.json`), JSON.stringify(props));
  }
  // The newest revision is published by writing this file last: a reader never sees a revision without its files.
  writeFileSync(join(out, source, 'LATEST'), `${revisions}\n`);
}
console.log(`wrote ${out}`);
