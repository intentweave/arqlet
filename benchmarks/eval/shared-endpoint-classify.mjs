#!/usr/bin/env node
// Classifies the crossings at a shared endpoint (issue #1021): pairs of routes that share a node and cross.
// Provisional heuristic classes, from the drawn routes and the resolved ports:
//   explicit        a port of the pair at the shared node is explicit (declared, or edgePorts): kept as given, unavoidable;
//   same-side       both ports lie on the same side of the shared node and the routes cross in their end parts there
//                   (the first two segments from the port): swapping the two ports removes the crossing (port order);
//   other-side      the ports lie on different sides and the routes cross in their end parts: moving one port to another side;
//   away            the routes cross elsewhere than in the end parts at the shared node: not a matter of the port order;
//   self-loop       one of the two edges is a self-loop.
// Usage: node shared-endpoint-classify.mjs [--limit 100] [--options '{"portPlacement":"symmetric"}'] [--refine 1] [--out FILE.jsonl] [DATASET ...]
import {readFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {ROOT, arqlet, normalizeArqlet, metrics} from './lib.mjs';

const args = process.argv.slice(2);
const option = (name, fallback) => {
  const i = args.indexOf(name);
  return i >= 0 ? args.splice(i, 2)[1] : fallback;
};
const LIMIT = Number(option('--limit', 100));
const OPTIONS = JSON.parse(option('--options', '{}'));
const REFINE = option('--refine', '1') !== '0';
const OUT = option('--out', null);
const DEFAULT_SET = ['activity-order', 'network-vlan', 'deployment-cluster', 'org-chart', 'cloud-architecture', 'arqlet-pipeline', 'uml-class', 'bpmn-pools', 'fixed-ports', 'petri-net', 'layerweave-code', 'state-tcp', 'er-diagram', 'can-bus', 'self-loops', 'state-order'];
const selected = args.length ? args : DEFAULT_SET;
const EPS = 1e-9;

const cross = (a, b, c, d) => {
  const o = (p, q, r) => (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
  const d1 = o(a, b, c), d2 = o(a, b, d), d3 = o(c, d, a), d4 = o(c, d, b);
  return ((d1 > EPS && d2 < -EPS) || (d1 < -EPS && d2 > EPS)) && ((d3 > EPS && d4 < -EPS) || (d3 < -EPS && d4 > EPS));
};

export function classify(snapshot) {
  const drawing = normalizeArqlet(snapshot);
  const ports = new Map(snapshot.resolvedPorts.map(p => [`${p.edgeId}:${p.endpoint}`, p]));
  const byNode = new Map();
  for (const e of drawing.edges) for (const n of new Set([e.source, e.target])) {
    if (!byNode.has(n)) byNode.set(n, []);
    byNode.get(n).push(e);
  }
  const seen = new Set(), counts = {}, pairs = [];
  const add = (cls, info) => { counts[cls] = (counts[cls] ?? 0) + 1; pairs.push({cls, ...info}); };
  for (const [node, edges] of byNode) {
    for (let i = 0; i < edges.length; i++) for (let j = i + 1; j < edges.length; j++) {
      const [a, b] = edges[i].id < edges[j].id ? [edges[i], edges[j]] : [edges[j], edges[i]];
      const key = `${a.id}|${b.id}`;
      if (seen.has(key)) continue;
      // The end part of a route at the node: the first two segments from the end that lies at the node.
      const endPart = (e, n) => {
        const pts = e.points;
        const atStart = e.source === n;
        const idx = [];
        const total = pts.length - 1;
        for (let s = 0; s < Math.min(2, total); s++) idx.push(atStart ? s : total - 1 - s);
        return new Set(idx);
      };
      let any = false, inEnd = false;
      for (let s = 0; s + 1 < a.points.length; s++) for (let t = 0; t + 1 < b.points.length; t++) {
        if (!cross(a.points[s], a.points[s + 1], b.points[t], b.points[t + 1])) continue;
        any = true;
        if (endPart(a, node).has(s) && endPart(b, node).has(t)) inEnd = true;
      }
      if (!any) continue;
      seen.add(key);
      if (a.source === a.target || b.source === b.target) { add('self-loop', {a: a.id, b: b.id, node}); continue; }
      const roles = e => (e.source === node ? ['source'] : []).concat(e.target === node ? ['target'] : []);
      const pa = roles(a).map(r => ports.get(`${a.id}:${r}`)), pb = roles(b).map(r => ports.get(`${b.id}:${r}`));
      const info = {a: a.id, b: b.id, node};
      if ([...pa, ...pb].some(p => p?.explicit)) { add('explicit', info); continue; }
      if (!inEnd) { add('away', info); continue; }
      const sameSide = pa.some(x => pb.some(y => x && y && x.side === y.side));
      add(sameSide ? 'same-side' : 'other-side', info);
    }
  }
  return {counts, pairs};
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const rows = [];
  const total = {};
  for (const name of selected) {
    const graph = JSON.parse(readFileSync(`${ROOT}benchmarks/datasets/${name}.json`, 'utf8'));
    const imported = arqlet({op: 'import', graph, limit: LIMIT, options: OPTIONS});
    let snapshot = imported.snapshot;
    if (REFINE) {
      snapshot = arqlet({op: 'refine', snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion ?? 0, threads: 1}).snapshot;
    }
    const m = metrics(normalizeArqlet(snapshot));
    const {counts, pairs} = classify(snapshot);
    const shared = Object.values(counts).reduce((x, y) => x + y, 0);
    for (const [k, v] of Object.entries(counts)) total[k] = (total[k] ?? 0) + v;
    rows.push({dataset: name, options: OPTIONS, crossings: m.crossings, sharedEndpointCrossings: m.sharedEndpointCrossings, sharedPairs: shared, counts, bends: m.bends, lineNodeHits: m.lineNodeHits});
    console.log(`${name.padEnd(22)} crossings ${String(m.crossings).padStart(4)} shared-endpoint ${String(m.sharedEndpointCrossings).padStart(3)} (pairs ${shared}) ${JSON.stringify(counts)}`);
  }
  console.log('TOTAL', JSON.stringify(total));
  if (OUT) {
    mkdirSync(OUT.slice(0, OUT.lastIndexOf('/')), {recursive: true});
    writeFileSync(OUT, rows.map(r => JSON.stringify(r)).join('\n') + '\n');
  }
}
