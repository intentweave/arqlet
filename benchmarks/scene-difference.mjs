#!/usr/bin/env node
// ADR 0023 D1: the size of the scene difference (or of the whole scene sent in its place, "(whole)", #1233) against the
// whole scene, per reference edit, in one session of the WASM
// engine. Bytes of the answer texts (and of them gzipped, level 6): deterministic, no timing. Each applied difference is
// checked against `scene`. Writes a Markdown table to stdout.
//
//   sh apps/playground/build.sh examples/fixtures/small.json   # puts the default engine at packages/engine-client/arqlet.wasm
//   python3 benchmarks/generate.py --no-manifest
//   node benchmarks/scene-difference.mjs
import {readFileSync} from 'node:fs';
import {gzipSync} from 'node:zlib';
import {createEngine} from '../packages/engine-client/wasm-client.js';
import {applySceneDifference} from '../packages/engine-client/scene-difference.js';

const root = new URL('../', import.meta.url);
const run = await createEngine(readFileSync(new URL('packages/engine-client/arqlet.wasm', root)));
const VIEWS = [['small', 'examples/fixtures/small.json', 100], ['cloud-architecture', 'benchmarks/datasets/cloud-architecture.json', 100],
  ['mixed-layouts', 'benchmarks/datasets/mixed-layouts.json', 200], ['tree-100', 'benchmarks/datasets/tree-100.json', 200]];
const size = text => [Buffer.byteLength(text), gzipSync(text).length];

console.log('| View | Nodes / routes | Edit | Scene bytes | Difference bytes | Share | Scene gz | Difference gz | Share gz |');
console.log('|---|---|---|---:|---:|---:|---:|---:|---:|');
for (const [name, file, limit] of VIEWS) {
  const graph = JSON.parse(readFileSync(new URL(file, root), 'utf8'));
  const opened = run.openSession();
  const session = opened.run;
  const ask = request => {
    const answer = session(request);
    if (!answer.ok) throw Error(`${name} ${request.op}: ${answer.error}`);
    return answer;
  };
  ask({op: 'import', graph, limit, scene: false});
  let held = applySceneDifference(null, ask({op: 'sceneDifference'}));
  const ids = new Set(held.scene.nodes.map(n => n.id));
  const containers = held.scene.nodes.filter(n => n.container && !n.collapsed);
  // The last expanded container with a parent, else any: a collapse inside the view.
  const container = (containers.filter(n => n.parentId).at(-1) ?? containers.at(-1))?.id;
  const leaf = held.scene.nodes.find(n => !n.container && !n.aggregate);
  const edge = graph.edges.find(e => ids.has(e.source) && ids.has(e.target));
  const edits = [
    ...(container ? [['collapse a container', {op: 'toggle', nodeId: container}], ['expand it', {op: 'toggle', nodeId: container}]] : []),
    ['add a node and an edge', {op: 'patch', patch: {nodes: [{id: 'diff-node', kind: leaf.kind, label: 'Added', parentId: leaf.parentId ?? null}],
      edges: [{id: 'diff-edge', kind: 'calls', source: leaf.id, target: 'diff-node'}]}}],
    ['remove them', {op: 'patch', patch: {removeNodes: ['diff-node'], removeEdges: ['diff-edge']}}],
    ...(edge ? [['remove an edge', {op: 'patch', patch: {removeEdges: [edge.id]}}]] : []),
    ['rename a node', {op: 'patch', patch: {changeNodes: [{id: leaf.id, label: `${leaf.label} (renamed)`}]}}],
    ['change the direction', {op: 'direction', nodeId: null, direction: 'tb'}],
  ];
  for (const [what, edit] of edits) {
    ask({...edit, scene: false});
    const before = held;
    const answerText = JSON.stringify(ask({op: 'sceneDifference', from: held.version}));
    held = applySceneDifference(held, JSON.parse(answerText));
    const wholeAnswer = ask({op: 'scene'});
    const wholeText = JSON.stringify(wholeAnswer);
    if (JSON.stringify(held.scene) !== JSON.stringify(wholeAnswer.scene)) throw Error(`${name}, ${what}: not the later scene`);
    const [whole, wholeGz] = size(wholeText), [part, partGz] = size(answerText);
    const share = (a, b) => `${(100 * a / b).toFixed(1)} %`;
    console.log(`| ${name} | ${before.scene.nodes.length} / ${before.scene.routes.length} | ${what} | ${whole} | ${part}${JSON.parse(answerText).scene ? ' (whole)' : ''} | ${share(part, whole)} | ${wholeGz} | ${partGz} | ${share(partGz, wholeGz)} |`);
  }
  opened.close();
}
