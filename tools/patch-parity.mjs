#!/usr/bin/env node
// Native against WASM for the incremental patch (#260): one session of messages (import, patches that add, remove and change
// communities, a toggle, a reveal, a refused patch) answered by `layout-command --sessions` and by the WASM module's session,
// line by line (exit 1 on any difference).
//
//   cargo build --release -p arqlet-runtime --bin layout-command --locked
//   cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked
//   node tools/patch-parity.mjs GRAPH.json     (a code-index shaped graph: directories, files, symbols with `parentId`)
import {readFileSync} from 'node:fs';
import {execFileSync} from 'node:child_process';
import {join} from 'node:path';

const ROOT = new URL('../', import.meta.url).pathname;
const native = join(ROOT, 'target/release/layout-command');
const wasm = join(ROOT, 'target/wasm32-unknown-unknown/release/arqlet_wasm.wasm');
const graph = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const files = graph.nodes.filter(n => n.kind === 'file');
const symbols = graph.nodes.filter(n => n.kind === 'symbol');
const into = (file, tag, count, per) => {
  const nodes = Array.from({length: count}, (_, k) => ({id: `${file}/${tag}${k}`, kind: 'symbol', label: `${tag}${k}`, parentId: file}));
  const edges = nodes.flatMap((n, k) => Array.from({length: per}, (_, j) => ({id: `${tag}-${file}-${k}-${j}`, kind: 'call', source: n.id, target: nodes[(k + 1 + j) % count].id})));
  return {nodes, edges};
};
const view = {levelOfDetail: {nodes: 300, edges: 900}, liftEdges: true};
const script = [
  {op: 'import', graph, limit: 10000, options: view},
  {op: 'patch', patch: into(files[0].id, 'pa', 5, 2)},
  {op: 'patch', patch: {...into(files[1].id, 'pb', 80, 4), removeNodes: [symbols[3].id, symbols[9].id]}},
  {op: 'patch', patch: {removeEdges: [graph.edges[0].id], edges: [{id: 'x1', kind: 'call', source: symbols[1].id, target: symbols[40].id, weight: 2}]}},
  {op: 'toggle', nodeId: files[2].id},
  {op: 'patch', patch: into(files[2].id, 'pc', 12, 3)},
  {op: 'reveal', nodeIds: [symbols[200].id]},
  {op: 'patch', patch: {removeNodes: [files[3].id]}},
  {op: 'patch', patch: {removeNodes: ['nope']}},
  {op: 'patch', patch: into(files[4].id, 'pd', 7, 2)},
];
const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))].map(l => JSON.stringify(l)).join('\n') + '\n';
const nativeAnswers = execFileSync(native, ['--sessions'], {input: lines, maxBuffer: 1 << 30}).toString().trim().split('\n').slice(1);

const {instance} = await WebAssembly.instantiate(readFileSync(wasm), {env: {lw_now: () => 0, lw_publish: () => {}}});
const api = instance.exports;
const exchange = (text, call) => {
  const encoded = new TextEncoder().encode(text);
  const ptr = api.lw_alloc(encoded.length);
  new Uint8Array(api.memory.buffer, ptr, encoded.length).set(encoded);
  const result = call(ptr, encoded.length);
  const out = Number(result & 0xffffffffn), len = Number(result >> 32n);
  const answer = new TextDecoder().decode(new Uint8Array(api.memory.buffer, out, len));
  api.lw_free(ptr, encoded.length);
  api.lw_free(out, len);
  return answer;
};
const handle = api.lw_session_open();
let differ = 0;
script.forEach((request, i) => {
  const mine = exchange(JSON.stringify(request), (p, l) => api.lw_session_run(handle, p, l));
  const theirs = nativeAnswers[i];
  const same = JSON.stringify(JSON.parse(mine)) === JSON.stringify(JSON.parse(theirs));
  if (!same) differ++;
  console.log(`${same ? 'same     ' : 'DIFFERENT'} ${request.op}${request.patch ? ' (patch)' : ''} ok=${JSON.parse(theirs).ok}`);
});
process.exit(differ ? 1 : 0);
