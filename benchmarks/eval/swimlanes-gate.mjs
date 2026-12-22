#!/usr/bin/env node
// Measurement of `swimlanes` (issue #1115, provisional): bpmn-pools (the demo's order-process.json is a copy of it) and a small
// graph with a cycle, a self-loop and parallel edges, with and without the lanes, import and refine, scored with the shared metrics
// (crates/scene/src/metrics.rs through `metrics`): crossings, crossings at a shared endpoint, bends, line-node hits, length, area,
// geometry issues, time. One JSONL row per view, arm and stage.
// Usage: node swimlanes-gate.mjs [--out FILE.jsonl]
import {readFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {ROOT, arqlet, normalizeArqlet, metrics} from './lib.mjs';

const args = process.argv.slice(2);
const OUT = args.includes('--out') ? args[args.indexOf('--out') + 1] : null;
const node = (id, kind, parentId) => ({id, kind, label: id, parentId});
const edge = (id, source, target) => ({id, kind: 'flow', source, target});
const small = {
  defaultDirection: 'lr',
  containerDirections: {'pool:p': 'lr', 'pool:q': 'lr'},
  nodes: [node('pool:p', 'container', null), node('lane:a', 'container', 'pool:p'), node('lane:b', 'container', 'pool:p'),
    node('lane:c', 'container', 'pool:p'), node('pool:q', 'container', null),
    ...['a1', 'a2', 'a3'].map(i => node(i, 'task', 'lane:a')), ...['b1', 'b2'].map(i => node(i, 'task', 'lane:b')),
    ...['c1', 'c2'].map(i => node(i, 'task', 'lane:c')), node('q1', 'task', 'pool:q'), node('q2', 'task', 'pool:q')],
  edges: [edge('e1', 'a1', 'b1'), edge('e2', 'b1', 'c1'), edge('e3', 'c1', 'a2'), edge('e4', 'a2', 'a1'), edge('e5', 'a1', 'a1'),
    edge('e6', 'b1', 'b2'), edge('e7', 'b1', 'b2'), edge('e8', 'a3', 'c2'), edge('e9', 'b2', 'q1'), edge('e10', 'q1', 'q2')],
};
const bpmn = JSON.parse(readFileSync(`${ROOT}benchmarks/inputs/bpmn-pools.json`, 'utf8'));
const lanesOf = graph => graph.nodes.filter(n => n.id.startsWith('lane:')).map(n => n.id);
const views = [['bpmn-pools', bpmn], ['small-cycle-loop-parallel', small]];
const rows = [];
for (const [name, graph] of views) {
  const arms = [['off', {}], ['swimlanes', {swimlanes: {containers: lanesOf(graph)}}],
    ['swimlanes+side', {swimlanes: {containers: lanesOf(graph)}, sideNodesByPeers: true}]];
  for (const [arm, options] of arms) {
    const t0 = performance.now();
    const imported = arqlet({op: 'import', graph, limit: 100, options});
    const importMs = performance.now() - t0;
    const t1 = performance.now();
    const refined = arqlet({op: 'refine', snapshot: imported.snapshot, expectedRevision: imported.snapshot.revision,
      expectedLayoutVersion: imported.snapshot.layoutVersion ?? 0, threads: 1});
    const refineMs = performance.now() - t1;
    for (const [stage, result, ms] of [['import', imported, importMs], ['refine', refined, refineMs]]) {
      const m = metrics(normalizeArqlet(result.snapshot));
      const r = {dataset: name, arm, stage, crossings: m.crossings, sharedEndpointCrossings: m.sharedEndpointCrossings,
        totalCrossings: m.crossings + m.sharedEndpointCrossings, bends: m.bends, lineNodeHits: m.lineNodeHits,
        length: Math.round(m.length), width: Math.round(m.width), height: Math.round(m.height), area: Math.round(m.area),
        geometryIssues: (result.snapshot.geometryIssues ?? []).length, ms: Math.round(ms)};
      rows.push(r);
      console.log(`${name.padEnd(26)} ${arm.padEnd(15)} ${stage.padEnd(7)}: crossings ${r.totalCrossings} (shared ${r.sharedEndpointCrossings}) bends ${r.bends} hits ${r.lineNodeHits} length ${r.length} area ${r.area} (${r.width} x ${r.height}) issues ${r.geometryIssues} ${r.ms} ms`);
    }
  }
}
if (OUT) {
  mkdirSync(OUT.slice(0, OUT.lastIndexOf('/')), {recursive: true});
  writeFileSync(OUT, rows.map(r => JSON.stringify(r)).join('\n') + '\n');
}
