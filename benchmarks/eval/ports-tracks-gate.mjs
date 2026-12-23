#!/usr/bin/env node
// Quality gate of the port and track options (issue #1072, provisional): the 15 fingerprint views, import and refine, scored with the
// shared metrics (crates/scene/src/metrics.rs through `metrics`): crossings, crossings at a shared endpoint, bends, line-node hits,
// length, geometry issues, time, and the counts of the issues (close port pairs, near-parallel runs, jogs in front of a port; corner ports, #1094; jogs at a container's frame, #1099).
// One JSONL row per dataset, arm and stage (`alignPorts` is on by default since 0.21: for a baseline without it pass `--arm base='{"alignPorts":false}'`). Arms: `off` (default options) and one per `--arm NAME=JSON` (options object).
// Usage: node ports-tracks-gate.mjs [--limit 100] [--out FILE.jsonl] [--arm NAME=JSON ...] [DATASET ...]
// `--object` adds the demo's object (`apps/demo/data/arqlet-object.json`, issue #1099) as `object-open` (import) and `object-folded`
// (the same snapshot after `toggle` of all containers to collapsed; stage `toggle`), before the datasets; `--only-object` runs only those.
import {readFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {ROOT, arqlet, normalizeArqlet, metrics} from './lib.mjs';

const args = process.argv.slice(2);
const option = (name, fallback) => {
  const i = args.indexOf(name);
  return i >= 0 ? args.splice(i, 2)[1] : fallback;
};
const LIMIT = Number(option('--limit', 100));
const OUT = option('--out', null);
const ARMS = [['off', {}]];
for (let v; (v = option('--arm', null)) !== null;) {
  const k = v.indexOf('=');
  ARMS.push([v.slice(0, k), JSON.parse(v.slice(k + 1))]);
}
const OBJECT = args.includes('--object') || args.includes('--only-object');
const ONLY_OBJECT = args.includes('--only-object');
for (const flag of ['--object', '--only-object']) if (args.includes(flag)) args.splice(args.indexOf(flag), 1);
const SET = ['cloud-architecture', 'activity-order', 'deployment-cluster', 'state-order', 'state-tcp', 'workflow-dag', 'arqlet-pipeline', 'org-chart', 'uml-class', 'er-diagram', 'bpmn-pools', 'network-vlan', 'petri-net', 'layerweave-code', 'synthetic-2k'];
const selected = ONLY_OBJECT ? [] : args.length ? args : SET;

const rows = [];
const row = (dataset, arm, stage, result) => {
  const m = metrics(normalizeArqlet(result.snapshot));
  rows.push({dataset, arm, stage, crossings: m.crossings, sharedEndpointCrossings: m.sharedEndpointCrossings,
    totalCrossings: m.crossings + m.sharedEndpointCrossings, bends: m.bends, lineNodeHits: m.lineNodeHits, length: Math.round(m.length),
    closePortPairs: m.closePortPairs ?? 0, nearParallelRuns: m.nearParallelRuns ?? 0, portJogs: m.portJogs ?? 0, cornerPorts: m.cornerPorts ?? 0, frameJogs: m.frameJogs ?? 0,
    geometryIssues: (result.snapshot.geometryIssues ?? []).length, ms: Math.round(result.ms)});
  const r = rows.at(-1);
  console.log(`${dataset.padEnd(20)} ${arm.padEnd(10)} ${stage.padEnd(7)}: crossings ${r.totalCrossings} (shared ${r.sharedEndpointCrossings}) bends ${r.bends} hits ${r.lineNodeHits} length ${r.length} close ${r.closePortPairs} runs ${r.nearParallelRuns} jogs ${r.portJogs} frame ${r.frameJogs} issues ${r.geometryIssues} ${r.ms} ms`);
};
if (OBJECT) {
  const graph = JSON.parse(readFileSync(`${ROOT}apps/demo/data/arqlet-object.json`, 'utf8'));
  for (const [arm, options] of ARMS) {
    const opened = arqlet({op: 'import', graph, limit: LIMIT, options});
    row('object-open', arm, 'import', opened);
    const folded = arqlet({op: 'toggle', snapshot: opened.snapshot, containers: 'all', to: 'collapsed',
      expectedRevision: opened.snapshot.revision, expectedLayoutVersion: opened.snapshot.layoutVersion ?? 0});
    row('object-folded', arm, 'toggle', folded);
  }
}
for (const name of selected) {
  const graph = JSON.parse(readFileSync(`${ROOT}benchmarks/datasets/${name}.json`, 'utf8'));
  for (const [arm, options] of ARMS) {
    const imported = arqlet({op: 'import', graph, limit: LIMIT, options});
    const refined = arqlet({op: 'refine', snapshot: imported.snapshot, expectedRevision: imported.snapshot.revision,
      expectedLayoutVersion: imported.snapshot.layoutVersion ?? 0, threads: 1});
    for (const [stage, result] of [['import', imported], ['refine', refined]]) row(name, arm, stage, result);
  }
}
if (OUT) {
  mkdirSync(OUT.slice(0, OUT.lastIndexOf('/')), {recursive: true});
  writeFileSync(OUT, rows.map(r => JSON.stringify(r)).join('\n') + '\n');
}
const sum = (arm, stage, key) => rows.filter(r => r.arm === arm && r.stage === stage).reduce((s, r) => s + r[key], 0);
for (const stage of ['import', 'refine']) {
  for (const [arm] of ARMS) {
    console.log(`${stage} TOTAL ${arm}: crossings ${sum(arm, stage, 'totalCrossings')} shared ${sum(arm, stage, 'sharedEndpointCrossings')} bends ${sum(arm, stage, 'bends')} hits ${sum(arm, stage, 'lineNodeHits')} close ${sum(arm, stage, 'closePortPairs')} runs ${sum(arm, stage, 'nearParallelRuns')} jogs ${sum(arm, stage, 'portJogs')} corners ${sum(arm, stage, 'cornerPorts')} frame ${sum(arm, stage, 'frameJogs')} ms ${sum(arm, stage, 'ms')}`);
  }
}
