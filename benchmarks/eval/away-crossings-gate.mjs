#!/usr/bin/env node
// Quality gate of `uncrossTracks` (issue #1022): the 15 fingerprint views, import and refine, with the option off and on (on is the default since 0.21),
// scored with the shared metrics (crates/scene/src/metrics.rs through `metrics`). Records crossings, crossings at a shared endpoint,
// bends, line-node hits, length, geometry issues and the time of import and refine in one JSONL row per dataset and arm.
// Provisional. Usage: node away-crossings-gate.mjs [--limit 100] [--out FILE.jsonl] [DATASET ...]
import {readFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {ROOT, arqlet, normalizeArqlet, metrics} from './lib.mjs';

const args = process.argv.slice(2);
const option = (name, fallback) => {
  const i = args.indexOf(name);
  return i >= 0 ? args.splice(i, 2)[1] : fallback;
};
const LIMIT = Number(option('--limit', 100));
const OUT = option('--out', null);
const SET = ['cloud-architecture', 'activity-order', 'deployment-cluster', 'state-order', 'state-tcp', 'workflow-dag', 'arqlet-pipeline', 'org-chart', 'uml-class', 'er-diagram', 'bpmn-pools', 'network-vlan', 'petri-net', 'layerweave-code', 'synthetic-2k'];
const selected = args.length ? args : SET;
const ARMS = [['off', {uncrossTracks: false}], ['uncross', {}]]; // on is the default since 0.21

const rows = [];
for (const name of selected) {
  const graph = JSON.parse(readFileSync(`${ROOT}benchmarks/datasets/${name}.json`, 'utf8'));
  for (const [arm, options] of ARMS) {
    const imported = arqlet({op: 'import', graph, limit: LIMIT, options});
    const refined = arqlet({op: 'refine', snapshot: imported.snapshot, expectedRevision: imported.snapshot.revision,
      expectedLayoutVersion: imported.snapshot.layoutVersion ?? 0, threads: 1});
    for (const [stage, result] of [['import', imported], ['refine', refined]]) {
      const m = metrics(normalizeArqlet(result.snapshot));
      rows.push({dataset: name, arm, stage, crossings: m.crossings, sharedEndpointCrossings: m.sharedEndpointCrossings,
        totalCrossings: m.crossings + m.sharedEndpointCrossings, bends: m.bends, lineNodeHits: m.lineNodeHits, length: Math.round(m.length),
        geometryIssues: (result.snapshot.geometryIssues ?? []).length, ms: Math.round(result.ms)});
    }
    const r = rows.at(-1);
    console.log(`${name.padEnd(20)} ${arm.padEnd(7)} refined: crossings ${r.totalCrossings} (shared ${r.sharedEndpointCrossings}) bends ${r.bends} hits ${r.lineNodeHits} issues ${r.geometryIssues} ${r.ms} ms`);
  }
}
if (OUT) {
  mkdirSync(OUT.slice(0, OUT.lastIndexOf('/')), {recursive: true});
  writeFileSync(OUT, rows.map(r => JSON.stringify(r)).join('\n') + '\n');
}
const sum = (arm, stage, key) => rows.filter(r => r.arm === arm && r.stage === stage).reduce((s, r) => s + r[key], 0);
for (const stage of ['import', 'refine']) {
  console.log(`${stage} TOTAL`, ...ARMS.map(([arm]) => `${arm}: crossings ${sum(arm, stage, 'totalCrossings')} shared ${sum(arm, stage, 'sharedEndpointCrossings')} bends ${sum(arm, stage, 'bends')} hits ${sum(arm, stage, 'lineNodeHits')} ms ${sum(arm, stage, 'ms')}`));
}
