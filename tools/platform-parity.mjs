#!/usr/bin/env node
// Cross-platform determinism: every request below must give the same response from the native `layout-command` of this
// platform and from the WASM engine (which computes the same everywhere, so native = WASM on every platform means every
// platform computes the same). Prints one line per request and, with `--digest`, the SHA-256 of each response, so that
// runs on different platforms can be compared directly. Exits 1 on any difference.
//
//   cargo build --release -p arqlet-runtime --bin layout-command --features query --locked
//   cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --features query --locked
//   python3 benchmarks/generate.py --no-manifest
//   python3 benchmarks/overview/generate.py --nodes 10000 --seed 1 --out benchmarks/datasets/overview-10000.json
//   node tools/platform-parity.mjs [--digest]
//
// The builds are `release` by default. `ARQLET_PARITY_PROFILE=fast` reads the same three builds made with
// `--profile fast` (target/fast, target/wasm32-unknown-unknown/fast): the digests are the same (pull requests use it,
// .github/workflows/platforms.yml; `main` and releases use `release`).
//
// With `--node` (ADR 0030) the native Node module (`crates/node`, built with
//   cargo build --release -p arqlet-node --features query --locked
// ) answers every request too, and its answer text must be the same bytes as the WASM engine's answer text (not only the
// same JSON value); a sequence of session requests is compared the same way. The printed lines and digests do not change.
import {readFileSync, existsSync} from 'node:fs';
import {execFileSync as execFileSyncRaw} from 'node:child_process';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import {createEngine} from '../packages/engine-client/wasm-client.js';
import {loadNativeEngine} from '../packages/node/index.js';
import {reachOracle} from '../examples/e2e-store/oracle.mjs';
import {encodeColumnBatch} from '../packages/engine-client/session.js';
import {applySceneDifference} from '../packages/engine-client/scene-difference.js';

// Every child process gets a timeout (a hung native process once blocked a CI step for 35 minutes, #643): on expiry the
// last printed line (the case before the hanging one) and the request's start are reported, and the run exits 1.
const CALL_TIMEOUT_MS = 600000; // 10 min: a 10,000-node overview took over 2 min on a heavily loaded machine
let lastLine = '(none yet)';
const log = console.log;
console.log = (...a) => { lastLine = a.join(' '); log(...a); };
function execFileSync(file, ...rest) {
  const opts = rest.find(a => a && !Array.isArray(a));
  try { return execFileSyncRaw(file, ...rest.filter(a => Array.isArray(a)), {...opts, timeout: CALL_TIMEOUT_MS}); }
  catch (e) {
    if (e.code !== 'ETIMEDOUT') throw e;
    console.error(`TIMEOUT after ${CALL_TIMEOUT_MS / 1000} s: ${file} ${rest.filter(Array.isArray).flat().join(' ')}\n  last printed line: ${lastLine}\n  input starts: ${String(opts?.input ?? '').slice(0, 200)}`);
    process.exit(1);
  }
}

const ROOT = new URL('../', import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1');
const exe = process.platform === 'win32' ? '.exe' : '';
const profile = process.env.ARQLET_PARITY_PROFILE || 'release';
const native = join(ROOT, `target/${profile}/layout-command${exe}`);
const wasm = join(ROOT, `target/wasm32-unknown-unknown/${profile}/arqlet_wasm.wasm`);
const withNode = process.argv.includes('--node');
const addon = join(ROOT, `target/${profile}`, {darwin: 'libarqlet_node.dylib', win32: 'arqlet_node.dll'}[process.platform] ?? 'libarqlet_node.so');
for (const f of [native, wasm, ...(withNode ? [addon] : [])]) if (!existsSync(f)) { console.error(`Missing ${f}; build it first (see the header).`); process.exit(2); }
const run = await createEngine(readFileSync(wasm));

// The in-process addon has no child process to time out (napi-rs tasks on libuv's thread pool, ADR 0030; a hang at 0 % CPU, #663):
// every call of it (and of the sessions, sources and views it opens) is raced against the same timeout. On expiry the call
// that did not settle is named (method, session, start of the request) with the last printed line, and the run exits 1.
let watchedHandles = 0;
const OPENS = new Set(['openSession', 'openSource', 'openView']);
function watched(target, label) {
  return new Proxy(target, {
    apply: (fn, self, args) => watchedCall(fn, self, args, label),
    get(obj, key, receiver) {
      const value = Reflect.get(obj, key, receiver);
      return typeof value === 'function' && typeof key === 'string' ? (...args) => watchedCall(value, obj, args, `${label}.${key}`, OPENS.has(key)) : value;
    },
  });
}
function watchedCall(fn, self, args, name, opens = false) {
  const result = Reflect.apply(fn, self, args);
  if (typeof result?.then !== 'function') return result;
  let timer;
  const expired = new Promise((_, reject) => {
    timer = setTimeout(() => {
      const first = args[0];
      const start = typeof first === 'string' ? first : first === undefined ? '' : JSON.stringify(first) ?? String(first);
      console.error(`TIMEOUT after ${CALL_TIMEOUT_MS / 1000} s: node addon ${name}\n  last printed line: ${lastLine}\n  request starts: ${start.slice(0, 200)}`);
      process.exit(1);
    }, CALL_TIMEOUT_MS);
  });
  return Promise.race([result, expired]).then(v => (opens && v && typeof v === 'object' ? watched(v, `${name}#${++watchedHandles}`) : v)).finally(() => clearTimeout(timer));
}
const node = withNode ? watched(loadNativeEngine({path: addon}), 'node') : null;

// The WASM engine's answers as text, exactly as the module writes them (no JSON round trip), for the byte comparison with
// the native Node module: `dispatch`, and sessions by handle.
async function rawWasm(bytes) {
  const {instance} = await WebAssembly.instantiate(bytes, {env: {lw_now: () => 0, lw_publish: () => {}}});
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
  return {
    run: text => exchange(text, (p, l) => api.lw_run(p, l)),
    open: () => api.lw_session_open(),
    session: (id, text) => exchange(text, (p, l) => api.lw_session_run(id, p, l)),
    close: id => api.lw_session_close(id),
  };
}
const wasmText = await rawWasm(readFileSync(wasm));
const graph = f => JSON.parse(readFileSync(join(ROOT, f), 'utf8'));
// The demo's metro map (#1088): the doctoral lineages of the physicists extract, as the explorer imports them.
const lineages = () => {
  const whole = graph('apps/demo/data/wikidata-physicists.json');
  const edges = whole.edges.filter(e => e.kind === 'doctoral advisor');
  const linked = new Set(edges.flatMap(e => [e.source, e.target]));
  return {...whole, nodes: whole.nodes.filter(n => linked.has(n.id)), edges, defaultStrategy: 'octilinear', defaultRouting: 'straight'};
};
// `n` components, each a hub with `leaves` leaves, as an octilinear area.
const componentsGraph = (n, leaves) => {
  const nodes = [], edges = [];
  for (let c = 0; c < n; c++) {
    nodes.push({id: `h${c}`, kind: 'k', label: 'hub'});
    for (let l = 0; l < leaves; l++) {
      nodes.push({id: `n${c}_${l}`, kind: 'k', label: 'leaf'});
      edges.push({id: `e${c}_${l}`, kind: 'line', source: `h${c}`, target: `n${c}_${l}`});
    }
  }
  return {nodes, edges, defaultDirection: 'auto', defaultStrategy: 'octilinear'};
};
// A 5 by 5 complete bipartite graph with big labels on every edge: some of them find no place.
const labelledIds = side => Array.from({length: 5}, (_, i) => `${side}${i}`);
const labelled = {nodes: [...labelledIds('l'), ...labelledIds('r')].map(id => ({id, kind: 'k', label: id})),
  edges: labelledIds('l').flatMap(l => labelledIds('r').map(r => ({id: `${l}-${r}`, kind: 'calls', source: l, target: r})))};
// A bounded settle (#907): two folders of four leaves, the earlier places of all but two leaves (new ones), `settle: "changed"`.
const settled = {nodes: ['c0', 'c1'].flatMap(c => [{id: c, kind: 'dir', label: c}, ...[0, 1, 2, 3].map(i => ({id: `${c}/n${i}`, kind: 'fn', label: 'n', parentId: c}))]),
  edges: ['c0', 'c1'].flatMap(c => [0, 1, 2, 3].map(i => ({id: `${c}/e${i}`, kind: 'call', source: `${c}/n${i}`, target: `${c}/n${(i + 1) % 4}`}))).concat([{id: 'x', kind: 'call', source: 'c0/n0', target: 'c1/n2'}])};
const settledNodes = {c0: {x: -60, y: 0, r: 40}, c1: {x: 60, y: 0, r: 40}};
for (const [c, dx] of [['c0', -60], ['c1', 60]]) [[-20, -20], [20, -20], [20, 20]].forEach(([x, y], i) => { settledNodes[`${c}/n${i}`] = {x: dx + x, y, r: 8, parent: c}; });
const labelledSpecs = Object.fromEntries(labelled.edges.map(e => [e.id, {text: e.id, width: 120, height: 50}]));
// A block diagram (#772): node text blocks, anchored multi-line edge labels, and every declared port, also those no edge uses.
const block = {nodes: ['a', 'b', 'c'].map(id => ({id, kind: 'block', label: id})),
  edges: [{id: 'ab', kind: 'signal', source: 'a', target: 'b'}, {id: 'bc', kind: 'signal', source: 'b', target: 'c'}],
  ports: [{id: 'a.out', nodeId: 'a', side: 'right', offset: 0.5}, {id: 'a.en', nodeId: 'a', side: 'top', offset: 0.5}, {id: 'b.in', nodeId: 'b', side: 'left', offset: 0.5}, {id: 'b.spare', nodeId: 'b', side: 'bottom', offset: 0.25}],
  edgePorts: [{edgeId: 'ab', sourcePort: 'a.out', targetPort: 'b.in'}]};
const blockOptions = {nodeText: {a: {text: 'gain = 2\nbias = 0.5', width: 120, height: 30}, b: {text: 'order = 4', width: 90, height: 15}},
  edgeLabels: {ab: {text: 'u\n[V]', width: 40, height: 30, anchor: true}, bc: {text: 'y', width: 20, height: 15, anchor: true}},
  portLabels: {'a.en': {text: 'enable', width: 44, height: 14}}, appearance: {showPorts: true, declaredPorts: true}};
const elk = {id: 'root', layoutOptions: {'elk.direction': 'RIGHT'},
  children: Array.from({length: 60}, (_, i) => ({id: `n${i}`, width: 40, height: 30})),
  edges: Array.from({length: 80}, (_, i) => ({id: `e${i}`, sources: [`n${i % 60}`], targets: [`n${(i * 7 + 3) % 60}`]}))};
// A dense organic view from a fixed generator (a linear congruential sequence: the same on every platform).
function denseOrganic(nodes, edges) {
  let s = 722;
  const next = n => Math.floor(((s = (s * 1103515245 + 12345) % 2147483648) / 2147483648) * n);
  const ns = Array.from({length: nodes}, (_, i) => ({id: `q${i}`, kind: 'entity', label: `Q${i}`}));
  const es = Array.from({length: edges}, (_, i) => {
    const a = next(nodes);
    const b = (a + 1 + next(12)) % nodes;
    return {id: `r${i}`, kind: 'link', source: `q${a}`, target: `q${b}`};
  });
  return {nodes: ns, edges: es, defaultStrategy: 'organic'};
}
// An organic view of many small components (chains, a parallel link and a loop on some, isolated nodes), for the component packing.
function manyComponents(chains, len, singles) {
  const ns = [], es = [];
  for (let c = 0; c < chains; c++) {
    for (let k = 0; k < len; k++) {
      ns.push({id: `c${c}-${k}`, kind: 'entity', label: `C${c} ${k}`});
      if (k > 0) es.push({id: `e${c}-${k}`, kind: 'link', source: `c${c}-${k}`, target: `c${c}-${k - 1}`});
    }
    if (c % 7 === 0) {
      es.push({id: `p${c}`, kind: 'link', source: `c${c}-1`, target: `c${c}-0`});
      es.push({id: `l${c}`, kind: 'link', source: `c${c}-0`, target: `c${c}-0`});
    }
  }
  for (let s = 0; s < singles; s++) ns.push({id: `s${s}`, kind: 'entity', label: `S${s}`});
  return {nodes: ns, edges: es, defaultStrategy: 'organic'};
}
const requests = [
  ['import small (layered)', {op: 'import', graph: graph('examples/fixtures/small.json'), limit: 100}],
  ['import cloud-architecture', {op: 'import', graph: graph('benchmarks/datasets/cloud-architecture.json'), limit: 100}],
  ['import organic-25', {op: 'import', graph: graph('benchmarks/datasets/organic-25.json'), limit: 200}],
  ['import organic-100', {op: 'import', graph: graph('benchmarks/datasets/organic-100.json'), limit: 200}],
  // A work budget (#884): refused in the repair (the scans it took are in the answer), and a budget that is met.
  ['import organic-advisor-200, layoutWorkBudget refused in repair', {op: 'import', graph: graph('examples/fixtures/organic-advisor-200.json'), limit: 200, scene: false, options: {layoutWorkBudget: 1000}}],
  ['import organic-advisor-200, layoutWorkBudget met', {op: 'import', graph: graph('examples/fixtures/organic-advisor-200.json'), limit: 200, scene: false, options: {layoutWorkBudget: 1000000}}],
  ['import tree-100', {op: 'import', graph: graph('benchmarks/datasets/tree-100.json'), limit: 200}],
  ['import mixed-layouts', {op: 'import', graph: graph('benchmarks/datasets/mixed-layouts.json'), limit: 200}],
  // separateContainers (ADR 0038, provisional): every container on its own, every edge on its own and bundled.
  ['import state-tcp separateContainers', {op: 'import', graph: graph('benchmarks/datasets/state-tcp.json'), limit: 100, options: {separateContainers: true, crossingEdges: 'individual'}}],
  ['import state-tcp separateContainers bundled', {op: 'import', graph: graph('benchmarks/datasets/state-tcp.json'), limit: 100, options: {separateContainers: true, crossingEdges: 'bundled'}}],
  // The octilinear star with its refinement (octilinearRefine): the made-up city's metro (cycles between its lines) placed
  // as an octilinear area, and the vehicle's buses as metro lines.
  ['import metro-map octilinear refined', {op: 'import', graph: {...graph('benchmarks/datasets/metro-map.json'), defaultDirection: 'auto', defaultStrategy: 'octilinear', defaultRouting: 'straight'}, limit: 100, options: {octilinearRefine: true}}],
  ['import vehicle-metro refined', {op: 'import', graph: graph('benchmarks/datasets/vehicle-metro.json'), limit: 100, options: {octilinearRefine: true}}],
  // Ports at the lines between the centres and detours without slanted segments (#1088).
  ['import lineages octilinear refined', {op: 'import', graph: lineages(), limit: 1000, options: {busStyle: 'lines', octilinearRefine: true}}],
  // The groups of a nested octilinear drawing on columns and rows of their own sizes, and their links on the 45 degree grid (#1100).
  ['import object octilinear compact links', {op: 'import', graph: (({containerDirections, ...g}) => ({...g, defaultDirection: 'auto', defaultStrategy: 'octilinear'}))(graph('apps/demo/data/arqlet-object.json')), limit: 100, options: {octilinearCompact: true, octilinearLinks: true}}],
  // Several components of an octilinear drawing packed in shelves towards a width to height (octilinearAspect, #717).
  ['import octilinear components aspect', {op: 'import', graph: componentsGraph(9, 4), limit: 100, options: {octilinearAspect: 0.6}}],
  // Edge labels beyond the layered import (#714): the scene's omitted labels, and the overview's label boxes.
  ['import edgeLabels dense', {op: 'import', graph: labelled, limit: 200, options: {edgeLabels: labelledSpecs}}],
  ['import block diagram (text, anchors, declared ports)', {op: 'import', graph: block, limit: 40, options: blockOptions}],
  ['lens aggregate count labels', {op: 'lens', graph: graph('examples/lens/people.json'), lens: {grouping: [{by: {container: 'target', relation: 'worksAt'}}, {by: {container: 'target', relation: 'award'}}], render: {strategy: 'layered', as: 'containers', edgeLabels: {'aggregate:count': {text: '', width: 56, height: 16}}}}}],
  // Routes that stand for several edges count them by kind (#882): lifted between lens groups, collapsed packages, and merged overview lines.
  ['lens routes with kinds', {op: 'lens', graph: graph('examples/lens/people.json'), lens: {grouping: [{by: {container: 'target', relation: 'worksAt'}}, {by: {container: 'target', relation: 'award'}}], render: {strategy: 'layered', as: 'containers'}}}],
  ['import collapsed packages, routes with kinds', {op: 'import', limit: 100, options: {levelOfDetail: {depth: 0}}, graph: {
    nodes: [['p0', null], ['p0/a', 'p0'], ['p0/b', 'p0'], ['p1', null], ['p1/a', 'p1'], ['p1/b', 'p1'], ['p2', null]]
      .map(([id, parentId]) => ({id, kind: parentId ? 'file' : 'package', label: id, ...(parentId ? {parentId} : {})})),
    edges: [['c1', 'calls', 'p0/a', 'p1/a'], ['r1', 'reads_from', 'p0/b', 'p1/a'], ['c2', 'calls', 'p0/a', 'p1/b'], ['w1', 'writes', 'p1/b', 'p0/a'], ['x', 'calls', 'p0/a', 'p2'], ['l', 'calls', 'p1/a', 'p1/a']]
      .map(([id, kind, source, target]) => ({id, kind, source, target}))}}],
  // Canonical order (#906): the same graph listed in another order gives one overview.
  ['overview canonicalOrder', {op: 'overview', graph: {nodes: [...labelled.nodes].reverse(), edges: [...labelled.edges].reverse()}, options: {communities: 0, canonicalOrder: true}}],
  ['overview bounded settle', {op: 'overview', graph: settled, options: {communities: 0, canonicalOrder: true}, start: {nodes: settledNodes, settle: 'changed'}}],
  ['overview edgeLabels', {op: 'overview', graph: labelled, options: {communities: 0, gap: 80, edgeLabels: labelledSpecs}}],
  ['elkLayout', {op: 'elkLayout', graph: elk}],
  ['elkLayout refined', {op: 'elkLayout', graph: elk, refine: true}],
  // #988 (provisional): Cypher CREATE patterns as a graph literal, an answer and refusals with their places.
  ['cypherGraph', {op: 'cypherGraph', text: 'CREATE (a:Service {id: "a", name: "Orders", n: 1.5, t: [1, "x"]})-[:CALLS {label: "sync", w: -2}]->(b:Service {id: "b"}), (a)-[:CALLS]->(b), (c)-[:LOOP]->(c), (g:Group {id: "g", name: "Backend"})-[:CONTAINS]->(a), (g)-[:CONTAINS]->(b), ()'}],
  ['cypherGraph containment', {op: 'cypherGraph', text: 'CREATE (g)-[:HAS]->(a), (h)-[:CONTAINS]->(g)', containment: 'HAS'}],
  ['cypherGraph refused MERGE', {op: 'cypherGraph', text: 'CREATE (a)\nMERGE (b)'}],
  ['cypherGraph refused cycle', {op: 'cypherGraph', text: 'CREATE (a)-[:CONTAINS]->(b), (b)-[:CONTAINS]->(a)'}],
  ['overview 10 000', {op: 'overview', graph: graph('benchmarks/datasets/overview-10000.json')}],
  // Leiden beside Louvain (#237): the overview and the layout's communities, at the default and another resolution.
  ['overview 10 000, Leiden', {op: 'overview', graph: graph('benchmarks/datasets/overview-10000.json'), options: {communityAlgorithm: 'leiden'}}],
  ['overview 10 000, Leiden at resolution 2', {op: 'overview', graph: graph('benchmarks/datasets/overview-10000.json'), options: {communityAlgorithm: 'leiden', communityResolution: 2}, threads: 4}],
  // ADR 0056 (provisional): the hybrid organic placement on a dense view (150 children, 450 links: the constructive
  // placement), once with the stress for comparison (a sparse view), on 1 and on 4 threads.
  ['import dense organic, organicMethod auto', {op: 'import', graph: denseOrganic(150, 450), limit: 200, options: {organicMethod: 'auto'}, threads: 1}],
  ['import dense organic, organicMethod auto, 4 threads', {op: 'import', graph: denseOrganic(150, 450), limit: 200, options: {organicMethod: 'auto'}, threads: 4}],
  ['import dense organic, organicMethod constructive, grid cells in the snapshot and ports along the grid, 4 threads', {op: 'import', graph: denseOrganic(120, 300), limit: 200, options: {organicMethod: 'constructive'}, threads: 4}],
  ['import dense organic, organicMethod constructive', {op: 'import', graph: denseOrganic(60, 150), limit: 200, options: {organicMethod: 'constructive'}}],
  ['import many components, organicMethod constructive', {op: 'import', graph: manyComponents(40, 3, 30), limit: 200, options: {organicMethod: 'constructive'}}],
  ['import many components, organicMethod auto, 4 threads', {op: 'import', graph: manyComponents(40, 3, 30), limit: 200, options: {organicMethod: 'auto'}, threads: 4}],
  ['import advisor (161 components), organicMethod auto', {op: 'import', graph: graph('examples/fixtures/organic-advisor-200.json'), limit: 200, options: {organicMethod: 'auto'}}],
  ['import organic-100, organicMethod auto (stress)', {op: 'import', graph: graph('benchmarks/datasets/organic-100.json'), limit: 200, options: {organicMethod: 'auto'}}],
  ['import organic-100, Leiden communities', {op: 'import', graph: graph('benchmarks/datasets/organic-100.json'), limit: 200, options: {communities: 8, communityAlgorithm: 'leiden'}}],
];
// A view whose repair grid is over its bound, with the sparse grid (#203).
const mesh = JSON.parse(execFileSync(process.execPath, [join(ROOT, 'benchmarks/experiments/bus-mesh.mjs'), '100', '0', 'organic', 'lines', '120', '500'], {maxBuffer: 1 << 30}).toString());
requests.push(['import over the grid bound, sparse repair', {...mesh, options: {...mesh.options, sparseRepairGrid: true}}]);
// A bus view whose first routing leaves conflicts, so the second routing pass and its overlap resolution run (#212, #229).
requests.push(['import with the second routing pass', JSON.parse(execFileSync(process.execPath, [join(ROOT, 'benchmarks/experiments/bus-mesh.mjs'), '60', '12', 'organic', 'lines', '60', '250'], {maxBuffer: 1 << 30}).toString())]);
// Bus taps and bars past boxes (#220): drawn as bars, as lines, and a view whose tap search goes over its first grid bound.
for (const [name, args] of [['bus bars past boxes', ['100', '30', 'organic', 'bar', '60', '250', '11']], ['bus lines past boxes', ['100', '30', 'organic', 'lines', '60', '250', '11']],
  ['bus bars, tap search over the grid bound', ['200', '60', 'organic', 'bar', '120', '500', '7']]]) {
  requests.push(['import ' + name, JSON.parse(execFileSync(process.execPath, [join(ROOT, 'benchmarks/experiments/bus-mesh.mjs'), ...args], {maxBuffer: 1 << 30}).toString())]);
}
// An incremental patch (#257, `incrementalPatch`): a few nodes and edges into one container of an organic view, with and
// without buses; the local path and its checks must give the same answer natively and in WASM.
for (const [name, units, buses, style] of [['no buses', 40, 0, 'lines'], ['bus lines', 40, 6, 'lines'], ['bus bars', 40, 6, 'bar']]) {
  const full = JSON.parse(execFileSync(process.execPath, [join(ROOT, 'benchmarks/experiments/bus-mesh.mjs'), String(units), String(buses), 'organic', style, '24', '80'], {maxBuffer: 1 << 30}).toString());
  full.options = {...full.options, incrementalPatch: true};
  const parent = full.graph.nodes.find(n => n.parentId).parentId;
  const added = new Set(full.graph.nodes.filter(n => n.parentId === parent).slice(0, 3).map(n => n.id));
  const touches = e => added.has(e.source) || added.has(e.target);
  const overview = {...full, graph: {...full.graph, nodes: full.graph.nodes.filter(n => !added.has(n.id)), edges: full.graph.edges.filter(e => !touches(e))}};
  const base = JSON.parse(execFileSync(native, {input: JSON.stringify(overview), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push([`incremental patch, ${name}`, {op: 'patch', snapshot: base, expectedRevision: base.revision, expectedLayoutVersion: base.layoutVersion,
    patch: {nodes: full.graph.nodes.filter(n => added.has(n.id)), edges: full.graph.edges.filter(touches)}}]);
}
// Details inside a box (#725, `measure` with `nodeText`): a snapshot whose boxes were sized by several lines of text, and its scene.
{
  const imported = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: block, limit: 40}), maxBuffer: 1 << 30}).toString());
  const measured = {op: 'measure', snapshot: imported.snapshot, expectedRevision: imported.snapshot.revision, expectedLayoutVersion: imported.snapshot.layoutVersion,
    nodeText: {a: {text: 'years: 1815-1852\nfield: mathematics\nnote: first programmer', width: 160, height: 53}}};
  requests.push(['measure nodeText (details in a box)', measured]);
  const sized = JSON.parse(execFileSync(native, {input: JSON.stringify(measured), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['scene of a box sized by text', {op: 'scene', snapshot: sized}]);
}
// Collapsible compartments (#1150, provisional): rows in compartments, a fold and an unfold through `measure`, and the scenes.
{
  const nd = id => ({id, kind: 'class', label: id});
  const edge = (id, source, target) => ({id, kind: 'uses', source, target});
  const graph = {nodes: ['cls', 'a', 'b', 'e'].map(nd), edges: [edge('e1', 'a', 'cls'), edge('e2', 'cls', 'b'), edge('e3', 'e', 'cls')],
    ports: [{id: 'p1', nodeId: 'cls', side: 'left', offset: 0.5, row: 'a2'}, {id: 'p2', nodeId: 'cls', side: 'left', offset: 0.5, row: 'a3'}, {id: 'p3', nodeId: 'cls', side: 'right', offset: 0.5, row: 'o1'}],
    edgePorts: [{edgeId: 'e1', sourcePort: null, targetPort: 'p1'}, {edgeId: 'e3', sourcePort: null, targetPort: 'p2'}, {edgeId: 'e2', sourcePort: 'p3', targetPort: null}]};
  const row = (id, compartment) => ({id, label: id, width: 120, height: 20, ...(compartment ? {compartment} : {})});
  const nodeRows = {cls: [row('name'), row('a1', 'attributes'), row('a2', 'attributes'), row('a3', 'attributes'), row('o1', 'operations'), row('o2', 'operations')]};
  const run = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const opened = run({op: 'import', graph, limit: 40, options: {nodeRows}}).snapshot;
  const on = (snapshot, extra) => ({snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, ...extra});
  requests.push(['import with compartments', {op: 'import', graph, limit: 40, options: {nodeRows}}],
    ['import with a folded compartment', {op: 'import', graph, limit: 40, options: {nodeRows, foldedCompartments: {cls: ['attributes']}}}],
    ['measure foldCompartments (fold)', {op: 'measure', ...on(opened, {foldCompartments: {cls: {attributes: true, operations: true}}})}]);
  const folded = run({op: 'measure', ...on(opened, {foldCompartments: {cls: {attributes: true, operations: true}}})}).snapshot;
  requests.push(['scene of a folded compartment', {op: 'scene', snapshot: folded}],
    ['measure foldCompartments (unfold)', {op: 'measure', ...on(folded, {foldCompartments: {cls: {attributes: false, operations: false}}})}],
    ['measure foldCompartments (unknown compartment refused)', {op: 'measure', ...on(opened, {foldCompartments: {cls: {nope: true}}})}]);
}
// A row as an edge and back (#1153, provisional): a collection lifted with a label at its end, dropped again, and the refusals.
{
  const nd = id => ({id, kind: 'class', label: id});
  const graph = {nodes: ['Order', 'Line', 'Customer'].map(nd), edges: [{id: 'e1', kind: 'uses', source: 'Order', target: 'Customer'}]};
  const row = (id, target) => ({id, label: id, width: 120, height: 20, ...(target ? {target} : {})});
  const nodeRows = {Order: [row('id'), row('lines', 'Line')]};
  const run = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const first = run({op: 'import', graph, limit: 40, options: {nodeRows}}).snapshot;
  const on = (snapshot, extra) => ({snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, ...extra});
  const lift = {op: 'liftRow', nodeId: 'Order', rowId: 'lines', edge: {id: 'has', kind: 'has', endLabels: {target: {text: '0..*', width: 30, height: 14}}}};
  const lifted = run({...lift, ...on(first, {})}).snapshot;
  requests.push(['liftRow', {...lift, ...on(first, {})}], ['scene of a lifted row', {op: 'scene', snapshot: lifted}],
    ['dropRow', {op: 'dropRow', nodeId: 'Order', rowId: 'lines', ...on(lifted, {})}],
    ['liftRow (row without a target refused)', {...lift, rowId: 'id', ...on(first, {})}],
    ['liftRow (edge id exists, refused)', {...lift, edge: {id: 'e1', kind: 'has'}, ...on(first, {})}]);
}
// A preview inside a collapsed container (#968, `appearance.containerPreview`): the scene of a collapsed view with the option, and a peek of it.
{
  const nd = (id, parentId) => ({id, kind: 'k', label: id, ...(parentId ? {parentId} : {})});
  const small = {nodes: [nd('pkg'), nd('a', 'pkg'), nd('b', 'pkg'), nd('c', 'pkg'), nd('c1', 'c'), nd('c2', 'c'), nd('x')],
    edges: [['ab', 'a', 'b'], ['ac2', 'a', 'c2'], ['xa', 'x', 'a']].map(([id, source, target]) => ({id, kind: 'calls', source, target}))};
  const request = {op: 'import', graph: small, limit: 100, options: {levelOfDetail: {depth: 0}, appearance: {containerPreview: 50}}};
  const previewed = JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['import collapsed, container preview', request],
    ['scene of a collapsed container with a preview', {op: 'scene', snapshot: previewed}],
    ['peek of a collapsed container with a preview option', {op: 'peek', snapshot: previewed, nodeId: 'pkg'}]);
}
// Routes between close nodes whose ports face each other (#1062): the try-it examples with the organic strategy and a triangle; the
// routes (a straight segment or a Z, no loop) must be the same natively and in WASM.
for (const name of ['triangle', 'network', 'lines', 'services', 'loops']) {
  requests.push([`import ${name} (organic), facing ports`, {op: 'import', graph: graph(`examples/fixtures/loops/${name}-organic.json`), limit: 200}]);
}
// Ports and tracks (#1072, `orderPortsByApproach`, `spreadPorts`, `alignPorts`, `separateTracks`): the four passes on the benchmark
// inputs; the routes and the resolved ports must be the same natively and in WASM.
for (const name of ['bpmn-pools', 'workflow-dag']) {
  requests.push([`import ${name}, ports and tracks`, {op: 'import', graph: graph(`benchmarks/inputs/${name}.json`), limit: 100,
    options: {orderPortsByApproach: true, spreadPorts: true, alignPorts: true, separateTracks: true}}]);
}
// `alignPorts` is on by default since 0.21 (#1160; every import above runs it); with it off the drawing before it must be the same
// natively and in WASM too.
requests.push(['import bpmn-pools, align ports off', {op: 'import', graph: graph('benchmarks/inputs/bpmn-pools.json'), limit: 100,
  options: {alignPorts: false}}]);
// `spreadPorts` and `keepPortsOffCorners` are on by default since 0.21 (#1160); with both off the drawing must be the same natively and in WASM too.
requests.push(['import bpmn-pools, spread ports and corners off', {op: 'import', graph: graph('benchmarks/inputs/bpmn-pools.json'), limit: 100,
  options: {spreadPorts: false, keepPortsOffCorners: false}}]);
// Side nodes in the first rank of a container across the flow (#1099, `sideNodesByPeers`): the demo's object, whose groups are all
// vertical inside a horizontal root, and a benchmark input; the drawing must be the same natively and in WASM.
requests.push(['import object, side nodes by peers', {op: 'import', graph: graph('apps/demo/data/arqlet-object.json'), limit: 100,
  options: {sideNodesByPeers: true}}]);
requests.push(['import bpmn-pools, side nodes by peers', {op: 'import', graph: graph('benchmarks/inputs/bpmn-pools.json'), limit: 100,
  options: {sideNodesByPeers: true}}]);
// Frame ports (#1099, `orderFramePorts` and `alignFramePorts`): the object and a benchmark input; the same natively and in WASM.
requests.push(['import object, frame ports', {op: 'import', graph: graph('apps/demo/data/arqlet-object.json'), limit: 100,
  options: {orderFramePorts: true, alignFramePorts: true}}]);
requests.push(['import bpmn-pools, frame ports', {op: 'import', graph: graph('benchmarks/inputs/bpmn-pools.json'), limit: 100,
  options: {orderFramePorts: true, alignFramePorts: true}}]);
// Fixed port order (#1136, `orderByFixedPorts`): a column of sources feeds the declared ports of a box (and of an open container) in another
// order than their ids, on the west side, and a column of targets leaves the east ports; the drawing must be the same natively and in WASM.
for (const [side, container] of [['left', false], ['left', true], ['right', false]]) {
  const nodes = [{id: 'box', kind: container ? 'c' : 'n', label: 'box', parentId: null}];
  if (container) nodes.push({id: 'inner', kind: 'n', label: 'inner', parentId: 'box'});
  const edges = [], ports = [], edgePorts = [];
  for (let g = 0; g < 12; g++) {
    const id = `n${String(g).padStart(2, '0')}`, slot = (g * 7 + 3) % 12;
    nodes.push({id, kind: 'n', label: id, parentId: null});
    edges.push({id: `e${g}`, kind: 'k', source: side === 'left' ? id : 'box', target: side === 'left' ? 'box' : id});
    ports.push({id: `p${g}`, nodeId: 'box', side, offset: (slot + 1) / 13});
    edgePorts.push(side === 'left' ? {edgeId: `e${g}`, targetPort: `p${g}`} : {edgeId: `e${g}`, sourcePort: `p${g}`});
  }
  requests.push([`import fixed ports ${side}${container ? ', container' : ''}`, {op: 'import', limit: 100,
    graph: {nodes, edges, ports, edgePorts, defaultDirection: 'lr'}, options: {orderByFixedPorts: true}}]);
}
// Ports off the corners (#1094, `keepPortsOffCorners`): with the port and track passes, on the benchmark inputs; the routes and the
// resolved ports must be the same natively and in WASM.
for (const name of ['network-vlan', 'org-chart']) {
  requests.push([`import ${name}, ports off the corners`, {op: 'import', graph: graph(`benchmarks/inputs/${name}.json`), limit: 100,
    options: {keepPortsOffCorners: true, spreadPorts: true, alignPorts: true}}]);
}
// Swimlanes (#1115, `swimlanes`): the lanes of the pools of a benchmark input as stripes over one rank grid, and the scene read from it
// (the bands of the lanes); the drawing and the bands must be the same natively and in WASM.
requests.push(['import bpmn-pools, swimlanes', {op: 'import', graph: graph('benchmarks/inputs/bpmn-pools.json'), limit: 100,
  options: {swimlanes: {containers: ['lane:sales', 'lane:fulfilment']}}}]);
requests.push(['import bpmn-pools, swimlanes in another order', {op: 'import', graph: graph('benchmarks/inputs/bpmn-pools.json'), limit: 100,
  options: {swimlanes: {containers: ['lane:sales', 'lane:fulfilment'], order: {'pool:shop': ['lane:fulfilment', 'lane:sales']}}}}]);
// Statecharts (#1007): an order lifecycle with regions in a nested state, pseudostates (circle and polygon shapes), rows, transition labels,
// `layerHints` with a cycle and `markBackEdges`; the drawing, the marked back edges and the labels must be the same natively and in WASM.
{
  const sm = graph('packages/viewer/fixtures/state-machine.graph.json');
  requests.push(['import state machine (regions, pseudostates, labels)', {op: 'import', graph: sm.graph, limit: 200, options: graph('packages/viewer/fixtures/state-machine.options.json')}]);
}
// Collapsing a lane (#1115): a toggle of a lane collapses it to one aggregate node of its stripe, a second one and a toggle of
// the box open it; two lanes at once, the scene read from the collapsed view, and a refinement must be the same natively and in WASM.
{
  const swim = {swimlanes: {containers: ['lane:sales', 'lane:fulfilment']}};
  const open = {op: 'import', graph: graph('benchmarks/inputs/bpmn-pools.json'), limit: 100, options: swim};
  const run = (request) => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString()).snapshot;
  const at = (snapshot, extra) => ({snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, ...extra});
  const base = run(open);
  const sales = run({op: 'toggle', ...at(base, {nodeId: 'lane:sales'})});
  requests.push(['toggle a lane, swimlanes', {op: 'toggle', ...at(base, {nodeId: 'lane:sales'})}]);
  requests.push(['scene of a collapsed lane', {op: 'scene', snapshot: sales}]);
  requests.push(['toggle the box of a lane', {op: 'toggle', ...at(base, {nodeId: 'membership:swimlanes/lane:sales'})}]);
  requests.push(['open a collapsed lane', {op: 'toggle', ...at(sales, {nodeId: 'lane:sales'})}]);
  const both = run({op: 'toggle', ...at(sales, {nodeId: 'lane:fulfilment'})});
  requests.push(['toggle a second lane', {op: 'toggle', ...at(sales, {nodeId: 'lane:fulfilment'})}]);
  requests.push(['scene of two collapsed lanes', {op: 'scene', snapshot: both}]);
  requests.push(['refine with a collapsed lane', {op: 'refine', ...at(sales, {})}]);
}
// Nets (#770, `trunks`): the edges of one source port drawn as a trunk with branches; the drawing, and the scene's nets read from
// it (trunk, branches, junctions, the branches of each edge), must be the same natively and in WASM.
for (const [name, file, limit] of [['small', 'examples/fixtures/small.json', 100], ['workflow-dag', 'benchmarks/datasets/workflow-dag.json', 100], ['network-vlan', 'benchmarks/datasets/network-vlan.json', 100]]) {
  const request = {op: 'import', graph: graph(file), limit, options: {trunks: 'sourcePort'}};
  requests.push([`import ${name}, nets`, request]);
  const netted = JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push([`scene of ${name}, nets`, {op: 'scene', snapshot: netted}]);
}
// Partial edge bundling (#1018, `trunks: "ports"`): nets at the source and the target port, the edges of a net sharing their line
// past the trunk while their routes run side by side; the drawing and the scene's nets (with fan-in nets) must be the same.
for (const [name, file, limit] of [['small', 'examples/fixtures/small.json', 100], ['workflow-dag', 'benchmarks/datasets/workflow-dag.json', 100], ['network-vlan', 'benchmarks/datasets/network-vlan.json', 100]]) {
  const request = {op: 'import', graph: graph(file), limit, options: {trunks: 'ports'}};
  requests.push([`import ${name}, port bundles`, request]);
  const bundled = JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push([`scene of ${name}, port bundles`, {op: 'scene', snapshot: bundled}]);
}
// Junction detours (#1137, `trunks: "ports"`): a block diagram of declared ports in an expanded container, where nets used to leave
// a junction away from their target; the drawing and the scene (with its `junctionDetours` count) must be the same natively and in WASM.
{
  const edges = [['e0', 10, 7], ['e1', 11, 2], ['e2', 3, 6], ['e3', 11, 7], ['e5', 8, 13], ['e6', 11, 2], ['e7', 2, 10], ['e8', 11, 1],
    ['e9', 11, 3], ['e10', 5, 11], ['e11', 11, 7], ['e12', 3, 5], ['e13', 11, 4], ['e14', 5, 11], ['e15', 10, 9], ['e16', 6, 13],
    ['e17', 2, 8], ['e18', 7, 2], ['e19', 10, 13], ['e20', 10, 8], ['e21', 8, 7], ['e22', 6, 4], ['e23', 13, 0]];
  const ids = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 13];
  const diagram = {
    defaultDirection: 'lr',
    nodes: [{id: 'box', kind: 'group', label: 'box', parentId: null}, ...ids.map(i => ({id: `n${i}`, kind: 'block', label: `n${i}`, parentId: 'box'}))],
    edges: edges.map(([id, s, t]) => ({id, kind: 'signal', source: `n${s}`, target: `n${t}`})),
    ports: ids.flatMap(i => [{id: `n${i}.o`, nodeId: `n${i}`, side: 'right', offset: 0.5}, {id: `n${i}.i`, nodeId: `n${i}`, side: 'left', offset: 0.5}]),
    edgePorts: edges.map(([id, s, t]) => ({edgeId: id, sourcePort: `n${s}.o`, targetPort: `n${t}.i`})),
  };
  const request = {op: 'import', graph: diagram, limit: 100, options: {trunks: 'ports'}};
  requests.push(['import junction detours', request]);
  const drawn = JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['scene of junction detours', {op: 'scene', snapshot: drawn}]);
}
// Node shapes (#771): triangles of every apex, a polygon and a circle with ports on their outlines (explicit and automatic),
// and the routes that end there, drawn and read as a scene, must be the same natively and in WASM (the outlines use portable math).
for (const [apex, direction, routing] of [['right', 'lr', 'orthogonal'], ['up', 'tb', 'orthogonal'], ['left', 'tb', 'straight'], ['down', 'lr', 'straight']]) {
  const block = (id, extra = {}) => ({id, kind: 'block', label: id, parentId: null, ...extra});
  const shapes = {
    nodes: [block('in'), block('gain', {shape: 'triangle', apex}), block('sum', {shape: 'circle'}),
      block('poly', {shape: 'polygon', points: [[0, 0], [0.7, 0], [1, 0.5], [0.7, 1], [0, 1], [0.2, 0.5]]}), block('out')],
    edges: [['e1', 'in', 'gain'], ['e2', 'gain', 'sum'], ['e3', 'sum', 'poly'], ['e4', 'poly', 'out'], ['e5', 'out', 'sum'], ['e6', 'in', 'sum'], ['e7', 'gain', 'poly']]
      .map(([id, source, target]) => ({id, kind: 'signal', source, target})),
    ports: [{id: 'gain.in', nodeId: 'gain', side: 'left', offset: 0.3}, {id: 'poly.up', nodeId: 'poly', side: 'top', offset: 0.5}],
    edgePorts: [{edgeId: 'e1', sourcePort: null, targetPort: 'gain.in'}, {edgeId: 'e7', sourcePort: null, targetPort: 'poly.up'}],
    defaultDirection: direction, defaultRouting: routing,
  };
  requests.push([`import node shapes, apex ${apex} ${direction} ${routing}`, {op: 'import', graph: shapes, limit: 100}]);
}
// Layer hints (#773, `layerHints`): nodes in the first or last layer of their container, in every direction, with a cycle, a
// back edge into a first node and one out of a last node; the ranks of the plan must be the same natively and in WASM.
{
  const leaf = (id, parentId) => ({id, kind: 'symbol', label: id, parentId});
  const link = (id, source, target) => ({id, kind: 'flow', source, target});
  const hinted = direction => ({
    defaultDirection: direction,
    nodes: [{...leaf('m', null)}, ...['in1', 'in2', 'a', 'b', 'c', 'o1', 'o2'].map(id => leaf(id, 'm'))],
    edges: [link('e1', 'in1', 'a'), link('e2', 'in2', 'a'), link('e3', 'a', 'b'), link('e4', 'a', 'b'), link('e5', 'b', 'c'),
      link('e6', 'c', 'a'), link('e7', 'c', 'o1'), link('e8', 'b', 'o2'), link('e9', 'c', 'in1'), link('e10', 'o1', 'a'), link('e11', 'b', 'b')],
  });
  const layerHints = {in1: 'first', in2: 'first', o1: 'last', o2: 'last'};
  for (const direction of ['tb', 'lr', 'bt', 'rl']) {
    requests.push([`import layerHints ${direction}`, {op: 'import', graph: hinted(direction), limit: 100, options: {layerHints}}]);
  }
  const laid = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: hinted('tb'), limit: 100, options: {layerHints}}), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['refine layerHints', {op: 'refine', snapshot: laid, expectedRevision: laid.revision, expectedLayoutVersion: laid.layoutVersion, threads: 1}]);
  requests.push(['patch layerHints', {op: 'patch', snapshot: laid, expectedRevision: laid.revision, expectedLayoutVersion: laid.layoutVersion,
    patch: {nodes: [leaf('extra', 'm')], edges: [link('e12', 'b', 'extra')]}}]);
  requests.push(['configure layerHints refused', {op: 'configure', snapshot: laid, expectedRevision: laid.revision, expectedLayoutVersion: laid.layoutVersion, options: {layerHints: {m: 'first'}}}]);
}
// Call graphs (#1003, provisional): `markBackEdges` marks the routes that run against the flow (a recursion, a cycle's back edge,
// a self-call) in the scene; the same synthetic call graph left to right and top to bottom, with parallel calls and counts.
{
  const names = ['main', 'parse', 'lex', 'expr', 'term', 'factor', 'eval', 'lookup', 'report', 'fmt'];
  const calls = [['main', 'parse', 1], ['main', 'eval', 1], ['main', 'report', 1], ['parse', 'lex', 40], ['parse', 'expr', 12], ['parse', 'parse', 3],
    ['expr', 'term', 30], ['term', 'factor', 55], ['factor', 'expr', 9], ['eval', 'lookup', 70], ['eval', 'lookup', 5], ['eval', 'eval', 8],
    ['eval', 'fmt', 2], ['report', 'fmt', 14], ['lex', 'fmt', 1], ['report', 'main', 1]];
  const callGraph = defaultDirection => ({defaultDirection, nodes: names.map(id => ({id, kind: 'function', label: id})),
    edges: calls.map(([source, target, weight], i) => ({id: `c${i}`, kind: 'calls', source, target, weight}))});
  for (const direction of ['lr', 'tb']) {
    requests.push([`import markBackEdges ${direction}`, {op: 'import', graph: callGraph(direction), limit: 100, options: {markBackEdges: true}}]);
  }
  const marked = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: callGraph('lr'), limit: 100, options: {markBackEdges: true}}), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['scene markBackEdges', {op: 'scene', snapshot: marked}]);
}
// One label per bundle of parallel edges, and labels switched on without moving the drawing (#1040, provisional): parallel edges
// of two kinds, the opposite direction, a cycle and self-loops.
{
  const edge = (id, source, target, kind = 'calls') => ({id, kind, source, target});
  const bundled = {nodes: ['a', 'b', 'c', 'd'].map(id => ({id, kind: 'k', label: id})),
    edges: [edge('ab1', 'a', 'b'), edge('ab2', 'a', 'b'), edge('ab3', 'a', 'b'), edge('abx', 'a', 'b', 'reads'), edge('ba', 'b', 'a'),
      edge('bc', 'b', 'c'), edge('ca', 'c', 'a'), edge('d1', 'd', 'd'), edge('d2', 'd', 'd')]};
  const specs = Object.fromEntries(bundled.edges.map(e => [e.id, {text: e.id, width: 30, height: 14}]));
  const plain = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: bundled, limit: 100}), maxBuffer: 1 << 30}).toString()).snapshot;
  const on = rest => ({snapshot: plain, expectedRevision: plain.revision, expectedLayoutVersion: plain.layoutVersion, ...rest});
  requests.push(['import bundleLabels', {op: 'import', graph: bundled, limit: 100, options: {edgeLabels: specs, bundleLabels: true}}],
    ['configure labels keepBoxes', {op: 'configure', ...on({options: {keepBoxes: true, edgeLabels: specs, bundleLabels: true}})}],
    ['configure keepBoxes refused', {op: 'configure', ...on({options: {keepBoxes: true, direction: 'right'}})}]);
  // The host says it will write (#528, provisional): the option travels with the snapshot, and an add on it answers as on the default one.
  const expecting = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: bundled, limit: 100, options: {expectWrites: true}}), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['import expectWrites', {op: 'import', graph: bundled, limit: 100, options: {expectWrites: true}}],
    ['add after import expectWrites', {op: 'add', snapshot: expecting, expectedRevision: expecting.revision, sourceId: 'a', label: 'w'}]);
}
// Labels at the ends of an edge (#1151, provisional): a small class diagram with a role and a multiplicity at both ends of every
// association, two parallel associations and a self-loop; at one and four threads.
{
  const edge = (id, source, target) => ({id, kind: 'association', source, target});
  const diagram = {nodes: ['Customer', 'Order', 'Item', 'Address'].map(id => ({id, kind: 'class', label: id})),
    edges: [edge('places', 'Customer', 'Order'), edge('lines', 'Order', 'Item'), edge('gift', 'Order', 'Item'), edge('home', 'Customer', 'Address'),
      edge('work', 'Customer', 'Address'), edge('parent', 'Item', 'Item')]};
  const spec = text => ({text, width: 8 * Math.max(...text.split('\n').map(l => l.length)), height: 14 * text.split('\n').length});
  const ends = Object.fromEntries(diagram.edges.map(e => [e.id, {source: spec(`${e.id}\n1`), target: spec(`${e.target.toLowerCase()}\n0..*`)}]));
  for (const threads of [1, 4]) requests.push([`import edgeEndLabels t${threads}`, {op: 'import', graph: diagram, limit: 100, options: {edgeEndLabels: ends, threads}}]);
  const labelled = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: diagram, limit: 100, options: {edgeEndLabels: ends}}), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['scene edgeEndLabels', {op: 'scene', snapshot: labelled}]);
}
// The root strategy switch of a layered snapshot to `octilinear` with the aspect option (#717), and a stale switch refused.
{
  const layered = {...componentsGraph(9, 4), defaultStrategy: 'none'};
  const laid = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: layered, limit: 100, options: {octilinearAspect: 16 / 9}}), maxBuffer: 1 << 30}).toString()).snapshot;
  requests.push(['strategy switch to octilinear, aspect option', {op: 'strategy', snapshot: laid, expectedRevision: laid.revision, expectedLayoutVersion: laid.layoutVersion, strategy: 'octilinear'}]);
  requests.push(['strategy switch stale refused', {op: 'strategy', snapshot: laid, expectedRevision: laid.revision + 1, expectedLayoutVersion: laid.layoutVersion, strategy: 'octilinear'}]);
}
// The operation `query` (ADR 0021, M5b) on a snapshot and its content, without a session: the rows must be the same
// natively and in WASM. (Without the cargo feature both engines answer the same refusal, which also compares equal.)
const imported = JSON.parse(execFileSync(native, {
  input: JSON.stringify({op: 'import', graph: graph('benchmarks/datasets/organic-100.json'), limit: 200}),
  maxBuffer: 1 << 30,
}).toString());
const content = {nodes: Object.fromEntries(graph('benchmarks/datasets/organic-100.json').nodes.slice(0, 40).map((n, i) => [n.id, {rank: i, tag: i % 3 === 0 ? 'x' : 'y'}]))};
for (const [name, query] of [
  ['query nodes by kind', 'MATCH (n) RETURN n.kind, count(*) ORDER BY n.kind'],
  ['query content filter', "MATCH (n) WHERE n.tag = 'x' RETURN n.id, n.rank ORDER BY n.rank SKIP 2 LIMIT 5"],
  ['query two hops', 'MATCH (a)-[r1]->(b)-[r2]->(c) RETURN a.id, c.id ORDER BY a.id, c.id LIMIT 20'],
  ['query paths with a view', 'MATCH (a)-[*1..2]->(b) RETURN DISTINCT b.id ORDER BY b.id LIMIT 10'],
  // Case mapping, whitespace and the text of floats come from the Rust library: the same natively and in WASM.
  ['query text functions', "UNWIND ['straße', 'İSTANBUL', 'ﬁn ΟΔΟΣ', '\\u00a0 é \\u3000'] AS s RETURN toUpper(s), toLower(s), trim(s), size(s), reverse(s), split(s, ' ')"],
  ['query float text', 'UNWIND [0.1 + 0.2, 1.0 / 3, -0.0, 1234567.125, 0.001] AS f RETURN toString(f)'],
  ['query union', 'MATCH (n) RETURN labels(n) AS v UNION MATCH ()-[r]->() RETURN type(r) AS v'],
  ['query maps and lists', 'MATCH (n) WITH n.kind AS k, collect(n.id) AS ids RETURN {kind: k, some: ids[..3], odd: [i IN ids WHERE size(i) % 2 = 1 | toUpper(i)][-2..]} AS m ORDER BY m'],
]) {
  requests.push([name, {op: 'query', query, snapshot: imported.snapshot, content, view: name.includes('view')}]);
}
// `format: "mermaid"` (#1185): the text is part of the answer, whole and cut.
for (const [name, limits] of [['query as mermaid', {}], ['query as mermaid, cut', {maxNodes: 3, maxChars: 260}]]) {
  requests.push([name, {op: 'query', query: 'MATCH p = (a)-[*1..2]->(b) RETURN p ORDER BY a.id, b.id LIMIT 20', format: 'mermaid',
    ...limits, snapshot: imported.snapshot, content}]);
}
// The demand protocol (#278): a query on content with marks of what is loaded answers a demand (a column by kinds and by ids,
// rows for a computed key, a refusal by size) or, with the marks complete, the rows; the same natively and in WASM.
{
  const nodes = graph('benchmarks/datasets/organic-100.json').nodes;
  const loaded = {columns: [{on: 'nodes', key: 'rank'}], rows: {nodes: [nodes[0].id], edges: []}};
  const partial = {nodes: content.nodes, loaded};
  for (const [name, {content: stateless, ...limits}, query] of [
    ['demand by ids', {content: {loaded: {}}}, "MATCH (n) WHERE n.tag = 'x' RETURN n.id"],
    ['demand by kinds', {content: {loaded: {}}, maxDemandIds: 3}, "MATCH (n) WHERE n.tag = 'x' RETURN n.id"],
    ['demand refused by size', {content: {loaded: {}}, maxDemand: 10}, "MATCH (n) WHERE n.tag = 'x' RETURN n.id"],
    ['demand rows for a computed key', {content: partial}, 'MATCH (n) WHERE n.rank < 5 RETURN n.id, n[n.kind] AS v ORDER BY n.id'],
    ['demand answered when loaded', {content: partial}, 'MATCH (n) WHERE n.rank < 5 RETURN n.id, n.rank ORDER BY n.id'],
  ]) {
    requests.push([`query ${name}`, {op: 'query', query, snapshot: imported.snapshot, content: stateless, ...limits}]);
  }
}
// The operation `diff` (#277) on a snapshot, without a session: a revision of organic-100 with a node renamed, one removed
// (with its edges) and one added, as the patch alone and applied (the patch path and its layout must agree natively and in
// WASM).
{
  const base = graph('benchmarks/datasets/organic-100.json');
  const dropped = base.nodes.find(n => !base.nodes.some(m => m.parentId === n.id) && n !== base.nodes[0] && n !== base.nodes[1]).id;
  const revised = {...base,
    nodes: [...base.nodes.filter(n => n.id !== dropped).map((n, i) => (i === 3 ? {...n, label: `${n.label} (renamed)`} : n)), {id: 'revision-added', kind: base.nodes[0].kind, label: 'added', parentId: null}],
    edges: [...base.edges.filter(e => e.source !== dropped && e.target !== dropped), {id: 'revision-edge', kind: 'added', source: 'revision-added', target: base.nodes[0].id}]};
  requests.push(['diff of a revision', {op: 'diff', snapshot: imported.snapshot, graph: revised}]);
  requests.push(['diff of a revision, applied', {op: 'diff', snapshot: imported.snapshot, graph: revised, apply: true}]);
}
// In-place changes (#292): a relabel, a move of a container with its subtree, new ends of an edge (with a self-loop), a change
// next to a removal and an addition, and the refusals, on a snapshot of the hierarchical cloud-architecture graph: the same answers natively and in WASM.
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const cloud = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: base, limit: 200}), maxBuffer: 1 << 30}).toString()).snapshot;
  const container = base.nodes.find(n => base.nodes.some(m => m.parentId === n.id));
  const parentOf = id => base.nodes.find(n => n.id === id)?.parentId ?? null;
  const under = new Set();
  for (const n of base.nodes) { for (let at = n.id; at; at = parentOf(at)) { if (at === container.id) under.add(n.id); } }
  const target = base.nodes.find(n => !under.has(n.id) && n.id !== container.parentId);
  const leaf = base.nodes.find(n => !under.has(n.id) && !base.nodes.some(m => m.parentId === n.id) && n !== target);
  const [e0, e1] = base.edges.filter(e => e.target);
  const patches = [
    ['change, relabel', {changeNodes: [{id: leaf.id, label: 'renamed', kind: 'other'}]}],
    ['change, move a container', {changeNodes: [{id: container.id, parentId: target.id}]}],
    ['change, move to the top', {changeNodes: [{id: leaf.id, parentId: null}]}],
    ['change, edge ends', {changeEdges: [{id: e0.id, target: e0.source}, {id: e1.id, weight: 3, kind: 'moved'}]}],
    ['change with removal and addition', {changeNodes: [{id: leaf.id, parentId: target.id}], removeEdges: [e1.id],
      nodes: [{id: 'change-added', kind: leaf.kind, label: 'added', parentId: target.id}]}],
    ['change, cycle refused', {changeNodes: [{id: container.id, parentId: container.id}]}],
    ['change, unknown id refused', {changeNodes: [{id: 'no-such-node', label: 'x'}]}],
  ];
  for (const [name, patch] of patches) {
    requests.push([name, {op: 'patch', snapshot: cloud, expectedRevision: cloud.revision, expectedLayoutVersion: cloud.layoutVersion, patch}]);
  }
}
// The compact bookmark (#151): the same text from a view, and the same reading of it, natively and in WASM.
const abstract = JSON.parse(execFileSync(native, {
  input: JSON.stringify({op: 'import', graph: graph('benchmarks/datasets/organic-100.json'), limit: 200, options: {communities: 8}}),
  maxBuffer: 1 << 30,
}).toString()).snapshot;
const marked = {op: 'compactBookmark', snapshot: abstract, selection: {nodeId: abstract.graph.nodes[0].id}};
const bookmarked = JSON.parse(execFileSync(native, {input: JSON.stringify(marked), maxBuffer: 1 << 30}).toString());
if (!bookmarked.ok) { console.error(`compactBookmark: ${bookmarked.error}`); process.exit(1); }
requests.push(['compactBookmark', marked], ['readBookmark', {op: 'readBookmark', snapshot: abstract, text: bookmarked.text}]);
// Hiding that drops the nodes it left without an edge (#709, provisional `dropOrphans`), by edge kind and by node, with and
// without compacting, and a value that is not a boolean refused; natively and in WASM the same.
{
  const node = (id, kind) => ({id, kind, label: id});
  const edge = (id, kind, source, target) => ({id, kind, source, target});
  const people = {nodes: [node('p0', 'P'), node('p1', 'P'), node('p2', 'P'), node('p3', 'P'), node('a0', 'A'), node('a1', 'A')],
    edges: [edge('adv', 'advisor', 'p0', 'p1'), edge('w0', 'award', 'p0', 'a0'), edge('w1', 'award', 'p1', 'a0'), edge('w2', 'award', 'p2', 'a1')]};
  const opened = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: people, limit: 100}), maxBuffer: 1 << 30}).toString()).snapshot;
  const hide = h => ({op: 'filter', snapshot: opened, expectedRevision: opened.revision, expectedLayoutVersion: opened.layoutVersion, hide: h});
  requests.push(['filter drop orphans by edge kind', hide({edgeKinds: ['award'], dropOrphans: true})],
    ['filter drop orphans by edge kind, compact', hide({edgeKinds: ['award'], dropOrphans: true, compact: true})],
    ['filter drop orphans by node', hide({nodes: ['a0'], dropOrphans: true})],
    ['filter edge kind without drop orphans', hide({edgeKinds: ['award']})],
    ['filter drop orphans refused value', hide({edgeKinds: ['award'], dropOrphans: 'yes'})],
    // #1039: a key of `hide` the filter does not know is refused, naming it (the same bytes natively and in WASM).
    ['filter refuses an unknown key of hide', hide({edgeKinds: ['award'], where: {since: 1930}})],
    ['import refuses an unknown key of options.hidden', {op: 'import', graph: people, limit: 100, options: {hidden: {edgeKinds: [], where: {since: 1930}}}}]);
}
// Overlays that add an aspect without moving the rest (#708, provisional): `overlayAdd` after a compacting filter (nodes, edges, an
// edge kind alone), hiding again (the drawing before the add), `closeGaps` on a named gap, and the refusals (an unknown kind named,
// a stale request, a node that joins a box on screen); natively and in WASM the same.
{
  const node = (id, kind, parentId) => ({id, kind, label: id, ...(parentId ? {parentId} : {})});
  const edge = (id, kind, source, target) => ({id, kind, source, target});
  const run = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const view = {nodes: [node('p0', 'person'), node('p1', 'person'), node('p2', 'person'), node('p3', 'person'), node('i0', 'institution'), node('i1', 'institution'), node('r0', 'room', 'i0')],
    edges: [edge('k0', 'knows', 'p0', 'p1'), edge('k1', 'knows', 'p1', 'p2'), edge('k2', 'knows', 'p2', 'p3'), edge('k3', 'knows', 'p0', 'p0'),
      edge('w0', 'worksAt', 'p0', 'i0'), edge('w1', 'worksAt', 'p1', 'i0'), edge('w2', 'worksAt', 'p2', 'i1'), edge('w3', 'worksAt', 'p1', 'i1')]};
  const full = run({op: 'import', graph: view, limit: 100}).snapshot;
  const at = (snapshot, op, key, names) => ({op, snapshot, [key]: names, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
  const aspect = {edgeKinds: ['worksAt'], nodeKinds: ['institution']};
  const hidden = run(at(full, 'filter', 'hide', {...aspect, compact: true})).snapshot;
  const added = run(at(hidden, 'overlayAdd', 'show', aspect));
  requests.push(['overlayAdd after a compacting filter', at(hidden, 'overlayAdd', 'show', aspect)],
    ['overlayAdd unknown kind refused', at(hidden, 'overlayAdd', 'show', {nodeKinds: ['planet']})],
    ['overlayAdd stale refused', {...at(hidden, 'overlayAdd', 'show', aspect), expectedLayoutVersion: hidden.layoutVersion + 3}],
    ['overlayAdd names nothing refused', at(hidden, 'overlayAdd', 'show', {})]);
  if (added.ok) requests.push(['overlay hide again', at(added.snapshot, 'filter', 'hide', {...aspect, compact: true})]);
  const chain = {nodes: ['a', 'x', 'b', 'c'].map(id => node(id, id === 'x' ? 'tmp' : 'step')),
    edges: [edge('ab', 'next', 'a', 'x'), edge('xb', 'next', 'x', 'b'), edge('bc', 'next', 'b', 'c')]};
  const chained = run({op: 'import', graph: chain, limit: 100}).snapshot;
  const kept = run(at(chained, 'filter', 'hide', {nodes: ['x']})).snapshot;
  requests.push(['closeGaps a named gap', at(kept, 'closeGaps', 'gaps', {nodes: ['x']})],
    ['closeGaps not hidden refused', at(kept, 'closeGaps', 'gaps', {nodes: ['a']})],
    ['closeGaps edge kinds refused', at(kept, 'closeGaps', 'gaps', {edgeKinds: ['next']})]);
}
// Rows of a node the view does not show (#926, #927, provisional): accepted when the node is cut by the limit, hidden by a closed
// container or filtered; refused by name, per reason, when the graph lacks the id; natively and in WASM the same.
{
  const node = (id, parentId) => ({id, kind: 'k', label: id, ...(parentId ? {parentId} : {})});
  const edge = (id, source, target) => ({id, kind: 'calls', source, target});
  const files = {nodes: [node('p'), node('p/a', 'p'), node('p/b', 'p'), node('q'), node('q/a', 'q'), node('q/b', 'q')],
    edges: [edge('c0', 'p/a', 'q/a'), edge('c1', 'q/b', 'p/b')]};
  const row = id => [{id, label: id, width: 80, height: 20}];
  const nodeRows = {'p/a': row('r1'), 'q/b': row('r2')};
  const opened = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: files, limit: 100, options: {nodeRows}}), maxBuffer: 1 << 30}).toString()).snapshot;
  const on = rest => ({snapshot: opened, expectedRevision: opened.revision, expectedLayoutVersion: opened.layoutVersion, ...rest});
  requests.push(['rows cut by the limit', {op: 'import', graph: files, limit: 4, options: {nodeRows}}],
    ['rows of a closed container', {op: 'toggle', ...on({nodeId: 'p'})}],
    ['rows with every container collapsed', {op: 'toggle', ...on({containers: 'all', to: 'collapsed'})}],
    ['rows of a filtered node', {op: 'filter', ...on({hide: {nodes: ['p/a'], compact: true}})}],
    ['rows of an unknown node refused per reason', {op: 'import', graph: files, limit: 100, options: {nodeRows: {...nodeRows, n1: row('r'), n2: row('r'), n3: row('r'), n4: row('r')}}}],
    ['pin on an unknown node refused', {op: 'configure', ...on({options: {pins: {nope: {x: 1, y: 1}}}})}]);
}
// Orientation of blocks (#967, provisional): a mirrored block in a chain, a rotated block with ports on all sides and a refusal
// by name; natively and in WASM the same.
{
  const node = id => ({id, kind: 'block', label: id});
  const port = (id, nodeId, side) => ({id, nodeId, side, offset: 0.5});
  const chain = {nodes: [node('a'), node('b'), node('c')],
    edges: [{id: 'ab', kind: 'wire', source: 'a', target: 'b'}, {id: 'bc', kind: 'wire', source: 'b', target: 'c'}],
    ports: [port('a.out', 'a', 'right'), port('b.in', 'b', 'left'), port('b.out', 'b', 'right'), port('b.top', 'b', 'top'), port('c.in', 'c', 'left')],
    edgePorts: [{edgeId: 'ab', sourcePort: 'a.out', targetPort: 'b.in'}, {edgeId: 'bc', sourcePort: 'b.out', targetPort: 'c.in'}]};
  const shown = {appearance: {showPorts: true, declaredPorts: true}};
  requests.push(['orientation mirrored block', {op: 'import', graph: chain, limit: 100, options: {...shown, nodeOrientation: {b: {mirror: true}}}}],
    ['orientation rotated block', {op: 'import', graph: chain, limit: 100, options: {...shown, nodeOrientation: {b: {rotate: 90}}}}],
    ['orientation refused by name', {op: 'import', graph: chain, limit: 100, options: {nodeOrientation: {nope: {rotate: 45}}}}],
    ['orientation with back edges for trailing ports', {op: 'import', graph: chain, limit: 100, options: {...shown, orientationBackEdges: true, nodeOrientation: {b: {mirror: true}}}}],
    ['orientation in a right-to-left flow', {op: 'import', graph: chain, limit: 100, options: {...shown, direction: 'rl', orientationBackEdges: true, nodeOrientation: {b: {mirror: true}}}}]);
  const grouped = {...chain, nodes: [...chain.nodes.map(n => ({...n, parentId: 'g'})), node('g')]};
  const run = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const opened = run({op: 'import', graph: grouped, limit: 100, options: {...shown, nodeOrientation: {b: {mirror: true}}}}).snapshot;
  const on = rest => ({snapshot: opened, expectedRevision: opened.revision, expectedLayoutVersion: opened.layoutVersion, ...rest});
  requests.push(['orientation after a toggle', {op: 'toggle', ...on({nodeId: 'g'})}],
    ['orientation configure turns another block', {op: 'configure', ...on({options: {nodeOrientation: {c: {rotate: 90}}}})}],
    ['orientation patch makes the block a container', {op: 'patch', ...on({patch: {nodes: [{id: 'k', kind: 'block', label: 'k', parentId: 'b'}]}})}],
    ['orientation shape change to a circle', {op: 'shape', ...on({nodeId: 'b', shape: 'circle'})}]);
}
// Names outside the box (#1138, provisional): blocks with a name below the box, one on the side a rotation gives, a refusal by
// name (a declared port on the name's side), and names of nodes a toggle shows later; natively and in WASM the same.
{
  const node = (id, parentId) => ({id, kind: 'block', label: id, ...(parentId ? {parentId} : {})});
  const port = (id, nodeId, side) => ({id, nodeId, side, offset: 0.5});
  const graph = {nodes: [node('g'), node('a', 'g'), node('b', 'g'), node('c', 'g'), node('d')],
    edges: [{id: 'ab', kind: 'wire', source: 'a', target: 'b'}, {id: 'ac', kind: 'wire', source: 'a', target: 'c'}, {id: 'bc', kind: 'wire', source: 'b', target: 'c'}, {id: 'cd', kind: 'wire', source: 'c', target: 'd'}],
    ports: ['a', 'b', 'c', 'd'].flatMap(id => [port(`${id}.in`, id, 'left'), port(`${id}.out`, id, 'right')]),
    edgePorts: [['ab', 'a', 'b'], ['ac', 'a', 'c'], ['bc', 'b', 'c'], ['cd', 'c', 'd']].map(([edgeId, s, t]) => ({edgeId, sourcePort: `${s}.out`, targetPort: `${t}.in`}))};
  const name = (text, width, placement) => ({text, width, height: 16, ...(placement ? {placement} : {})});
  const options = {nodeSizes: {a: {width: 80, height: 50}, b: {width: 80, height: 50}, c: {width: 80, height: 50}, d: {width: 80, height: 50}},
    nodeNames: {a: name('Gain', 40), b: name('Integrator long name', 120), c: name('Sum', 30), d: name('Out', 24)},
    appearance: {showPorts: true, declaredPorts: true}};
  const run = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const opened = run({op: 'import', graph, limit: 100, options}).snapshot;
  const on = rest => ({snapshot: opened, expectedRevision: opened.revision, expectedLayoutVersion: opened.layoutVersion, ...rest});
  requests.push(['import outside names', {op: 'import', graph, limit: 100, options}],
    ['import outside names by orientation', {op: 'import', graph, limit: 100, options: {...options, nodeOrientation: {b: {rotate: 90}, c: {mirror: true}}, nodeNames: {...options.nodeNames, b: name('Integrator', 70, 'orientation'), c: name('Sum', 30, 'orientation')}}}],
    ['outside name on the side of a port refused', {op: 'import', graph, limit: 100, options: {...options, nodeOrientation: {a: {rotate: 90}}, nodeNames: {a: name('Gain', 40)}}}],
    ['outside name of a container refused', {op: 'import', graph, limit: 100, options: {nodeNames: {g: name('Group', 40)}}}],
    ['outside names after a toggle', {op: 'toggle', ...on({nodeId: 'g'})}],
    ['outside names configure', {op: 'configure', ...on({options: {nodeNames: {a: name('Gain', 40), c: name('Sum two', 50)}}})}]);
}
// Sizes of nodes the view does not show (#966, provisional): `nodeText` and `nodeRows` of nodes inside a closed container size
// their boxes when `toggle`, `reveal` or expanding all shows them; natively and in WASM the same.
{
  const node = (id, parentId) => ({id, kind: 'k', label: id, ...(parentId ? {parentId} : {})});
  const edge = (id, source, target) => ({id, kind: 'calls', source, target});
  const files = {nodes: [node('p'), node('p/a', 'p'), node('p/b', 'p'), node('q'), node('q/a', 'q'), node('q/b', 'q')],
    edges: [edge('c0', 'p/a', 'q/a'), edge('c1', 'q/b', 'p/b')]};
  const options = {nodeText: {'p/a': {text: 'gain = 2', width: 240, height: 60}}, nodeRows: {'q/b': [{id: 'r1', label: 'r1', width: 200, height: 30}]}};
  const run = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const opened = run({op: 'import', graph: files, limit: 100, options}).snapshot;
  const on = rest => ({snapshot: opened, expectedRevision: opened.revision, expectedLayoutVersion: opened.layoutVersion, ...rest});
  const closed = run({op: 'toggle', ...on({containers: 'all', to: 'collapsed'})}).snapshot;
  const onClosed = rest => ({snapshot: closed, expectedRevision: closed.revision, expectedLayoutVersion: closed.layoutVersion, ...rest});
  requests.push(['sizes on toggle', {op: 'toggle', ...onClosed({nodeId: 'p'})}],
    ['sizes on expand all', {op: 'toggle', ...onClosed({containers: 'all', to: 'expanded'})}],
    ['sizes on reveal', {op: 'reveal', ...onClosed({nodeIds: ['p/a', 'q/b'], partial: false})}]);
}
// A lens rendered layered (ADR 0049 addendum, #726, provisional): the people lens with groups by workplace (a group is a node, a
// person with two employers has a reference), then nested by award, and a toggle that keeps the places; natively and in WASM the same.
{
  const people = graph('examples/lens/people.json');
  const byInstitution = {grouping: [{by: {relation: 'worksAt', container: 'target'}}], filter: {nodeKinds: ['award']}, render: {strategy: 'layered', as: 'containers'}};
  const nested = {grouping: [{by: {relation: 'worksAt', container: 'target'}}, {by: {relation: 'award', container: 'target'}}], render: {strategy: 'layered', as: 'containers'}};
  const opened = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'lens', graph: people, lens: byInstitution}), maxBuffer: 1 << 30}).toString());
  if (!opened.ok) { console.error(`lens: ${opened.error}`); process.exit(1); }
  requests.push(['lens by institution', {op: 'lens', graph: people, lens: byInstitution}],
    ['lens nested by institution and award', {op: 'lens', graph: people, lens: nested}],
    ['lens toggle with carry', {op: 'lens', snapshot: opened.snapshot, toggle: 'i1', revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: true}}],
    ['lens refused strategy', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'radial', as: 'containers'}}}]);
  // ADR 0055 L1 and L2 (#726): `render` as a key of the request over a stored lens, and the containers of a regroup with carry.
  const byKind = {grouping: [{by: 'kind'}], render: {strategy: 'layered', as: 'containers'}};
  const openedKind = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'lens', graph: people, lens: byKind}), maxBuffer: 1 << 30}).toString());
  if (!openedKind.ok) { console.error(`lens by kind: ${openedKind.error}`); process.exit(1); }
  requests.push(['lens request render pack', {op: 'lens', graph: people, lens: 'stored', lenses: {stored: byInstitution}, render: {strategy: 'pack'}}],
    ['lens request render organic', {op: 'lens', graph: people, lens: 'stored', lenses: {stored: byInstitution}, render: {strategy: 'organic'}}],
    ['lens request render lanes organic refused', {op: 'lens', graph: people, lens: byInstitution, render: {strategy: 'organic', as: 'lanes'}}],
    ['lens regroup kind to workplace containers', {op: 'lens', graph: people, lens: byInstitution, snapshot: openedKind.snapshot, revision: openedKind.revision, layoutVersion: openedKind.layoutVersion, start: {carry: true}}]);
  // ADR 0055 L3 (#726): a lens over a `subgraph`, the members of one view of the union (two views of overlapping subgraphs).
  const subOf = (id, hops) => ({...byKind, subgraph: {seeds: {subtree: id}, expand: {hops}}});
  requests.push(['lens subgraph i1 one hop', {op: 'lens', graph: people, lens: subOf('i1', 1)}],
    ['lens subgraph i2 one hop', {op: 'lens', graph: people, lens: subOf('i2', 1)}],
    ['lens subgraph set operation refused', {op: 'lens', graph: people, lens: {...byKind, subgraph: {union: [], seeds: {subtree: 'i1'}}}}]);
  // The other renderings (#803): the pack of the groups (`overview` is its other name), the organic fallback, a refused toggle of
  // a pack, and the buses and the 1 to N nets of a layered lens (the vehicle graph has one explicit bus and one net).
  const vehicle = graph('examples/lens/vehicle.json');
  const byZone = {grouping: [{by: {relation: 'inZone', container: 'target'}}], render: {strategy: 'layered', as: 'containers'}};
  requests.push(['lens pack by institution', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'pack'}}}],
    ['lens overview by institution', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'overview'}}}],
    ['lens organic nested', {op: 'lens', graph: people, lens: {...nested, render: {strategy: 'organic'}}}],
    // #726 (ADR 0055 section 8): organic and pack drawn as containers with a scene; a toggle of such a lens is refused.
    ['lens organic scene by institution', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'organic', as: 'scene'}}}],
    ['lens pack scene by institution', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'pack', as: 'scene'}}}],
    ['lens organic scene nested', {op: 'lens', graph: people, lens: {...nested, render: {strategy: 'organic', as: 'scene'}}}],
    ['lens organic scene toggle refused', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'organic', as: 'scene'}}, toggle: 'i1'}],
    ['lens layered scene refused', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'layered', as: 'scene'}}}],
    ['lens pack toggle refused', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'pack'}}, toggle: 'i1'}],
    ['lens pack with bus options refused', {op: 'lens', graph: people, lens: {...byInstitution, render: {strategy: 'pack', trunks: 'sourcePort'}}}],
    ['lens buses by zone', {op: 'lens', graph: vehicle, lens: {...byZone, render: {...byZone.render, busStyle: 'bar'}}}],
    ['lens nets by zone', {op: 'lens', graph: vehicle, lens: {...byZone, render: {...byZone.render, trunks: 'sourcePort'}}}],
    ['lens bus lines by zone', {op: 'lens', graph: vehicle, lens: {...byZone, render: {...byZone.render, busStyle: 'lines', trunks: 'sourcePort'}}}]);
  // Groups drawn as bus lines (#829): the layered and the organic strategy, a box per group, a bad option, and a kind grouping refused.
  const asBus = (render) => ({...byInstitution, render});
  requests.push(['lens bus lines by institution', {op: 'lens', graph: people, lens: asBus({strategy: 'layered', as: 'bus'})}],
    ['lens bus lines per group', {op: 'lens', graph: people, lens: asBus({strategy: 'layered', as: 'bus', members: 'perGroup'})}],
    ['lens organic bus lines', {op: 'lens', graph: people, lens: asBus({strategy: 'organic', as: 'bus'})}],
    ['lens bus lines bad members', {op: 'lens', graph: people, lens: asBus({strategy: 'layered', as: 'bus', members: 'twice'})}],
    ['overview bus relation', {op: 'overview', graph: people, busRelation: {relation: 'worksAt', container: 'target'}}],
    ['overview bus relation per group', {op: 'overview', graph: people, busRelation: {relation: 'worksAt', members: 'perGroup'}}],
    ['overview bus relation bad members', {op: 'overview', graph: people, busRelation: {relation: 'worksAt', members: 'twice'}}],
    ['lens bus lines by kind refused', {op: 'lens', graph: people, lens: {grouping: [{by: 'kind'}], render: {strategy: 'layered', as: 'bus'}}}]);
  // A grouping by the rows of a query (#753; the parity builds have the cargo feature `query`): string groups, node groups, nested with a
  // kind, and refusals (a missing column, a member that is no node, a write, a syntax error).
  const rowsQuery = 'MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.label AS group ORDER BY p.id, o.id';
  const byQuery = (query, ...more) => ({grouping: [{by: 'query', query}, ...more], render: {strategy: 'layered', as: 'containers'}});
  requests.push(['lens by query strings', {op: 'lens', graph: people, lens: byQuery(rowsQuery)}],
    ['lens by query nodes', {op: 'lens', graph: people, lens: {...byQuery('MATCH (p)-[:worksAt]->(o) RETURN p AS member, o AS group ORDER BY p.id, o.id DESC'), filter: {nodeKinds: ['award']}}}],
    ['lens by query nested', {op: 'lens', graph: people, lens: byQuery(rowsQuery, {by: 'kind'})}],
    ['lens by query pack', {op: 'lens', graph: people, lens: {...byQuery(rowsQuery), render: {strategy: 'pack'}}}],
    ['lens by query property', {op: 'lens', graph: people, content: {nodes: {i1: {name: 'Acme'}, i2: {name: 'Beta'}}}, lens: byQuery('MATCH (p)-[:worksAt]->(o) RETURN p AS member, o.name AS group ORDER BY p.id, o.id')}],
    ['lens by query no group column', {op: 'lens', graph: people, lens: byQuery('MATCH (p)-[:worksAt]->(o) RETURN p AS member')}],
    ['lens by query member no node', {op: 'lens', graph: people, lens: byQuery('MATCH (p)-[:worksAt]->(o) RETURN p.label AS member, o.label AS group')}],
    ['lens by query write refused', {op: 'lens', graph: people, lens: byQuery('CREATE (n:x) RETURN n AS member, n AS group')}],
    ['lens by query syntax refused', {op: 'lens', graph: people, lens: byQuery('MATCH (p RETURN p')}]);
  // Step 2: lanes (one lane per group, references in the further lanes), collapse in one request (all, depth, a list), and a switch
  // of the filter or the grouping with carry; a lane is not collapsed yet (#727).
  const lanes = {...byInstitution, render: {strategy: 'layered', as: 'lanes'}};
  const openedAll = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'lens', graph: people, lens: {...byInstitution, filter: {}}}), maxBuffer: 1 << 30}).toString());
  if (!openedAll.ok) { console.error(`lens all: ${openedAll.error}`); process.exit(1); }
  const lanesOpened = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'lens', graph: people, lens: lanes}), maxBuffer: 1 << 30}).toString());
  if (!lanesOpened.ok) { console.error(`lens lanes: ${lanesOpened.error}`); process.exit(1); }
  const batch = (opened, containers, to) => ({op: 'lens', snapshot: opened.snapshot, containers, to, revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: true}});
  const edit = (opened, toggle) => ({op: 'lens', snapshot: opened.snapshot, toggle, revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: true}});
  requests.push(['lens lanes by institution', {op: 'lens', graph: people, lens: lanes}],
    ['lens lanes by kind', {op: 'lens', graph: people, lens: {grouping: [{by: 'kind'}], render: {strategy: 'layered', as: 'lanes'}}}],
    ['lens lanes with two grouping steps refused', {op: 'lens', graph: people, lens: {...nested, render: {strategy: 'layered', as: 'lanes'}}}],
    ['lens lane collapse refused', edit(lanesOpened, 'i1')],
    ['lens collapse all', batch(opened, 'all', 'collapsed')],
    ['lens expand all', batch(opened, 'all', 'expanded')],
    ['lens collapse by depth', batch(opened, {depth: 0}, 'collapsed')],
    ['lens collapse a list', batch(opened, ['i2', 'i1'], 'collapsed')],
    ['lens collapse refused list', batch(opened, ['i1', 'p1'], 'collapsed')],
    ['lens switch the filter with carry', {op: 'lens', graph: people, lens: {...byInstitution, filter: {}}, snapshot: opened.snapshot, revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: {tolerance: 1}}}],
    ['lens switch removing members with carry', {op: 'lens', graph: people, lens: byInstitution, snapshot: openedAll.snapshot, revision: openedAll.revision, layoutVersion: openedAll.layoutVersion, start: {carry: {tolerance: 0}}}],
    ['lens switch removing an edge kind with carry', {op: 'lens', graph: people, lens: {...byInstitution, filter: {nodeKinds: ['award'], edgeKinds: ['knows']}}, snapshot: opened.snapshot, revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: {tolerance: 0}}}],
    ['lens switch removing members with carry required', {op: 'lens', graph: people, lens: byInstitution, snapshot: openedAll.snapshot, revision: openedAll.revision, layoutVersion: openedAll.layoutVersion, start: {carry: 'required'}}],
    ['lens switch regrouping with carry required refused', {op: 'lens', graph: people, lens: nested, snapshot: openedAll.snapshot, revision: openedAll.revision, layoutVersion: openedAll.layoutVersion, start: {carry: 'required'}}],
    ['lens switch the grouping with carry', {op: 'lens', graph: people, lens: nested, snapshot: opened.snapshot, revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: true}}],
    ['lens switch to lanes declined', {op: 'lens', graph: people, lens: lanes, snapshot: opened.snapshot, revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: true}}],
    ['lens switch to lanes refused when carry is required', {op: 'lens', graph: people, lens: lanes, snapshot: opened.snapshot, revision: opened.revision, layoutVersion: opened.layoutVersion, start: {carry: 'required'}}]);
  // #749: a switch in a view above 60 nodes that neither the append nor the removal carries (awards in, knows out) is laid out whole
  // from the order of the old drawing (`carriedBy: "order"`); required carry refuses it. A generated graph of 100 persons and 10 institutions.
  {
    let state = 1;
    const next = () => { state = (Math.imul(state, 1103515245) + 12345) >>> 0; return state >>> 16; };
    const nodes = [], edges = [];
    for (let i = 0; i < 10; i++) nodes.push({id: `i${i}`, kind: 'institution', label: `Institution ${i}`});
    for (let i = 0; i < 2; i++) nodes.push({id: `a${i}`, kind: 'award', label: `Award ${i}`});
    for (let p = 0; p < 100; p++) {
      nodes.push({id: `p${p}`, kind: 'person', label: `Person ${p}`});
      edges.push({id: `w${p}`, kind: 'worksAt', source: `p${p}`, target: `i${next() % 10}`});
      if (next() % 8 === 0) edges.push({id: `x${p}`, kind: 'award', source: `p${p}`, target: `a${next() % 2}`});
      for (let k = 0; k < 2; k++) { const q = next() % 100; if (q !== p) edges.push({id: `k${p}_${k}`, kind: 'knows', source: `p${p}`, target: `p${q}`}); }
    }
    const big = {nodes, edges};
    const byWork = {grouping: [{by: {relation: 'worksAt', container: 'target'}}], render: {strategy: 'layered', as: 'containers'}};
    const from = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'lens', graph: big, lens: {...byWork, filter: {nodeKinds: ['award']}}}), maxBuffer: 1 << 30}).toString());
    if (!from.ok) { console.error(`lens big: ${from.error}`); process.exit(1); }
    const to = {...byWork, filter: {edgeKinds: ['knows']}};
    const ask = carry => ({op: 'lens', graph: big, lens: to, snapshot: from.snapshot, revision: from.revision, layoutVersion: from.layoutVersion, start: {carry}});
    requests.push(['lens switch order path with carry', ask({tolerance: 0})],
      ['lens switch order path with carry required refused', ask('required')]);
  }

}
// #605: a stateless import holds no graph, so a form is refused (the value is checked first).
requests.push(['import graphForm compact refused', {op: 'import', graph: graph('benchmarks/datasets/cloud-architecture.json'), limit: 10, graphForm: 'compact'}],
  ['import graphForm invalid refused', {op: 'import', graph: graph('benchmarks/datasets/cloud-architecture.json'), limit: 10, graphForm: 'sparse'}]);
// Partial graphs (#448, provisional): the demand of `openScope`, the blocks of the in-memory reference adapter, and the scope
// resolved from them (members, stubs, boundary edges), on a hierarchical graph with cycles; natively and in WASM the same.
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 2};
  requests.push(['openScope demand', {op: 'openScope', scope, revision: 1}]);
  let blocks = [];
  for (let round = 0; round < 8; round++) {
    const answer = nativeCall({op: 'openScope', scope, revision: 1, blocks, round});
    if (answer.ok) break;
    if (answer.error !== 'demand') { console.error(`openScope: ${answer.error}`); process.exit(1); }
    const demands = answer.demand.blocks;
    requests.push([`referenceBlocks round ${round}`, {op: 'referenceBlocks', graph: base, revision: 1, demands}]);
    blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands}).blocks];
  }
  requests.push(['openScope from reference blocks', {op: 'openScope', scope, revision: 1, blocks, round: 3}],
    ['openScope stale blocks', {op: 'openScope', scope, revision: 2, blocks, round: 3}]);
  // ADR 0050 step 1 (provisional): an expression scope, a subtree and one ordered, bounded hop around it, resolved from the blocks
  // of the reference adapter; the request lists are the same in native and WASM.
  const root = base.nodes.find(n => !n.parentId && base.nodes.some(c => c.parentId === n.id)).id;
  const expression = {kind: 'expression', seeds: {subtree: root, depth: 1}, expand: {hops: 1, order: {by: 'degree', dir: 'desc'}, limit: 5}};
  requests.push(['openScope expression demand', {op: 'openScope', scope: expression, revision: 1}]);
  let ex = [];
  for (let round = 0; round < 20; round++) {
    const answer = nativeCall({op: 'openScope', scope: expression, revision: 1, blocks: ex, round});
    if (answer.ok) { requests.push(['openScope expression resolved', {op: 'openScope', scope: expression, revision: 1, blocks: ex, round}]); break; }
    if (answer.error !== 'demand') { console.error(`openScope expression: ${answer.error}`); process.exit(1); }
    ex = [...ex, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
  }
}
// Overlays without the whole model (#650, ADR 0049 section 5a, provisional): the scene of the top-level groups after a demand for
// the top level only, one group opened from its children's blocks, and the resident model; natively and in WASM the same.
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const parent = new Map(base.nodes.map(n => [n.id, n.parentId ?? null]));
  const pathOf = id => { const p = [id]; while (parent.get(p[0])) p.unshift(parent.get(p[0])); return p; };
  const lifted = new Map();
  for (const e of base.edges.filter(e => e.target && parent.has(e.target) && parent.has(e.source))) {
    const a = pathOf(e.source), b = pathOf(e.target);
    let k = 0;
    while (k < a.length && k < b.length && a[k] === b[k]) k++;
    const ends = k === a.length && k === b.length ? [e.source, e.source] : [a[Math.min(k, a.length - 1)], b[Math.min(k, b.length - 1)]];
    lifted.set(ends.join('\u0000'), (lifted.get(ends.join('\u0000')) ?? 0) + 1);
  }
  const overlay = {
    revision: 1,
    nodes: base.nodes.map((n, i) => ({id: n.id, ...(n.parentId ? {parentId: n.parentId} : {}), x: 12.5 * i, y: 7.25 * (i % 17), width: 40, height: 18})),
    links: [...lifted].map(([k, count]) => { const [source, target] = k.split('\u0000'); return {source, target, count}; }),
  };
  const roots = base.nodes.filter(n => !n.parentId).map(n => n.id);
  const group = base.nodes.find(n => !n.parentId && base.nodes.some(c => c.parentId === n.id)).id;
  const first = {op: 'openOverlay', overlay, revision: 1};
  requests.push(['openOverlay demand', first], ['openOverlay stale', {...first, revision: 2}]);
  const demand = nativeCall(first);
  if (demand.error !== 'demand' || demand.demand.blocks[0].ids.some(id => !roots.includes(id))) { console.error('openOverlay: the demand is not the top level'); process.exit(1); }
  let held = nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: demand.demand.blocks}).blocks;
  requests.push(['openOverlay top level', {...first, blocks: held}]);
  const opened = {...first, expand: [group], blocks: held};
  const second = nativeCall(opened);
  if (second.error !== 'demand') { console.error(`openOverlay: ${second.error}`); process.exit(1); }
  held = [...held, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: second.demand.blocks}).blocks];
  requests.push(['openOverlay group demand', opened], ['openOverlay group', {...opened, blocks: held}],
    ['openOverlay resident', {...first, expand: [group], graph: base}]);
  // #836 (provisional): real edges of the opened children, and the payload of the shown nodes, from blocks and resident; the
  // operations that need a session are refused without one.
  requests.push(['openOverlay real edges blocks', {...opened, blocks: held, realEdges: true}],
    ['openOverlay real edges resident', {...first, expand: [group], graph: base, realEdges: true}],
    ['openOverlay payload resident', {...first, expand: [group], graph: base, withPayload: true, payload: {nodes: {[group]: {owner: 'x', n: [1, 2]}}}}],
    ['refreshOverlay without a session', {op: 'refreshOverlay', overlay}], ['overlayPiece without a session', {op: 'overlayPiece', revision: 1, nodes: []}]);
}
// `localToggle` (ADR 0035 addendum): toggles in a fully collapsed view of nested containers continue the drawing; native and
// WASM must answer the same (an expand, a deep expand, a collapse, each on the snapshot before it).
{
  const nodes = [], edges = [];
  for (let p = 0; p < 5; p++) {
    nodes.push({id: `p${p}`, kind: 'package', label: `p${p}`});
    for (let f = 0; f < 3; f++) {
      nodes.push({id: `p${p}f${f}`, kind: 'file', label: `f${f}`, parentId: `p${p}`});
      for (let s = 0; s < 3; s++) {
        nodes.push({id: `p${p}f${f}s${s}`, kind: 'fn', label: `s${s}`, parentId: `p${p}f${f}`});
        if (s) edges.push({id: `e${p}${f}${s}`, kind: 'calls', source: `p${p}f${f}s${s - 1}`, target: `p${p}f${f}s${s}`});
      }
      if (f) edges.push({id: `g${p}${f}`, kind: 'calls', source: `p${p}f${f - 1}s2`, target: `p${p}f${f}s0`});
    }
    edges.push({id: `x${p}`, kind: 'calls', source: `p${p}f0s1`, target: `p${(p + 1) % 5}f2s2`});
    edges.push({id: `y${p}`, kind: 'calls', source: `p${p}f1s0`, target: `p${(p + 2) % 5}f1s1`});
  }
  const toggleOf = (snapshot, nodeId) => ({op: 'toggle', snapshot, nodeId, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const first = nativeCall({op: 'import', graph: {nodes, edges}, limit: 100, options: {levelOfDetail: {depth: 0}, localToggle: true, liftEdgesFrom: 0}});
  if (!first.ok) { console.error(`localToggle import: ${first.error}`); process.exit(1); }
  const opened = nativeCall(toggleOf(first.snapshot, 'p0'));
  const deeper = nativeCall(toggleOf(opened.snapshot, 'p0f0'));
  const closed = nativeCall(toggleOf(deeper.snapshot, 'p0f0'));
  for (const [name, answer] of [['opened', opened], ['deeper', deeper], ['closed', closed]]) {
    if (!answer.ok || !answer.snapshot.layoutDiagnostics.some(d => d.startsWith('Local toggle:'))) { console.error(`localToggle ${name} was not local: ${JSON.stringify(answer.error ?? answer.snapshot.layoutDiagnostics)}`); process.exit(1); }
  }
  requests.push(['localToggle expand', toggleOf(first.snapshot, 'p0')],
    ['localToggle expand deep', toggleOf(opened.snapshot, 'p0f0')],
    ['localToggle collapse', toggleOf(deeper.snapshot, 'p0f0')],
    // #727: the same toggle that keeps the places (the answer says kept and moved), and a set of containers in one request.
    ['toggle carry', {...toggleOf(first.snapshot, 'p1'), start: {carry: true}}],
    ['toggle carry required', {...toggleOf(opened.snapshot, 'p2'), start: {carry: 'required'}}],
    ['toggle set expanded', {...toggleOf(first.snapshot, 'p0'), nodeId: undefined, containers: ['p0', 'p3'], to: 'expanded'}],
    ['toggle set with carry', {...toggleOf(first.snapshot, 'p0'), nodeId: undefined, containers: {depth: 0}, to: 'expanded', start: {carry: true}}],
    ['toggle set all collapsed', {...toggleOf(opened.snapshot, 'p0'), nodeId: undefined, containers: 'all', to: 'collapsed'}]);
}
// #723: an organic `import` that continues from earlier places (`start`): a snapshot with its expected revision, places by id
// (one of a node the graph does not have), and a stale start.
{
  const ring = (n, extra) => {
    const nodes = Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'node', label: `n${i}`}));
    const edges = Array.from({length: n}, (_, i) => ({id: `r${i}`, kind: 'ring', source: `n${i}`, target: `n${(i + 1) % n}`}));
    for (let i = 0; i < n; i++) edges.push({id: `c${i}`, kind: 'chord', source: `n${i}`, target: `n${(i * 7 + 3) % n}`});
    for (let k = 0; k < extra; k++) { nodes.push({id: `a${k}`, kind: 'award', label: `a${k}`}); edges.push({id: `w${k}`, kind: 'won', source: `n${(k * 5 + 2) % n}`, target: `a${k}`}, {id: `v${k}`, kind: 'won', source: `n${(k * 11 + 1) % n}`, target: `a${k}`}); }
    return {defaultStrategy: 'organic', nodes, edges: edges.filter(e => e.source !== e.target)};
  };
  const earlier = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'import', graph: ring(30, 0), limit: 30, scene: false}), maxBuffer: 1 << 30}).toString());
  if (!earlier.ok) { console.error(`organic start import: ${earlier.error}`); process.exit(1); }
  const larger = ring(30, 4);
  const from = start => ({op: 'import', graph: larger, limit: larger.nodes.length, scene: false, start});
  const centres = Object.fromEntries(Object.entries(earlier.snapshot.boxes).map(([id, b]) => [id, {x: b.x + b.width / 2, y: b.y + b.height / 2}]));
  requests.push(['organic start by snapshot', from({carry: true, snapshot: earlier.snapshot, expectedRevision: earlier.snapshot.revision})],
    ['organic start by places with an unknown id', from({nodes: {...centres, ghost: {x: 1, y: 1}}})],
    ['organic start stale', from({carry: true, snapshot: earlier.snapshot, expectedRevision: earlier.snapshot.revision + 1})],
    ['organic start carry without places refused', from({carry: true})],
    ['organic start coordinates beyond the cap refused', from({nodes: {n1: {x: 1e308, y: 0}}})],
    ['organic start without an organic area refused', {...from({nodes: {n1: {x: 0, y: 0}}}), graph: {...larger, defaultStrategy: undefined}}]);
}
// #916: `start.carry` of a toggle and a reveal in a view with bus lines (a backbone and zones with a bus line of their own, a
// cycle between units): the drawing is continued around the bus lines, and a pin is named as what blocks it.
{
  const nodes = [{id: 'central', kind: 'ecu', label: 'Central'}, {id: 'backbone', kind: 'bus', label: 'Backbone', shape: 'busLine'}];
  const edges = [{id: 'b0', kind: 'connects', source: 'central', target: 'backbone'}];
  for (const z of ['a', 'b']) {
    nodes.push({id: `zone-${z}`, kind: 'container', label: `Zone ${z}`}, {id: `zc-${z}`, kind: 'ecu', label: `ZC ${z}`, parentId: `zone-${z}`},
      {id: `bus-${z}`, kind: 'bus', label: `Bus ${z}`, shape: 'busLine', parentId: `zone-${z}`});
    edges.push({id: `c-${z}`, kind: 'connects', source: `zc-${z}`, target: 'backbone'}, {id: `d-${z}`, kind: 'connects', source: `zc-${z}`, target: `bus-${z}`});
    for (let u = 0; u < 3; u++) {
      nodes.push({id: `u${z}${u}`, kind: 'ecu', label: `U ${z}${u}`, parentId: `zone-${z}`});
      edges.push({id: `t${z}${u}`, kind: 'connects', source: `u${z}${u}`, target: `bus-${z}`});
    }
    edges.push({id: `cy-${z}`, kind: 'connects', source: `u${z}0`, target: `u${z}1`}, {id: `cz-${z}`, kind: 'connects', source: `u${z}1`, target: `u${z}0`});
  }
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const on = (snapshot, request) => ({...request, snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
  const imported = nativeCall({op: 'import', graph: {nodes, edges}, limit: 100});
  if (!imported.ok) { console.error(`bus carry import: ${imported.error}`); process.exit(1); }
  let closed = imported.snapshot;
  for (const zone of ['zone-a', 'zone-b']) closed = nativeCall(on(closed, {op: 'toggle', nodeId: zone})).snapshot;
  const pinned = {...closed, options: {...closed.options, pins: {central: {x: 0, y: 0}}}};
  requests.push(['bus carry toggle', on(closed, {op: 'toggle', nodeId: 'zone-a', start: {carry: true}})],
    ['bus carry reveal', on(closed, {op: 'reveal', nodeIds: ['ub1'], start: {carry: true}})],
    // #1135: the reason why places were not kept (`notKept`), and the refusal of `exact`.
    ['bus carry reveal exact', on(closed, {op: 'reveal', nodeIds: ['ub1'], start: {carry: 'exact'}})],
    ['bus carry pin named', on(pinned, {op: 'toggle', nodeId: 'zone-a', start: {carry: true}})]);
}
// #843: a focus set (`options.focusSet`): laid out close together, the rest faded; the set grows with its places kept (`kept`,
// `moved`); a cycle, a self-loop and parallel edges; an unknown id and an empty set are refused.
{
  const nodes = Array.from({length: 24}, (_, i) => ({id: `n${i}`, kind: 'unit', label: `Unit ${i}`}));
  const edges = [];
  const add = (s, t) => edges.push({id: `e${edges.length}`, kind: 'uses', source: `n${s}`, target: `n${t}`});
  for (let i = 0; i < 23; i++) add(i, i + 1);
  for (let i = 0; i < 24; i += 3) add(i, (i * 7 + 5) % 24);
  add(5, 5); add(9, 8); add(3, 4); add(3, 4);
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const focusSet = ['n3', 'n4', 'n12', 'n13'];
  const first = nativeCall({op: 'import', graph: {nodes, edges}, limit: 100, options: {focusSet}});
  if (!first.ok) { console.error(`focus import: ${first.error}`); process.exit(1); }
  requests.push(['focus set import', {op: 'import', graph: {nodes, edges}, limit: 100, options: {focusSet}}],
    ['focus set grown with carry', {op: 'configure', snapshot: first.snapshot, expectedRevision: first.snapshot.revision, expectedLayoutVersion: first.snapshot.layoutVersion, options: {focusSet: [...focusSet, 'n20']}, start: {carry: {tolerance: 0}}}],
    ['focus set unknown id refused', {op: 'import', graph: {nodes, edges}, limit: 100, options: {focusSet: ['n1', 'nope']}}],
    ['focus set empty is no focus', {op: 'import', graph: {nodes, edges}, limit: 100, options: {focusSet: []}}],
    // #919: a bounded import in the host's order (`options.importOrder`), and an id that is no node.
    ['import order bounded', {op: 'import', graph: {nodes, edges}, limit: 6, options: {importOrder: ['n20', 'n3', 'n11', 'n7', 'n3', 'n0']}}],
    ['import order short list filled', {op: 'import', graph: {nodes, edges}, limit: 6, options: {importOrder: ['n20', 'n11']}}],
    ['import order unknown id refused', {op: 'import', graph: {nodes, edges}, limit: 6, options: {importOrder: ['n20', 'nope']}}]);
  // #855: the set as one block of the single-pass placement (`focusBlock`), on this graph and on one with bus lines.
  const block = nativeCall({op: 'import', graph: {nodes, edges}, limit: 100, options: {focusSet, focusBlock: true}});
  if (!block.ok) { console.error(`focus block import: ${block.error}`); process.exit(1); }
  requests.push(['focus block import', {op: 'import', graph: {nodes, edges}, limit: 100, options: {focusSet, focusBlock: true}}],
    ['focus block grown with carry', {op: 'configure', snapshot: block.snapshot, expectedRevision: block.snapshot.revision, expectedLayoutVersion: block.snapshot.layoutVersion, options: {focusSet: [...focusSet, 'n20']}, start: {carry: {tolerance: 0}}}]);
  const busNodes = [{id: 'can', kind: 'bus', label: 'CAN', shape: 'busLine'}, ...Array.from({length: 8}, (_, i) => ({id: `ecu${i}`, kind: 'ecu', label: `ECU ${i}`}))];
  const busEdges = Array.from({length: 8}, (_, i) => ({id: `in${i}`, kind: 'connects', source: `ecu${i}`, target: 'can'}));
  for (let i = 1; i < 8; i++) busEdges.push({id: `l${i}`, kind: 'links', source: `ecu${i - 1}`, target: `ecu${i}`});
  for (const options of [{}, {busStyle: 'trunk'}, {trunks: 'sourcePort'}]) {
    requests.push([`focus block on a graph with bus lines ${JSON.stringify(options)}`, {op: 'import', graph: {defaultDirection: 'tb', nodes: busNodes, edges: busEdges}, limit: 100, options: {...options, focusSet: ['ecu1', 'ecu2', 'ecu5'], focusBlock: true}}]);
  }
}
// #727: collapsible lanes (a lane of `groupingPriority` `as: lanes` collapses into one aggregated box and expands again), with
// a cycle across the lanes, parallel edges and a self-loop; one toggle, a set, a carry and a second toggle back.
{
  const nodes = [], members = {};
  for (const l of ['a', 'b', 'c']) { members[l] = []; for (let i = 1; i <= 3; i++) { nodes.push({id: `${l}${i}`, kind: 'task', label: `${l}${i}`}); members[l].push(`${l}${i}`); } }
  const flow = (id, source, target) => ({id, kind: 'flow', source, target});
  const edges = [flow('e1', 'a1', 'b1'), flow('e2', 'a1', 'b1'), flow('e3', 'a2', 'b2'), flow('e4', 'b1', 'b2'), flow('e5', 'b2', 'b3'), flow('e6', 'b3', 'c1'), flow('e7', 'c1', 'a1'), flow('e8', 'b2', 'b2'), flow('e9', 'c1', 'c2')];
  const graph = {nodes, edges, defaultDirection: 'lr', memberships: {dimensions: [{id: 'lane', label: 'Lane', groups: ['a', 'b', 'c'].map(id => ({id, label: id, members: members[id]}))}]}};
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const view = nativeCall({op: 'import', graph, limit: 100, options: {groupingPriority: [{by: 'lane', as: 'lanes'}, {by: 'parent'}]}});
  if (!view.ok) { console.error(`lane import: ${view.error}`); process.exit(1); }
  const on = (snapshot, extra) => ({op: 'toggle', snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, ...extra});
  const closed = nativeCall(on(view.snapshot, {nodeId: 'b'}));
  if (!closed.ok) { console.error(`lane toggle: ${closed.error}`); process.exit(1); }
  requests.push(['lane collapse', on(view.snapshot, {nodeId: 'b'})],
    ['lane expand', on(closed.snapshot, {nodeId: 'b'})],
    ['lane set collapsed', on(view.snapshot, {containers: ['a', 'c'], to: 'collapsed'})],
    ['lane set all expanded', on(closed.snapshot, {containers: 'all', to: 'expanded'})],
    ['lane collapse carry', on(view.snapshot, {nodeId: 'c', start: {carry: true}})]);
}
// #724: the organic drawing together with a grouping as containers (`groupingPriority` by a dimension of memberships), with a
// person in two groups, a cycle, parallel edges and a self-loop; the lanes form with the organic strategy, a toggle of a group
// and a second one back.
{
  const nodes = [], teams = {a: [], b: [], c: []};
  for (let i = 0; i < 18; i++) { nodes.push({id: `p${i}`, kind: 'person', label: `p${i}`}); teams['abc'[i % 3]].push(`p${i}`); }
  teams.b.push('p0');
  const edge = (id, source, target) => ({id, kind: 'knows', source, target});
  const edges = [];
  for (let i = 0; i < 18; i++) edges.push(edge(`k${i}`, `p${i}`, `p${(i * 5 + 3) % 18}`), edge(`m${i}`, `p${i}`, `p${(i + 1) % 18}`));
  edges.push(edge('par1', 'p0', 'p1'), edge('par2', 'p0', 'p1'), edge('loop', 'p4', 'p4'), edge('back', 'p1', 'p0'));
  const graph = {nodes, edges, defaultStrategy: 'organic', memberships: {dimensions: [{id: 'team', label: 'Team', groups: ['a', 'b', 'c'].map(id => ({id, label: id, members: teams[id]}))}]}};
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const containers = {groupingPriority: [{by: 'team'}, {by: 'parent'}]};
  const view = nativeCall({op: 'import', graph, limit: 100, options: containers});
  if (!view.ok) { console.error(`organic groups import: ${view.error}`); process.exit(1); }
  const on = (snapshot, extra) => ({op: 'toggle', snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, ...extra});
  const closed = nativeCall(on(view.snapshot, {nodeId: 'membership:team/b'}));
  if (!closed.ok) { console.error(`organic groups toggle: ${closed.error}`); process.exit(1); }
  requests.push(['organic with groups as containers', {op: 'import', graph, limit: 100, options: containers}],
    ['organic with groups as containers, values', {op: 'import', graph, limit: 100, options: {groupingPriority: [{by: 'team', values: ['b']}, {by: 'parent'}]}}],
    ['organic with groups as lanes', {op: 'import', graph, limit: 100, options: {groupingPriority: [{by: 'team', as: 'lanes'}, {by: 'parent'}]}}],
    ['organic groups collapse', on(view.snapshot, {nodeId: 'membership:team/b'})],
    ['organic groups expand', on(closed.snapshot, {nodeId: 'membership:team/b'})]);
}
// #769: the declared ports of a collapsed container keep their ids (`standsFor` names the member ports); collapsed and
// expanded again, with a self-loop, a cycle and parallel edges, natively and in WASM.
{
  const node = (id, parentId) => ({id, kind: 'block', label: id, ...(parentId ? {parentId} : {})});
  const edge = (id, source, target) => ({id, kind: 'wire', source, target});
  const port = (id, nodeId, side, offset) => ({id, nodeId, side, offset});
  const bind = (edgeId, sourcePort, targetPort) => ({edgeId, sourcePort: sourcePort ?? null, targetPort: targetPort ?? null});
  const graph = {
    nodes: [node('ext'), node('ext2'), node('m'), node('a', 'm'), node('b', 'm'), node('c', 'm')],
    edges: [edge('direct', 'ext', 'm'), edge('fin', 'm', 'a'), edge('ab', 'a', 'b'), edge('fout', 'b', 'm'), edge('direct_out', 'm', 'ext2'),
      edge('l1', 'ext', 'a'), edge('l1b', 'ext', 'a'), edge('l2', 'b', 'ext2'), edge('back', 'ext2', 'c'), edge('cyc', 'ext2', 'ext'),
      edge('loop', 'ext', 'ext'), edge('inner_loop', 'a', 'a')],
    ports: [port('m.in', 'm', 'left', 0.4), port('m.out', 'm', 'right', 0.6), port('m.ctl', 'm', 'top', 0.5), port('a.in', 'a', 'left', 0.5),
      port('b.out', 'b', 'right', 0.5), port('c.p', 'c', 'top', 0.5), port('a.o', 'a', 'right', 0.5), port('b.i', 'b', 'left', 0.5)],
    edgePorts: [bind('direct', null, 'm.in'), bind('fin', 'm.in', 'a.in'), bind('ab', 'a.o', 'b.i'), bind('fout', 'b.out', 'm.out'),
      bind('direct_out', 'm.out', null), bind('l1', null, 'a.in'), bind('l1b', null, 'a.in'), bind('l2', 'b.out', null), bind('back', null, 'c.p')],
  };
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const toggleOf = (snapshot, nodeId) => ({op: 'toggle', snapshot, nodeId, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
  const first = nativeCall({op: 'import', graph, limit: 100});
  if (!first.ok) { console.error(`collapsedHostPorts import: ${first.error}`); process.exit(1); }
  const collapsed = nativeCall(toggleOf(first.snapshot, 'm'));
  if (!collapsed.ok) { console.error(`collapsedHostPorts toggle: ${collapsed.error}`); process.exit(1); }
  const lifted = nativeCall({op: 'scene', snapshot: collapsed.snapshot}).scene.ports.find(p => p.edgeId === 'back' && p.endpoint === 'target');
  if (lifted?.standsFor?.[0] !== 'c.p') { console.error(`collapsedHostPorts: no standsFor on the lifted end: ${JSON.stringify(lifted)}`); process.exit(1); }
  requests.push(['collapsedHostPorts collapse', toggleOf(first.snapshot, 'm')],
    ['collapsedHostPorts expand again', toggleOf(collapsed.snapshot, 'm')],
    ['collapsedHostPorts scene', {op: 'scene', snapshot: collapsed.snapshot}]);
}
// #781: a container port with `forwards` matches exactly the member ports it names (the feed edge `fin` is ignored for
// it), through nested containers, natively and in WASM; a link to a node that is not there is refused the same way.
{
  const node = (id, parentId) => ({id, kind: 'block', label: id, ...(parentId ? {parentId} : {})});
  const edge = (id, source, target) => ({id, kind: 'wire', source, target});
  const port = (id, nodeId, side, forwards) => ({id, nodeId, side, offset: 0.5, ...(forwards ? {forwards} : {})});
  const bind = (edgeId, sourcePort, targetPort) => ({edgeId, sourcePort: sourcePort ?? null, targetPort: targetPort ?? null});
  const graph = forwards => ({
    nodes: [node('ext'), node('o'), node('m', 'o'), node('a', 'm'), node('c', 'm')],
    edges: [edge('feed', 'm', 'a'), edge('l1', 'ext', 'a'), edge('back', 'c', 'ext')],
    ports: [port('o.q', 'o', 'left', forwards), port('m.in', 'm', 'left'), port('a.in', 'a', 'left'), port('c.p', 'c', 'right')],
    edgePorts: [bind('feed', 'm.in', 'a.in'), bind('l1', null, 'a.in'), bind('back', 'c.p', null)],
  });
  const links = [{node: 'a', port: 'a.in'}, {node: 'c', port: 'c.p'}];
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const toggleOf = (snapshot, nodeId) => ({op: 'toggle', snapshot, nodeId, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
  const first = nativeCall({op: 'import', graph: graph(links), limit: 100});
  if (!first.ok) { console.error(`portForwards import: ${first.error}`); process.exit(1); }
  const collapsed = nativeCall(toggleOf(first.snapshot, 'o'));
  if (!collapsed.ok) { console.error(`portForwards toggle: ${collapsed.error}`); process.exit(1); }
  const ends = nativeCall({op: 'scene', snapshot: collapsed.snapshot}).scene.ports;
  const l1 = ends.find(p => p.edgeId === 'l1' && p.endpoint === 'target');
  const back = ends.find(p => p.edgeId === 'back' && p.endpoint === 'source');
  if (l1?.id !== 'o.q' || l1.standsFor?.[0] !== 'a.in' || back?.id !== 'o.q' || back.standsFor?.[0] !== 'c.p') {
    console.error(`portForwards: the link did not decide: ${JSON.stringify([l1, back])}`); process.exit(1);
  }
  requests.push(['portForwards import', {op: 'import', graph: graph(links), limit: 100}],
    ['portForwards import without links', {op: 'import', graph: graph(undefined), limit: 100}],
    ['portForwards collapse', toggleOf(first.snapshot, 'o')],
    ['portForwards scene', {op: 'scene', snapshot: collapsed.snapshot}],
    ['portForwards unknown node', {op: 'import', graph: graph([{node: 'nope', port: 'a.in'}]), limit: 100}],
    ['portForwards outside node', {op: 'import', graph: graph([{node: 'ext', port: 'a.in'}]), limit: 100}],
    ['portForwards undeclared port', {op: 'import', graph: graph([{node: 'a', port: 'a.nope'}]), limit: 100}]);
}
// `localPatch` in a plain layered view (ADR 0040 step 4): a chain of patches (an edge across packages, a self-loop, a removed
// edge, a weight, a removed node) is laid out in place; native and WASM must answer the same, each on the snapshot before it.
{
  const nodes = [], edges = [];
  for (let p = 0; p < 5; p++) {
    nodes.push({id: `p${p}`, kind: 'package', label: `p${p}`});
    for (let f = 0; f < 3; f++) {
      nodes.push({id: `p${p}f${f}`, kind: 'file', label: `f${f}`, parentId: `p${p}`});
      for (let s = 0; s < 3; s++) {
        nodes.push({id: `p${p}f${f}s${s}`, kind: 'fn', label: `s${s}`, parentId: `p${p}f${f}`});
        if (s) edges.push({id: `e${p}${f}${s}`, kind: 'calls', source: `p${p}f${f}s${s - 1}`, target: `p${p}f${f}s${s}`});
      }
    }
    edges.push({id: `x${p}`, kind: 'calls', source: `p${p}f0s1`, target: `p${(p + 1) % 5}f2s2`});
    edges.push({id: `y${p}`, kind: 'calls', source: `p${p}f1s0`, target: `p${(p + 2) % 5}f1s1`});
  }
  const patchOf = (snapshot, patch) => ({op: 'patch', snapshot, patch, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  let at = nativeCall({op: 'import', graph: {nodes, edges}, limit: 1000, options: {localPatch: true}});
  if (!at.ok) { console.error(`localPatch plain import: ${at.error}`); process.exit(1); }
  const chain = [
    ['across', {edges: [{id: 'n1', kind: 'calls', source: 'p0f0s0', target: 'p3f1s2'}]}],
    ['self-loop', {edges: [{id: 'n2', kind: 'calls', source: 'p2f1s1', target: 'p2f1s1'}]}],
    ['removed edge', {removeEdges: ['x1']}],
    ['weight', {changeEdges: [{id: 'y2', weight: 4}]}],
    ['re-ended edge', {changeEdges: [{id: 'y3', target: 'p0f2s0'}]}],
    ['removed node', {removeNodes: ['p4f2s1']}],
  ];
  for (const [name, patch] of chain) {
    const request = patchOf(at.snapshot, patch);
    const answer = nativeCall(request);
    // A decline is an answer too (the default layout, with its reason): native and WASM must agree on it as on a local patch.
    if (!answer.ok) { console.error(`localPatch plain ${name}: ${answer.error}`); process.exit(1); }
    requests.push([`localPatch plain ${name}`, request]);
    at = answer;
  }
}
// The overview as a server result (#209): the edges' data, and a changed graph continued from places by id (removed,
// added and rewired nodes, communities matched by their members), natively and in WASM.
const large = graph('benchmarks/datasets/overview-10000.json');
const before = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'overview', graph: large}), maxBuffer: 1 << 30}).toString());
if (!before.ok) { console.error(`overview: ${before.error}`); process.exit(1); }
const places = Object.fromEntries(before.overview.ids.map((id, i) => [id, {x: before.overview.x[i], y: before.overview.y[i], r: before.overview.r[i]}]));
const containers = new Set(large.nodes.map(n => n.parentId));
const gone = new Set(large.nodes.filter((n, i) => i % 97 === 5 && !containers.has(n.id)).map(n => n.id));
const kept = large.nodes.filter(n => !gone.has(n.id));
const added = kept.filter((_, i) => i % 89 === 7).map((n, i) => ({id: `added-${i}`, kind: n.kind, label: `added ${i}`, parentId: n.parentId}));
const changed = {
  nodes: [...added.slice(0, 20), ...kept, ...added.slice(20)],
  edges: [
    ...large.edges.filter(e => !gone.has(e.source) && !gone.has(e.target)).map((e, i) => (i % 13 === 0 ? {...e, weight: 1 + i % 5} : e)),
    ...added.map((n, i) => ({id: `added-edge-${i}`, kind: 'added', source: n.id, target: kept[(i * 41) % kept.length].id})),
  ],
};
requests.push(['overview with edge data', {op: 'overview', graph: changed, edgeData: true}]);
// Leaves as boxes (#532, ADR 0034 section 14): the half diagonal as radius, merged parallel edges with counts, the same natively and in WASM.
requests.push(['overview with boxes', {op: 'overview', graph: changed, leafShape: 'box'}]);
// A line that merges parallel edges of different kinds names them (#731): `mergedEdges`, the same natively and in WASM.
requests.push(['overview with boxes, parallel edges of two kinds named', {op: 'overview', leafShape: 'box', options: {communities: 0}, graph: {
  nodes: ['a', 'b', 'c'].map(id => ({id, kind: 'fn', label: id})),
  edges: [['p1', 'calls', 'a', 'b'], ['p2', 'imports', 'a', 'b'], ['p3', 'calls', 'a', 'b'], ['q', 'calls', 'b', 'a'], ['s1', 'calls', 'a', 'a'], ['s2', 'imports', 'a', 'a']]
    .map(([id, kind, source, target]) => ({id, kind, source, target}))}}]);
// Label rectangles of groups and leaves (#712): discs and boxes, a measured size, and drops allowed.
requests.push(['overview with labels placed', {op: 'overview', graph: changed, labels: {place: true, font: {size: 12}, drop: true}}]);
requests.push(['overview with boxes and labels placed', {op: 'overview', graph: changed, leafShape: 'box', labels: {place: true, font: {size: 14}, drop: true}}]);
requests.push(['overview with boxes of another size, 4 threads', {op: 'overview', graph: changed, leafShape: 'box', options: {boxWidth: 60, boxHeight: 10}, threads: 4}]);
requests.push(['overview with boxes, cut by a node budget', {op: 'overview', graph: changed, leafShape: 'box', nodeBudget: 300}]);
// Level 3 (#532, ADR 0034 section 14, second step): boxes sized by rows, declared ports on their sides, edges attached to ports.
{
  const rowsOf = {};
  const portsGraph = {...changed, ports: [], edgePorts: []};
  changed.nodes.filter(n => !containers.has(n.id)).filter((_, i) => i % 7 === 0).slice(0, 300).forEach((n, i) => {
    rowsOf[n.id] = [{id: 'r1', width: 60 + (i % 5) * 10, height: 14}, {id: 'r2', width: 90, height: 16}];
    portsGraph.ports.push({id: `${n.id}#in`, nodeId: n.id, side: 'left', offset: 0.5, row: 'r1'}, {id: `${n.id}#out`, nodeId: n.id, side: 'right', offset: 0.3});
  });
  for (const e of changed.edges) {
    const sourcePort = e.source in rowsOf ? `${e.source}#out` : undefined;
    const targetPort = e.target in rowsOf ? `${e.target}#in` : undefined;
    if (sourcePort || targetPort) portsGraph.edgePorts.push({edgeId: e.id, sourcePort, targetPort});
  }
  requests.push(['overview with rows and ports', {op: 'overview', graph: portsGraph, leafShape: 'ports', nodeRows: rowsOf}]);
  requests.push(['overview with rows and ports, 4 threads, another size', {op: 'overview', graph: portsGraph, leafShape: 'ports', nodeRows: rowsOf, options: {boxWidth: 60, boxHeight: 10}, threads: 4}]);
  requests.push(['overview with rows and ports, cut by a node budget', {op: 'overview', graph: portsGraph, leafShape: 'ports', nodeRows: rowsOf, nodeBudget: 300}]);
}
// Rows for discs and for boxes (#830): the leaf is as large as its rows need and its rows are in the answer.
{
  const textRows = {};
  changed.nodes.filter(n => !containers.has(n.id)).filter((_, i) => i % 11 === 0).slice(0, 200).forEach((n, i) => {
    textRows[n.id] = [{id: 't1', label: n.id, width: 7 * n.id.length + 8, height: 23}, {id: 't2', label: 'second line', width: 85 + (i % 4) * 7, height: 23}];
  });
  requests.push(['overview with text rows in discs', {op: 'overview', graph: changed, nodeRows: textRows}]);
  requests.push(['overview with text rows in boxes, 4 threads', {op: 'overview', graph: changed, leafShape: 'box', nodeRows: textRows, threads: 4}]);
}
// The edges' ids (#241), alone and with the edge data: strings in the answer, in the same order natively and in WASM.
requests.push(['overview with edge ids', {op: 'overview', graph: changed, edgeIds: true}]);
requests.push(['overview with edge ids and edge data, continued by id', {op: 'overview', graph: changed, edgeIds: true, edgeData: true, start: {nodes: places}, threads: 4}]);
// The containers' inner-edge share and modularity (#236): sums of f64 in a fixed order, the same natively and in WASM.
requests.push(['overview with container stats', {op: 'overview', graph: changed, containerStats: true}]);
for (const settle of [false, true]) {
  requests.push([`overview continued by id${settle ? ', settling' : ''}`, {op: 'overview', graph: changed, edgeData: true, start: {nodes: places, settle}}]);
}
// With each entry's parent, from an answer whose first containers are set far smaller than what they hold.
const radii = Object.fromEntries(before.overview.ids.filter((id, i) => i % 211 === 0 && containers.has(id)).map(id => [id, 5]));
const small = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'overview', graph: large, radii,
  start: {x: before.overview.x, y: before.overview.y, r: before.overview.r}}), maxBuffer: 1 << 30}).toString()).overview;
const parented = Object.fromEntries(small.ids.map((id, i) => [id, {x: small.x[i], y: small.y[i], r: small.r[i], parent: small.ids[small.parent[i]]}]));
requests.push(['overview continued by id with parents', {op: 'overview', graph: changed, start: {nodes: parented}}]);
// A work budget that runs out (#211): in the clustering, in the arrangement (natively on 4 threads, which must not
// matter), and in a continuation; the work counts are part of the answer.
requests.push(
  ['overview over its budget in the clustering', {op: 'overview', graph: large, workBudget: 40000}],
  ['overview over its budget in the arrangement, 4 threads', {op: 'overview', graph: large, workBudget: 20000000, threads: 4}],
  ['overview continued by id over its budget', {op: 'overview', graph: changed, start: {nodes: places}, workBudget: 300000}],
  ['overview over its budget, refused', {op: 'overview', graph: large, workBudget: 20000000, overBudget: 'refuse'}],
);
// Filling packed containers later (#235): one by one, all at once within a budget that runs out (4 threads), the top
// level, and by id.
const cut = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'overview', graph: large, workBudget: 20000000}), maxBuffer: 1 << 30}).toString()).overview;
const cutStart = {x: cut.x, y: cut.y, r: cut.r};
const packedIds = cut.work.packed.filter(c => c >= 0).map(c => cut.ids[c]);
const cutPlaces = Object.fromEntries(cut.ids.map((id, i) => [id, {x: cut.x[i], y: cut.y[i], r: cut.r[i], parent: cut.ids[cut.parent[i]]}]));
requests.push(
  ['overview filling one container', {op: 'overview', graph: large, start: {...cutStart, fill: packedIds.slice(-1)}}],
  ['overview filling all within a budget, 4 threads', {op: 'overview', graph: large, start: {...cutStart, fill: packedIds}, workBudget: 3000000, threads: 4}],
  ['overview filling the top level', {op: 'overview', graph: large, start: {...cutStart, fillTop: true}}],
  ['overview filling by id', {op: 'overview', graph: large, start: {nodes: cutPlaces, fill: packedIds.slice(0, 5)}}],
);
// A node budget (#490): the largest containers open level by level, the rest is collapsed (a disc for its content, its edges lifted);
// 4 threads, with edge data, a container opened by `expand`, more roots than the budget, and a refinement continued by id.
const budgeted = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'overview', graph: large, nodeBudget: 400}), maxBuffer: 1 << 30}).toString()).overview;
const budgetedPlaces = Object.fromEntries(budgeted.ids.map((id, i) => [id, {x: budgeted.x[i], y: budgeted.y[i], r: budgeted.r[i],
  ...(budgeted.parent[i] >= 0 ? {parent: budgeted.ids[budgeted.parent[i]]} : {})}]));
requests.push(
  ['overview within a node budget', {op: 'overview', graph: large, nodeBudget: 400}],
  ['overview within a node budget, edge data, 4 threads', {op: 'overview', graph: large, nodeBudget: 400, edgeData: true, threads: 4}],
  ['overview within a node budget, one container opened', {op: 'overview', graph: large, nodeBudget: 400, expand: [budgeted.ids[budgeted.cut.collapsed[0]], 'nope']}],
  ['overview within a node budget below the roots', {op: 'overview', graph: large, nodeBudget: 3, edgeData: true}],
  // A second partition (#296, ADR 0034 section 17): colours by kind and by an ancestor, the purity of each cluster, the same
  // within a node budget, and the purity by the naming rule (counts and divisions, byte order of the values).
  ['overview coloured by kind', {op: 'overview', graph: large, options: {colorBy: 'kind'}}],
  ['overview coloured by depth, 4 threads', {op: 'overview', graph: large, options: {colorBy: 'depth:1'}, threads: 4}],
  ['overview coloured by kind within a node budget', {op: 'overview', graph: large, options: {colorBy: 'kind'}, nodeBudget: 400}],
  ['overview purity by the naming rule', {op: 'overview', graph: large, options: {naming: 'property:kind'}}],
  ['overview refined from a node budget, continued by id', {op: 'overview', graph: large, nodeBudget: 2000, start: {nodes: budgetedPlaces, carry: true}}],
);
// Switching between two partitions from the old places (#239): the leaves of every container in groups of the host,
// then dealt otherwise and carried (4 threads, and within a budget that runs out; Louvain divides the large groups).
const leaves = large.nodes.filter(n => !containers.has(n.id));
const dealt = k => Object.fromEntries(leaves.map((n, i) => [n.id, [`k${i % k}`]]));
const partitionA = JSON.parse(execFileSync(native, {input: JSON.stringify({op: 'overview', graph: large, options: {groups: dealt(3)}}), maxBuffer: 1 << 30}).toString()).overview;
const fromA = Object.fromEntries(partitionA.ids.map((id, i) => [id, {x: partitionA.x[i], y: partitionA.y[i], r: partitionA.r[i],
  ...(partitionA.parent[i] >= 0 ? {parent: partitionA.ids[partitionA.parent[i]]} : {})}]));
requests.push(
  ['overview switching partitions, carried, 4 threads', {op: 'overview', graph: large, options: {groups: dealt(2)}, start: {nodes: fromA, carry: true}, threads: 4}],
  ['overview switching partitions, carried over its budget', {op: 'overview', graph: large, options: {groups: dealt(2)}, start: {nodes: fromA, carry: true}, workBudget: 3000000}],
);
// Groups with ids of their own, compressed chains, `shownBy` and a compact ignored report (#355).
const identified = Object.fromEntries(leaves.map((n, i) => [n.id, [{id: `team:${i % 3}`, label: 'team'}, `sub${i % 2}`]]));
const chained = Object.fromEntries(leaves.map(n => [n.id, ['p', 'q', 'r']]));
requests.push(
  ['overview with identified groups', {op: 'overview', graph: large, options: {communities: 0, groups: identified}, shownBy: true}],
  ['overview with compressed groups, ignored samples', {op: 'overview', graph: large, options: {communities: 0, groups: chained, compressGroups: true},
    start: {nodes: {gone1: {x: 0, y: 0, r: 4}, gone2: {x: 0, y: 0, r: 4}, gone3: {x: 0, y: 0, r: 4}}}, ignoredSamples: 1}],
  // #530: the containment mode divides a container above `split`, whatever the node budget.
  // #464: a node in two groups, its edges drawn at the reference with the deepest common group.
  ['overview with attributed reference edges', {op: 'overview', graph: large, options: {communities: 0, referenceEdges: 'attributed',
    groups: Object.fromEntries(Object.entries(identified).map(([id, path], i) => [id, i % 3 === 0 ? [path, ['shared']] : path]))}, shownBy: true}],
  // #1042: routes around the discs, also for the references.
  ['overview with edge routes', {op: 'overview', graph: large, options: {communities: 0, groups: identified, edgeRoutes: 'detour'}, edgeIds: true}],
  ['overview with edge routes, attributed references, 4 threads', {op: 'overview', graph: large, options: {communities: 0, referenceEdges: 'attributed', edgeRoutes: 'detour',
    groups: Object.fromEntries(Object.entries(identified).map(([id, path], i) => [id, i % 3 === 0 ? [path, ['shared']] : path]))}, threads: 4}],
  ['overview in the containment mode', {op: 'overview', graph: large, options: {containment: {split: 40}}, nodeBudget: 40}],
);
// Lens parent rows (#908): host containers that are not nodes of the graph.
const flat = {...large, nodes: large.nodes.map(n => ({...n, parentId: null}))};
const hostContainers = [['hostA', null, 'Host A'], ['hostB', null, 'Host B'], ['hostA1', 'hostA', 'Host A one']];
const hostRows = {nodes: flat.nodes.map((n, i) => [n.id, i % 7 === 0 ? null : ['hostA1', 'hostA', 'hostB'][i % 3]]), containers: hostContainers};
requests.push(
  ['overview with a lens of parent rows', {op: 'overview', graph: flat, options: {communities: 0}, lenses: {rows: {parents: hostRows}}, lens: 'rows', shownBy: true}],
  ['overview with a lens of parent rows beside parentId', {op: 'overview', graph: large, options: {communities: 0}, lenses: {rows: {parents: hostRows}}, lens: 'rows'}],
);
// Lenses (#356, ADR 0034): a request that registers two and shows one.
requests.push(
  ['overview with a lens', {op: 'overview', graph: large, options: {communities: 0}, lenses: {identified: {groups: identified}, chained: {groups: chained, options: {compressGroups: true}}}, lens: 'identified', shownBy: true}],
  ['overview with a lens cut to depth 1', {op: 'overview', graph: large, options: {communities: 0}, lenses: {deep: {groups: Object.fromEntries(leaves.map((n, i) => [n.id, [`d${i % 3}`, `e${i % 5}`]])), depth: 1}}, lens: 'deep'}],
  ['overview switching a lens with a focus', {op: 'overview', graph: large, options: {communities: 0}, lenses: {identified: {groups: identified}, chained: {groups: chained, options: {compressGroups: true}}}, lens: 'chained',
    start: {nodes: fromA, carry: true}, focus: leaves[0].id}],
);
// A lens with a subgraph (ADR 0050 step 1, #657, provisional): the members of a subtree seed and an ordered, bounded expansion
// (the degree and the id order decide, so every platform takes the same members), then the same lens with a node-kind filter.
const subgraphRoot = [...containers].find(c => typeof c === 'string');
requests.push(
  ['overview with a lens over a subgraph', {op: 'overview', graph: large, options: {communities: 0}, lens: 'sub',
    lenses: {sub: {subgraph: {seeds: {subtree: subgraphRoot}, expand: {hops: 2, order: {by: 'degree', dir: 'desc'}, limit: 40}}}}}],
  ['overview with a lens over a subgraph by node kind', {op: 'overview', graph: large, options: {communities: 0}, lens: 'sub',
    lenses: {sub: {subgraph: {seeds: {subtree: subgraphRoot, depth: 1}, expand: {hops: 1, nodeKinds: [leaves[0].kind]}}}}}],
);
// Multiple membership (#376): every third leaf is also in a second group, drawn as a reference.
const shared = Object.fromEntries(leaves.map((n, i) => [n.id, i % 3 === 0 ? [[`s${i % 2}`], [`s${(i + 1) % 2}`, 'x']] : [`s${i % 2}`]]));
requests.push(
  ['overview with multiple membership', {op: 'overview', graph: large, options: {communities: 0}, lenses: {shared: {groups: shared}}, lens: 'shared', shownBy: true, threads: 4}],
);
// The long form of a view that changed its source graph (#195), read against the view as imported: its digest is found
// again by writing the bookmark's decisions into that graph, with the same answer natively and in WASM.
const ask = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
const reshaped = ask({op: 'shape', snapshot: abstract, nodeId: abstract.sourceGraph.nodes[0].id, shape: 'circle',
  expectedRevision: abstract.revision, expectedLayoutVersion: abstract.layoutVersion}).snapshot;
const long = {version: 1, digest: ask({op: 'digest', snapshot: reshaped}).digest, intent: ask({op: 'intent', snapshot: reshaped}).intent};
const reread = {op: 'readBookmark', snapshot: abstract, bookmark: long};
if (ask(reread).sameSource !== true) { console.error('readBookmark: a changed view is not the same source'); process.exit(1); }
requests.push(['readBookmark, long form of a changed view', reread]);
// The memory estimate (ADR 0024, C3) is per target by design (type sizes differ between 64-bit builds and wasm32): native
// and WASM must agree on what it measures (the operation, the view it lays out, the source, the jobs, the model), and
// with `--digest` the native answer's hash compares the native platforms with each other.
const sizesOnly = (answer) => {
  if (!answer.ok) return answer;
  const {bytes: _bytes, parts: _parts, target: _target, source: {heap: _heap, ...source}, ...rest} = answer.estimate;
  return {ok: true, estimate: {...rest, source}};
};
const at = {snapshot: abstract, expectedRevision: abstract.revision, expectedLayoutVersion: abstract.layoutVersion};
const container = abstract.collapsedIds.find((id) => abstract.graph.nodes.some((n) => n.id === id));
requests.push(
  ['estimate import', {op: 'estimate', request: {op: 'import', graph: graph('benchmarks/datasets/cloud-architecture.json'), limit: 100}}, sizesOnly],
  ['estimate toggle', {op: 'estimate', request: {op: 'toggle', nodeId: container, ...at}}, sizesOnly],
  ['estimate refine, 4 threads', {op: 'estimate', request: {op: 'refine', threads: 4, workBudget: 8, ...at}}, sizesOnly],
  ['estimate overview', {op: 'estimate', request: {op: 'overview', graph: large}}, sizesOnly],
  // #912: the estimate from counts is integer arithmetic, so native and WASM answer byte for byte (no per-target normalizer).
  ['estimate from counts', {op: 'estimate', counts: {nodes: 180000, edges: 400000, columns: 3, lenses: 2, idBytes: 22}}],
  ['estimate from counts, refused', {op: 'estimate', counts: {nodes: 10, unknown: 1}}],
);
const digest = process.argv.includes('--digest');
let differ = 0;
for (const [name, request, perTarget] of requests) {
  const compared = perTarget ?? ((answer) => answer);
  const body = JSON.stringify(request);
  const nativeText = execFileSync(native, {input: body, maxBuffer: 1 << 30}).toString().trim();
  const nativeAnswer = JSON.parse(nativeText);
  const a = JSON.stringify(nativeAnswer);
  let same = JSON.stringify(compared(nativeAnswer)) === JSON.stringify(compared(run(request)));
  if (node) {
    // Byte for byte: the native Node module's text against the WASM module's text; a per-target answer (the estimate)
    // against the native command's text, a 64-bit build like the module.
    const n = await node.text(body);
    const expected = perTarget ? nativeText : wasmText.run(body);
    if (n !== expected) { same = false; console.error(`native Node module and ${perTarget ? 'native command' : 'WASM'} differ: ${name}`); }
  }
  if (!same) differ++;
  const hash = createHash('sha256').update(a).digest('hex').slice(0, 16);
  console.log(`${same ? 'same     ' : 'DIFFERENT'} ${name}${digest ? `  ${hash}` : ''}`);
}
let nodeSessionsDiffer = 0;
if (node) {
  // Sessions (ADR 0019 step 3) in the native Node module and in WASM: the same requests, the same answer texts. `memory` is
  // not among them: its estimate counts sizes of Rust types, which differ between 64-bit and 32-bit (WASM) targets; it is
  // compared with the native `layout-command --sessions` below instead.
  // `writes: 'inPlace'`: WASM and layout-command sessions write in place where the paths of #528 take a write; a default (`copy`)
  // store session copies instead and holds another form, so its `memory` would differ (#1081); the default is checked below.
  const session = await node.openSession({writes: 'inPlace'});
  const handle = wasmText.open();
  const organic = graph('benchmarks/datasets/organic-100.json');
  const mixed = graph('benchmarks/datasets/mixed-layouts.json');
  // A request that the engine must refuse (the same bytes everywhere, and `ok: false`).
  const refused = new Set();
  const refusal = request => { refused.add(request); return request; };
  // #836 (provisional): an overlay held by the session, its real edges and payload, an overlay in pieces and a refresh to a newer
  // revision (a demand is not `ok`: those requests are the refused ones).
  const overlayScript = () => {
    const call = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
    const n = (id, parentId) => ({id, kind: 'k', label: `label ${id}`, ...(parentId ? {parentId} : {})});
    const model = {nodes: [n('A'), n('a1', 'A'), n('a2', 'A'), n('B')], edges: [
      {id: 'e1', kind: 'c', source: 'a1', target: 'B'}, {id: 'e2', kind: 'c', source: 'B', target: 'a2'}, {id: 'e3', kind: 'c', source: 'a1', target: 'a2'}]};
    const boxes = model.nodes.map((m, i) => ({id: m.id, ...(m.parentId ? {parentId: m.parentId} : {}), x: 11.5 * i, y: 3.25 * i, width: 40, height: 18}));
    const links = [{source: 'A', target: 'B', count: 1}, {source: 'B', target: 'A', count: 1}, {source: 'a1', target: 'a2', count: 1}];
    const at = (revision, shift = 0) => ({revision, nodes: boxes.map(b => ({...b, x: b.x + shift})), links});
    const blocks = (revision, ids, payload) => call({op: 'referenceBlocks', graph: model, revision, ...(payload ? {payload} : {}),
      demands: [{on: 'adjacency', ids, direction: 'both', ...(payload ? {payload: true} : {})}]}).blocks;
    const payload = {nodes: {A: {owner: 'team-a', tags: ['x']}, a1: {owner: 'team-1'}}};
    const roots = ['A', 'B'], all = ['A', 'B', 'a1', 'a2'];
    const two = at(2, 5);
    const items = two.nodes.length;
    return [
      refusal({op: 'openOverlay', open: true, overlay: at(1), revision: 1}),
      {op: 'openOverlay', blocks: blocks(1, roots), round: 1},
      refusal({op: 'openOverlay', expand: ['A'], realEdges: true}),
      {op: 'openOverlay', expand: ['A'], realEdges: true, blocks: blocks(1, ['a1', 'a2']), round: 1},
      refusal({op: 'openOverlay', withPayload: true}),
      {op: 'openOverlay', withPayload: true, blocks: blocks(1, all, payload), round: 1},
      refusal({op: 'overlayPiece', revision: 2, cursor: 3, nodes: []}),
      {op: 'overlayPiece', revision: 2, cursor: 0, nodes: two.nodes.slice(0, 2)},
      refusal({op: 'overlayPiece', revision: 2, cursor: 0, nodes: []}),
      refusal({op: 'overlayPiece', revision: 3, cursor: 2, nodes: []}),
      {op: 'overlayPiece', revision: 2, cursor: 2, nodes: two.nodes.slice(2), links: two.links, done: true},
      refusal({op: 'overlayPiece', revision: 2, cursor: 0, nodes: []}),
      refusal({op: 'refreshOverlay', overlay: at(3, 9), revision: 3}),
      refusal({op: 'openOverlay', blocks: blocks(2, all), round: 1}),
      {op: 'openOverlay', blocks: blocks(3, all), round: 1},
      refusal({op: 'refreshOverlay', overlay: at(1)}),
      refusal({op: 'openOverlay', revision: 1}),
      {op: 'openOverlay', realEdges: true, expand: ['A']},
    ];
  };
  const script = [
    {op: 'import', graph: mixed, limit: 200},
    // #723: `start` on an import is not built for sessions: refused by name, the session unchanged.
    refusal({op: 'import', graph: mixed, limit: 200, start: {nodes: {}}}),
    {op: 'direction', direction: 'lr'},
    {op: 'toggle', nodeId: mixed.nodes.find(n => mixed.nodes.some(m => m.parentId === n.id)).id},
    {op: 'scene'},
    {op: 'columns'},
    // #727: a toggle that keeps the places, a set of containers in one request, and the same refused as stale.
    {op: 'toggle', containers: 'all', to: 'collapsed'},
    {op: 'toggle', containers: {depth: 0}, to: 'expanded', start: {carry: true}},
    refusal({op: 'toggle', containers: 'all', to: 'collapsed', expectedLayoutVersion: 9999}),
    // #726: the lens view of the session's graph (groups by kind), and a toggle of one of its groups that keeps the places.
    {op: 'lens', lens: {grouping: [{by: 'kind'}], render: {strategy: 'layered', as: 'containers'}}},
    {op: 'lens', toggle: `kind:${mixed.nodes[0].kind}`, start: {carry: true}},
    {op: 'lens', containers: 'all', to: 'expanded', start: {carry: true}},
    {op: 'lens', lens: {grouping: [{by: 'kind'}], render: {strategy: 'layered', as: 'lanes'}}, start: {carry: true}},
    // An import ends the lens view although it starts the revision again at 0: the toggle of the old view is refused.
    {op: 'import', graph: mixed, limit: 200},
    refusal({op: 'lens', toggle: `kind:${mixed.nodes[0].kind}`, revision: 0, lensVersion: 1}),
    {op: 'payload', set: {nodes: {[mixed.nodes[0].id]: {tag: 'x'}}}},
    {op: 'details', nodeId: mixed.nodes[0].id},
    // #277: a new revision of the session's graph (one node added, one edge) with new properties, applied as one change.
    {op: 'diff', graph: {...mixed, nodes: [...mixed.nodes, {id: 'revision-added', kind: mixed.nodes[0].kind, label: 'added', parentId: null}],
      edges: [...mixed.edges, {id: 'revision-edge', kind: 'added', source: 'revision-added', target: mixed.nodes[0].id}]},
      payload: {nodes: {[mixed.nodes[0].id]: {tag: 'x', extra: 1}}}, apply: true},
    {op: 'changesSince', sequence: 0},
    // #886: the marks since the second import (revision 1: it cleared the log, so 0 is no longer held; one node and one edge
    // added, properties changed), and a revision the log does not have.
    {op: 'changesSince', sequence: 1, marks: true},
    refusal({op: 'changesSince', sequence: 987654, marks: true}),
    // #592: the rows with content hashes (the hash is the same on every platform), a page, its cursor refused after a write,
    // and the rows that differ from a base of one wrong hash and one row the session lacks.
    {op: 'exportRows', limit: 7},
    {op: 'diffRows', limit: 7, base: {hashVersion: 1, rows: [{kind: 'node', id: mixed.nodes[0].id, hash: '0'.repeat(32)}, {kind: 'edge', id: 'gone', hash: '1'.repeat(32)}]}},
    refusal({op: 'diffRows', base: null, limit: 1, cursor: 'r1.0.0.n.stale'}),
    // #588 S2: rows as the body of a `change` (an add with properties, a change, a remove), and a row it refuses.
    {op: 'rowsToChange', rows: [
      {op: 'add', kind: 'node', id: 'rtc-new', hash: '2'.repeat(32), row: {id: 'rtc-new', kind: mixed.nodes[0].kind, label: 'new', parentId: null, properties: {k: 1}}},
      {op: 'change', kind: 'node', id: mixed.nodes[0].id, hash: '3'.repeat(32), from: '4'.repeat(32), row: {id: mixed.nodes[0].id, kind: mixed.nodes[0].kind, label: 'relabelled', parentId: null}},
      {op: 'remove', kind: 'edge', id: mixed.edges[0].id, hash: '5'.repeat(32)}]},
    refusal({op: 'rowsToChange', rows: [{op: 'add', kind: 'node', id: 'no-row'}]}),
    {op: 'export'},
    {op: 'overview', graph: organic},
    // #241: a new graph with `start: {}` continues from the session's own places by id; edge ids in the answer.
    {op: 'overview', graph: {...organic, nodes: [...organic.nodes, {id: 'extra', kind: organic.nodes[0].kind, label: 'extra', parentId: null}]}, start: {}, edgeIds: true},
    {op: 'intent'},
    // #294: two deferred patches (no layout, no scene), the state, then one layout for both and its scene.
    {op: 'patch', layout: 'defer', patch: {nodes: [{id: 'deferred-1', kind: mixed.nodes[0].kind, label: 'd1', parentId: null}]}},
    {op: 'patch', layout: 'defer', patch: {nodes: [{id: 'deferred-2', kind: mixed.nodes[0].kind, label: 'd2', parentId: null}],
      edges: [{id: 'deferred-edge', kind: 'added', source: 'deferred-1', target: 'deferred-2'}]}},
    {op: 'layout', compute: false},
    {op: 'layout'},
    // #528: deferred writes in place on a session with communities (a write, `changeNodes`, a `change` with a payload, a refusal),
    // then the layout of all of them.
    {op: 'import', graph: (() => {
      const nodes = [];
      const edges = [];
      for (let p = 0; p < 3; p++) {
        nodes.push({id: `ip${p}`, kind: 'package', label: `ip${p}`});
        for (let f = 0; f < 2; f++) {
          nodes.push({id: `ip${p}f${f}`, kind: 'file', label: `f${f}`, parentId: `ip${p}`});
          for (let s = 0; s < 4; s++) {
            nodes.push({id: `ip${p}f${f}s${s}`, kind: 'fn', label: `s${s}`, parentId: `ip${p}f${f}`});
            if (s > 0) edges.push({id: `ie${p}${f}${s}`, kind: 'calls', source: `ip${p}f${f}s${s}`, target: `ip${p}f${f}s${s - 1}`});
          }
        }
      }
      edges.push({id: 'ie-x', kind: 'calls', source: 'ip0f0s0', target: 'ip2f1s3'}, {id: 'ie-u', kind: 'calls', source: 'ip1f0s0', target: null});
      return {nodes, edges};
    })(), limit: 100, scene: false, options: {communities: 20, levelOfDetail: {depth: 1}, liftEdges: true}},
    {op: 'patch', layout: 'now', scene: false, patch: {nodes: [{id: 'ip-warm', kind: 'fn', label: 'warm', parentId: 'ip0f0'}]}},
    {op: 'patch', layout: 'defer', patch: {nodes: [{id: 'ip-a', kind: 'fn', label: 'a', parentId: 'ip1f0'}, {id: 'ip-b', kind: 'fn', label: 'b', parentId: 'ip1f0'}],
      edges: [{id: 'ip-e1', kind: 'calls', source: 'ip-a', target: 'ip-b'}, {id: 'ip-e2', kind: 'calls', source: 'ip-b', target: 'ip-a'}, {id: 'ip-e3', kind: 'calls', source: 'ip-a', target: 'ip-a'},
        {id: 'ip-e4', kind: 'calls', source: 'ip-a', target: 'ip2f1'}, {id: 'ip-e5', kind: 'calls', source: 'ip-b', target: null}]}},
    {op: 'patch', layout: 'defer', patch: {changeNodes: [{id: 'ip-a', label: 'renamed', kind: 'method'}]}},
    {op: 'change', layout: 'defer', scene: false, patch: {nodes: [{id: 'ip-c', kind: 'fn', label: 'c', parentId: 'ip2f0'}]}, payload: {set: {nodes: {'ip-c': {owner: 'ann'}}}}},
    // #528 slice 1: the writes after the first `payload` stay in place (the id tables follow the edit), with ids the graph lacks at first.
    {op: 'payload', set: {nodes: {'ip-d': {owner: 'bob'}, 'ip-ghost': {owner: 'cy'}}, edges: {'ip-e7': {w: 1}}}},
    {op: 'patch', layout: 'defer', patch: {nodes: [{id: 'ip-d', kind: 'fn', label: 'd', parentId: 'ip2f0'}], edges: [{id: 'ip-e7', kind: 'calls', source: 'ip-d', target: 'ip-c'}]}},
    {op: 'change', layout: 'defer', scene: false, patch: {nodes: [{id: 'ip-f', kind: 'fn', label: 'f', parentId: 'ip2f0'}]}, payload: {set: {nodes: {'ip-f': {owner: 'dee'}}}}},
    {op: 'content', nodeIds: ['ip-c', 'ip-d', 'ip-f'], edgeIds: ['ip-e7']},
    refusal({op: 'patch', layout: 'defer', patch: {nodes: [{id: 'ip-a', kind: 'fn', label: 'twice', parentId: 'ip1f0'}]}}),
    refusal({op: 'patch', layout: 'defer', patch: {edges: [{id: 'ip-e6', kind: 'calls', source: 'ip-a', target: 'ip-nobody'}]}}),
    {op: 'layout'},
    // #528 slice 2: a flat session (no communities) takes deferred writes in place, as many as the stretch holds (the chunked state used to
    // start with the fifth), with cycles, self-loops, parallel and unresolved edges and a payload between; then the layout.
    {op: 'import', graph: {
      nodes: ['fa', 'fb', 'fc'].map(id => ({id, kind: 'fn', label: id, parentId: null})),
      edges: [{id: 'fe1', kind: 'calls', source: 'fa', target: 'fb'}, {id: 'fe2', kind: 'calls', source: 'fb', target: 'fc'}],
    }, limit: 100, scene: false, options: {levelOfDetail: {depth: 1}}},
    {op: 'patch', layout: 'now', scene: false, patch: {nodes: [{id: 'fwarm', kind: 'fn', label: 'warm', parentId: 'fa'}]}},
    ...Array.from({length: 7}, (_, k) => ({op: 'patch', layout: 'defer', scene: false, patch: {
      nodes: [{id: `fn${k}`, kind: 'fn', label: `n${k}`, parentId: k % 2 ? 'fb' : 'fa'}],
      edges: [{id: `fx${k}`, kind: 'calls', source: `fn${k}`, target: k ? `fn${k - 1}` : 'fc'}, {id: `fs${k}`, kind: 'calls', source: `fn${k}`, target: `fn${k}`},
        {id: `fu${k}`, kind: 'calls', source: `fn${k}`, target: null}]}})),
    {op: 'payload', set: {nodes: {fn3: {owner: 'ann'}}}},
    {op: 'patch', layout: 'defer', scene: false, patch: {changeNodes: [{id: 'fn3', label: 'renamed'}], edges: [{id: 'fxx', kind: 'calls', source: 'fa', target: 'fb'}]}},
    refusal({op: 'patch', layout: 'defer', scene: false, patch: {nodes: [{id: 'fn1', kind: 'fn', label: 'twice'}]}}),
    {op: 'layout'},
    // #1046: removals in place on a flat session (and the same graph with communities that no container needs): edges, a leaf with edges,
    // a subtree, a container and its member, the symbols of a file one by one, a payload between, refusals, a removal together with a
    // write (the copying path's); the layout, and the content. (The Node session of this script is opened `writes: 'inPlace'`, as WASM and layout-command write; a `copy`
    // session holds the form of the copying path after deferred writes, so its `memory` differs (#1081, `writes` in the answer), checked below.)
    ...[0, 40].flatMap(communities => [
      {op: 'import', graph: (() => {
        const nodes = [];
        const edges = [];
        for (let p = 0; p < 4; p++) {
          nodes.push({id: `rp${p}`, kind: 'package', label: `rp${p}`});
          for (let f = 0; f < 2; f++) {
            nodes.push({id: `rp${p}f${f}`, kind: 'file', label: `f${f}`, parentId: `rp${p}`});
            for (let s = 0; s < 4; s++) {
              nodes.push({id: `rp${p}f${f}s${s}`, kind: 'fn', label: `s${s}`, parentId: `rp${p}f${f}`});
              if (s > 0) edges.push({id: `re${p}${f}${s}`, kind: 'calls', source: `rp${p}f${f}s${s}`, target: `rp${p}f${f}s${s - 1}`});
            }
          }
        }
        edges.push({id: 're-x', kind: 'calls', source: 'rp0f0s0', target: 'rp3f1s3'}, {id: 're-u', kind: 'calls', source: 'rp1f0s0', target: null});
        return {nodes, edges};
      })(), limit: 100, scene: false, options: {communities, levelOfDetail: {depth: 1}}},
      {op: 'patch', layout: 'now', scene: false, patch: {nodes: [{id: 'rw', kind: 'fn', label: 'warm', parentId: 'rp0f0'}]}},
      {op: 'payload', set: {nodes: {rw: {owner: 'ann'}, rp1f1s1: {owner: 'bob'}, 'r-ghost': {owner: 'cy'}}, edges: {'re-x': {w: 1}, re111: {w: 2}}}},
      {op: 'patch', layout: 'defer', scene: false, patch: {nodes: [{id: 'ra', kind: 'fn', label: 'a', parentId: 'rp1f0'}, {id: 'rb', kind: 'fn', label: 'b', parentId: 'rp1f0'}],
        edges: [{id: 'rx1', kind: 'calls', source: 'ra', target: 'rb'}, {id: 'rx2', kind: 'calls', source: 'rb', target: 'ra'}, {id: 'rx3', kind: 'calls', source: 'ra', target: 'ra'},
          {id: 'rx4', kind: 'calls', source: 'ra', target: 'rb'}, {id: 'rx5', kind: 'calls', source: 'rb', target: null}]}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['rx1', 'rx3']}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['rb']}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['rp2f0s1'], removeEdges: ['re-x']}},
      {op: 'change', layout: 'defer', scene: false, patch: {removeNodes: ['rp1f1s1']}, payload: {set: {nodes: {rp1f1s2: {owner: 'dee'}}}}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['rp0f0']}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['rp2', 'rp2f1']}},
      ...[0, 1, 2, 3].map(s => ({op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: [`rp3f0s${s}`]}})),
      {op: 'patch', layout: 'defer', scene: false, patch: {nodes: [{id: 'rp3f0s0', kind: 'fn', label: 'again', parentId: 'rp3f0'}], edges: [{id: 're-x', kind: 'calls', source: 'rp3f0s0', target: 'rp3f1s0'}]}},
      refusal({op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['r-nobody']}}),
      refusal({op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['rx1']}}),
      refusal({op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['rp3'], removeEdges: ['r-nobody']}}),
      {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['rp3f1s0'], nodes: [{id: 'rp3f1s0', kind: 'fn', label: 'back', parentId: 'rp3f1'}]}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['re312']}},
      // #528: `changeEdges` (weight, kind, new ends) and memberships in the same in-place patch, and refusals.
      {op: 'patch', layout: 'defer', scene: false, patch: {changeEdges: [{id: 're101', weight: 4, kind: 'uses'}, {id: 're102', source: 'rp3f1s2', target: 'rp3f1s2'}],
        memberships: {dimensions: [{id: 'team', groups: [{id: 'g', members: ['rp3f1s2', 'r-ghost']}]}]}}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['re103'], changeEdges: [{id: 're101', weight: null}], removeMemberships: [{dimension: 'team'}]}},
      refusal({op: 'patch', layout: 'defer', scene: false, patch: {changeEdges: [{id: 're101', target: 'r-nobody'}]}}),
      refusal({op: 'patch', layout: 'defer', scene: false, patch: {changeEdges: [{id: 're101', kind: 'x'}], removeMemberships: [{dimension: 'team'}]}}),
      {op: 'content', nodeIds: ['rp1f1s2', 'rp3f1s3'], edgeIds: ['re-x']},
      {op: 'layout'},
      {op: 'exportRows', limit: 1000},
    ]),
    // #528: writes beside communities (27 packages in three groups of nine, the top level divided): removals, a mixed group and changed
    // edges inside one package (in place, the labels of the communities counted again), a link between packages (the copying path's).
    {op: 'import', graph: (() => {
      const nodes = [];
      const edges = [];
      for (let p = 0; p < 27; p++) {
        nodes.push({id: `cp${p}`, kind: 'package', label: `cp${p}`});
        for (let s = 0; s < 4; s++) {
          nodes.push({id: `cp${p}s${s}`, kind: 'fn', label: `cp${p}s${s}`, parentId: `cp${p}`});
          if (s > 0) edges.push({id: `ce${p}-${s}`, kind: 'calls', source: `cp${p}s${s - 1}`, target: `cp${p}s${s}`});
        }
        for (let k = 1; k <= 4; k++) edges.push({id: `cf${p}-${k}`, kind: 'calls', source: `cp${p}s0`, target: `cp${p - p % 9 + (p % 9 + k) % 9}s0`});
      }
      return {nodes, edges};
    })(), limit: 1000, scene: false, options: {communities: 12, levelOfDetail: {depth: 1}, liftEdges: true}},
    {op: 'patch', layout: 'now', scene: false, patch: {changeNodes: [{id: 'cp0s0', label: 'warm'}]}},
    {op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['ce1-1']}},
    {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['cp2s3']}},
    {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['cp3s3'], nodes: [{id: 'cg', kind: 'fn', label: 'g', parentId: 'cp3'}],
      edges: [{id: 'cg1', kind: 'calls', source: 'cg', target: 'cp3s0'}], changeNodes: [{id: 'cp3s1', label: 'renamed'}]}},
    {op: 'patch', layout: 'defer', scene: false, patch: {changeEdges: [{id: 'cg1', weight: 90}, {id: 'ce4-1', target: 'cp4s3'}]}},
    {op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['cf0-1']}},
    {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['cg']}},
    {op: 'layout'},
    {op: 'exportRows', limit: 1000},
    // ADR 0057 D5 (provisional): the row kinds `membership` and `unresolvedEdge` behind `kinds`, on a small graph with memberships and
    // unresolved edges that the session keeps (`openEnds`): the export, a diff against a base of hashes, pairs as a change, a
    // group the session does not declare and an unresolved edge (both `expressible: false`), a kind that is not asked for or not built.
    {op: 'import', graph: {
      nodes: ['a', 'b', 'c', 'd'].map(id => ({id, kind: 'fn', label: id, parentId: null})),
      edges: [{id: 'e1', kind: 'calls', source: 'a', target: 'b'}, {id: 'loop', kind: 'calls', source: 'c', target: 'c'},
        {id: 'par1', kind: 'calls', source: 'a', target: 'b'}, {id: 'par2', kind: 'calls', source: 'a', target: 'b'},
        {id: 'u-null', kind: 'calls', source: 'a', target: null}, {id: 'u-gone', kind: 'calls', source: 'b', target: 'zz'}],
      memberships: {dimensions: [{id: 'zone', label: 'Zone', groups: [{id: 'z1', members: ['a', 'b', 'ghost']}, {id: 'z2', members: ['c']}]}]}},
      limit: 100, scene: false, options: {appearance: {openEnds: 'unresolved'}}},
    {op: 'exportRows', limit: 4, kinds: ['node', 'edge', 'membership', 'unresolvedEdge']},
    {op: 'exportRows', kinds: ['membership']},
    {op: 'exportRows', limit: 100, kinds: ['unresolvedEdge']},
    {op: 'diffRows', limit: 100, kinds: ['membership', 'unresolvedEdge'], base: {hashVersion: 1, rows: [
      {kind: 'membership', id: 'zone\u0000z1\u0000a', hash: '0'.repeat(32)}, {kind: 'membership', id: 'zone\u0000z9\u0000x', hash: '1'.repeat(32)},
      {kind: 'unresolvedEdge', id: 'u-null', hash: '2'.repeat(32)}, {kind: 'unresolvedEdge', id: 'u-old', hash: '3'.repeat(32)}]}},
    refusal({op: 'diffRows', base: {hashVersion: 1, rows: [{kind: 'membership', id: 'zone\u0000z1\u0000a', hash: '0'.repeat(32)}]}}),
    refusal({op: 'exportRows', kinds: ['graph']}),
    {op: 'rowsToChange', rows: [
      {op: 'add', kind: 'membership', id: 'zone\u0000z2\u0000d', hash: '4'.repeat(32), row: {dimension: 'zone', group: 'z2', node: 'd'}},
      {op: 'remove', kind: 'membership', id: 'zone\u0000z1\u0000ghost', hash: '5'.repeat(32)}]},
    {op: 'change', patch: {memberships: {dimensions: [{id: 'zone', groups: [{id: 'z2', members: ['c', 'd']}]}]}}, layout: 'defer'},
    {op: 'exportRows', kinds: ['membership']},
    refusal({op: 'rowsToChange', rows: [{op: 'add', kind: 'membership', id: 'zone\u0000z9\u0000a', hash: '6'.repeat(32), row: {}}]}),
    refusal({op: 'rowsToChange', rows: [{op: 'add', kind: 'unresolvedEdge', id: 'u-null', hash: '7'.repeat(32), row: {}}]}),
    {op: 'patch', layout: 'defer', patch: {edges: [{id: 'late', kind: 'calls', source: 'a', target: null}]}},
    refusal({op: 'exportRows', kinds: ['unresolvedEdge']}),
    {op: 'scene'},
    ...overlayScript(),
  ];
  let sessionDiffer = 0;
  for (const request of script) {
    const body = JSON.stringify(request);
    const mine = await session.text(body);
    if ((JSON.parse(mine).ok === true) === refused.has(request)) { sessionDiffer++; console.error(`session request failed: ${request.op}: ${mine.slice(0, 200)}`); }
    if (mine !== wasmText.session(handle, body)) {
      sessionDiffer++;
      console.error(`native Node module and WASM differ in a session: ${request.op}`);
    }
  }
  // The session's memory estimate, against the native binary's session of the same requests (the module's own heap count,
  // `heapBytes` and `heapPeakBytes`, is the adapter's and left out).
  const hostFields = text => text.replace(/,"heapBytes":\d+/, '').replace(/,"heapPeakBytes":\d+/, '').replace(/,"writes":"\w+"/, '');
  const memory = hostFields(await session.text('{"op":"memory"}'));
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request})), {session: 1, request: {op: 'memory'}}];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').at(-1);
  if (memory !== binary) { sessionDiffer++; console.error('native Node module and layout-command differ in a session: memory'); }
  await session.close();
  // #1081: `memory` right after a stretch of in-place writes (additions, removals), where a fresh import does not hide it: a Node session
  // opened with `writes: 'inPlace'` holds what `layout-command`'s session does, and the default (`copy`) session says it does not (`writes`).
  {
    const stretch = [
      {op: 'import', graph: {nodes: ['fa', 'fb', 'fc'].map(id => ({id, kind: 'fn', label: id, parentId: null})),
        edges: [{id: 'fe1', kind: 'calls', source: 'fa', target: 'fb'}, {id: 'fe2', kind: 'calls', source: 'fb', target: 'fc'}]}, limit: 100, scene: false, options: {levelOfDetail: {depth: 1}}},
      {op: 'patch', layout: 'now', scene: false, patch: {nodes: [{id: 'fwarm', kind: 'fn', label: 'warm', parentId: 'fa'}]}},
      ...Array.from({length: 7}, (_, k) => ({op: 'patch', layout: 'defer', scene: false, patch: {nodes: [{id: `fn${k}`, kind: 'fn', label: `n${k}`, parentId: k % 2 ? 'fb' : 'fa'}],
        edges: [{id: `fx${k}`, kind: 'calls', source: `fn${k}`, target: k ? `fn${k - 1}` : 'fc'}, {id: `fs${k}`, kind: 'calls', source: `fn${k}`, target: `fn${k}`}]}})),
      {op: 'patch', layout: 'defer', scene: false, patch: {removeEdges: ['fx3']}},
      {op: 'patch', layout: 'defer', scene: false, patch: {removeNodes: ['fn5']}},
    ];
    const memoryAfter = async writes => {
      const s = await node.openSession(writes ? {writes} : undefined);
      for (const request of stretch) await s.text(JSON.stringify(request));
      const text = await s.text('{"op":"memory"}');
      await s.close();
      return text;
    };
    const stretchLines = [{session: 'open'}, ...stretch.map(request => ({session: 1, request})), {session: 1, request: {op: 'memory'}}];
    const reference = execFileSync(native, ['--sessions'], {input: stretchLines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30}).toString().trim().split('\n').at(-1);
    const inPlace = await memoryAfter('inPlace');
    if (!inPlace.includes('"writes":"inPlace"') || hostFields(inPlace) !== reference) { sessionDiffer++; console.error('native Node module (writes: inPlace) and layout-command differ after in-place writes: memory'); }
    if (!(await memoryAfter()).includes('"writes":"copy"')) { sessionDiffer++; console.error('native Node module: the default session does not say writes: copy in memory'); }
  }
  wasmText.close(handle);
  nodeSessionsDiffer = sessionDiffer;
  console.error(`native Node module: ${requests.length} requests and ${script.length} session requests compared with WASM byte for byte (memory with layout-command), ${sessionDiffer ? 'DIFFERENT' : 'same'}`);
}
// The canonical view descriptor and its `viewKey` (#367): equal views give equal keys on every platform. The same steps on a source
// with views in the WASM engine (and, with --node, in the native module) must give the same answers, and the final key is pinned:
// a hash computed in u64 over canonical bytes, so a platform that computes another one breaks this line.
const PINNED_VIEW_KEY = 'a593f9388e2891a9';
let viewsDiffer = 0;
{
  const small = graph('examples/fixtures/small.json');
  const topLevel = small.nodes.find(n => small.nodes.some(m => m.parentId === n.id))?.id ?? small.nodes[0].id;
  const script = async source => {
    const out = [];
    const view = await source.openView({limit: 100, options: {direction: 'tb'}});
    const strip = ({scene, ...rest}) => rest;
    out.push(strip(view.opened));
    out.push(strip(await view.run({op: 'toggle', nodeId: topLevel})));
    out.push(strip(await view.run({op: 'direction', direction: 'lr'})));
    const described = await view.descriptor({selection: {nodeId: small.nodes[0].id}});
    out.push(described);
    const rebuilt = await source.openView({descriptor: described.descriptor, viewKey: described.viewKey});
    out.push(strip(rebuilt.opened));
    out.push(await rebuilt.run({op: 'scene'}));
    out.push(strip(await source.openView({viewKey: described.viewKey})));
    out.push(await source.openView({viewKey: '0000000000000000'}));
    await view.close();
    await rebuilt.close();
    await source.close();
    return {out, key: described.viewKey};
  };
  const here = await script(run.openSource(small, {id: 'small'}));
  let there = null;
  if (node) there = await script(await node.openSource(small, {id: 'small'}));
  const same = (!there || JSON.stringify(here.out) === JSON.stringify(there.out)) && here.key === PINNED_VIEW_KEY;
  if (!same) { viewsDiffer = 1; console.error(`view descriptor: key ${here.key}${there ? ` (native module ${there.key})` : ''}, pinned ${PINNED_VIEW_KEY}`); }
  console.log(`${same ? 'same     ' : 'DIFFERENT'} view descriptor and viewKey${digest ? `  ${here.key}` : ''}`);
}
// The batch writer (#497, ADR 0041 b2) in a session: begin, writes, commit, abort, a stale begin, a refused write and the bulk
// property patch. Every answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with --node,
// in the native Node module (the net change, the revision and the change-log numbers are part of the answers).
let batchDiffer = 0;
{
  const mixed = graph('benchmarks/datasets/mixed-layouts.json');
  const [first, second] = mixed.nodes;
  const script = [
    {op: 'import', graph: mixed, limit: 200, scene: false},
    {op: 'payload', set: {nodes: {[first.id]: {tag: 'x', meta: {a: 1, b: 2}}}}},
    {op: 'batch', action: 'begin'},
    {op: 'batch', action: 'write', patch: {nodes: [{id: 'batch-1', kind: first.kind, label: 'b1', parentId: null}],
      edges: [{id: 'batch-edge', kind: 'added', source: 'batch-1', target: first.id}]}, payload: {nodes: {'batch-1': {owner: 'p', n: 1}}}},
    {op: 'batch', action: 'write', payload: {nodes: {[first.id]: {tag: null, meta: {b: null, c: 3}}, 'batch-1': {n: 2}}, edges: {e1: {w: 1}}}},
    {op: 'batch', action: 'write', patch: {changeNodes: [{id: second.id, label: 'renamed by batch'}], removeEdges: ['e1']}},
    {op: 'batch', action: 'write', patch: {removeNodes: ['no-such-node']}},
    {op: 'patch', patch: {removeEdges: ['e2']}},
    {op: 'batch', action: 'commit', scene: false},
    {op: 'batch', action: 'begin', expectedRevision: 0},
    {op: 'batch', action: 'begin'},
    {op: 'batch', action: 'write', patch: {removeNodes: ['batch-1']}},
    {op: 'batch', action: 'abort'},
    {op: 'batch', action: 'commit'},
    {op: 'batch', action: 'begin'},
    {op: 'batch', action: 'commit', scene: false},
    {op: 'batch', action: 'properties', merge: {nodes: {[second.id]: {p: [1, 2]}}}},
    {op: 'details', nodeId: first.id, scene: false},
    {op: 'details', nodeId: 'batch-1', scene: false},
    {op: 'changesSince', sequence: 0},
    {op: 'changesSince', sequence: 0, marks: true},
    {op: 'export'},
    {op: 'scene'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const committed = JSON.parse(wasmAnswers[8]);
  if (committed.ok !== true || committed.batch?.committed !== true) { batchDiffer++; console.error(`batch: the commit did not apply: ${wasmAnswers[8].slice(0, 200)}`); }
  script.forEach((request, i) => {
    const tag = `${request.op}${request.action ? ` ${request.action}` : ''} #${i}`;
    const where = other => { let k = 0; while (other[k] === wasmAnswers[i][k]) k++; return ` at byte ${k}: ${JSON.stringify(other.slice(Math.max(0, k - 40), k + 60))} against ${JSON.stringify(wasmAnswers[i].slice(Math.max(0, k - 40), k + 60))}`; };
    if (binary[i] !== wasmAnswers[i]) { batchDiffer++; console.error(`batch session: native command and WASM differ: ${tag}${where(binary[i])}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { batchDiffer++; console.error(`batch session: native Node module and WASM differ: ${tag}${where(viaNode[i])}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${batchDiffer ? 'DIFFERENT' : 'same     '} batch session (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The fold (ADR 0054, S1, provisional) of a chunked session: deferred writes start the chunked source (the sixth), removals leave
// tombstones, `fold` removes them and publishes the next revision; the answers before and after, the recommendation of a fold and the
// reads of the folded session must be the same bytes in WASM (serial) and in the native `layout-command --sessions` and, with --node,
// in the native Node module.
let foldDiffer = 0;
{
  const nodes = Array.from({length: 3000}, (_, i) => ({id: `n${i}`, kind: `k${i % 5}`, label: `node ${i}`, ...(i % 10 ? {parentId: `n${i - i % 10}`} : {})}));
  const edges = Array.from({length: 4000}, (_, e) => ({id: `e${e}`, kind: 'calls', source: `n${(e * 7) % 3000}`, target: `n${((e * 7) % 3000 + 1 + e % 9) % 3000}`}));
  const write = patch => ({op: 'patch', patch, layout: 'defer', scene: false});
  const script = [
    {op: 'import', graph: {nodes, edges}, limit: 3000, layout: 'defer', scene: false, options: {levelOfDetail: {depth: 0}}},
    {op: 'layout', scene: false},
    // (writes the in-place paths of #528, #1046 and #1220 decline: a move below a node of the same patch, which only the
    // copying path judges; the chunks start after four of these. The in-place paths do not start chunks, and the Node module's
    // sessions write by copy, so a write they take here would leave the Node module and the other hosts with different folds)
    ...[1, 2, 3, 4, 5].map(t => write({removeEdges: [`e${100 + t}`], changeNodes: [{id: `n${201 + t * 10}`, parentId: `z${t}`}], nodes: [{id: `z${t}`, kind: 'k1', label: `z${t}`, parentId: 'n0'}]})),
    write({nodes: [{id: 'x0', kind: 'k1', label: 'x0', parentId: 'n0'}], edges: [{id: 'xe0', kind: 'uses', source: 'x0', target: 'n7'}]}),
    write({removeNodes: ['n1503', 'n2507'], removeEdges: ['e5', 'e3000']}),
    {op: 'fold', expectedRevision: 0},
    {op: 'fold'},
    {op: 'fold', compact: true},
    write({changeNodes: [{id: 'n9', label: 'after the fold'}]}),
    {op: 'fold'},
    write({removeNodes: ['x0']}),
    {op: 'fold', compact: true},
    {op: 'find', query: 'node 15', scene: false},
    {op: 'details', nodeId: 'n9', scene: false},
    {op: 'exportRows', limit: 100000},
    {op: 'fold'},
    {op: 'changesSince', sequence: 0},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const folded = wasmAnswers.map(a => JSON.parse(a)).filter((a, i) => script[i].op === 'fold' && a.folded === true);
  if (folded.length !== 4 || folded[0].fold.tombstones < 4 || folded[0].fold.tombstonesRemoved !== 0 || folded[1].fold.tombstonesRemoved < 4) { foldDiffer++; console.error(`fold: the folds did not apply: ${folded.length}`); }
  script.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { foldDiffer++; console.error(`fold session: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { foldDiffer++; console.error(`fold session: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${foldDiffer ? 'DIFFERENT' : 'same     '} fold session (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Writes by index with `layout: "now"` (ADR 0054, S2, provisional): changes of nodes (label, kind, a move) and edges (kind, weight,
// ends), removed edges and a removed subtree, one request each, then reads. Every answer text must be the same bytes in WASM, in the
// native `layout-command --sessions` and, with --node, in the native Node module; refused writes are in the script and are named.
let nowDiffer = 0;
{
  const nodes = [{id: 'a', kind: 'dir', label: 'a'}, {id: 'b', kind: 'dir', label: 'b'}];
  const edges = [];
  for (let i = 0; i < 40; i++) {
    nodes.push({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: i % 2 ? 'b' : 'a'});
    if (i) edges.push({id: `e${i}`, kind: 'calls', source: `n${i - 1}`, target: `n${i}`});
  }
  edges.push({id: 'loop', kind: 'calls', source: 'n3', target: 'n3'}, {id: 'par', kind: 'calls', source: 'n3', target: 'n4'});
  const now = patch => ({op: 'patch', patch, layout: 'now', scene: false});
  const script = [
    {op: 'import', graph: {nodes, edges}, limit: 1000, layout: 'now', scene: false, options: {communities: 8}},
    now({changeNodes: [{id: 'n7', label: 'renamed'}, {id: 'n8', kind: 'method'}]}),
    now({changeEdges: [{id: 'e10', weight: 5}, {id: 'e11', kind: 'owns'}]}),
    now({changeNodes: [{id: 'n9', parentId: 'b'}], changeEdges: [{id: 'e20', source: 'n1', target: 'n30'}]}),
    now({changeNodes: [{id: 'nope', label: 'x'}]}),
    now({changeEdges: [{id: 'e3', weight: 0}]}),
    now({removeEdges: ['e25', 'par']}),
    now({removeNodes: ['n14', 'n15'], nodes: [{id: 'x3', kind: 'fn', label: 'x3'}]}),
    {op: 'digest'},
    {op: 'exportRows', limit: 10000},
    {op: 'find', query: 'renamed', scene: false},
    {op: 'layout', scene: false},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const parsed = wasmAnswers.map(a => JSON.parse(a));
  const refused = parsed.filter((a, i) => a.ok === false && script[i].op === 'patch').map(a => a.error);
  if (refused.length !== 2 || !refused[0].includes('Unknown node: nope') || !refused[1].includes('Edge weight must be at least 1: e3') || parsed.filter((a, i) => !a.ok && script[i].op !== 'patch').length) { nowDiffer++; console.error(`now session: the writes did not apply or were not refused by name: ${JSON.stringify(refused)} ${JSON.stringify(parsed.map((a, i) => a.ok ? null : [i, a.error]).filter(Boolean))}`); }
  script.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { nowDiffer++; console.error(`now session: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { nowDiffer++; console.error(`now session: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${nowDiffer ? 'DIFFERENT' : 'same     '} now-path session (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The force simulation (ADR 0060, #888, provisional): `start`, steps of different sizes with a drag (pin and reheat), a release, a
// refused call, `rest` (the finish: the answer is the next snapshot, with its scene), `stop` after it (refused: the rest ended it). Every answer text (the frames, so every coordinate) must be the same bytes in WASM, in the native
// `layout-command --sessions` and, with --node, in the native Node module. The digest covers every answer, so every frame.
let simulateDiffer = 0;
// Once with the default (orthogonal) routes and once with straight routes (#1086: `rest` was refused for them).
for (const straight of [false, true]) {
  const nodes = [];
  const edges = [];
  for (let i = 0; i < 24; i++) {
    nodes.push({id: `n${String(i).padStart(2, '0')}`, kind: 'fn', label: `n${i}`});
    edges.push({id: `e${i}`, kind: 'calls', source: `n${String(i).padStart(2, '0')}`, target: `n${String((i + 1) % 24).padStart(2, '0')}`});
  }
  edges.push({id: 'loop', kind: 'calls', source: 'n03', target: 'n03'}, {id: 'par', kind: 'calls', source: 'n01', target: 'n02'}, {id: 'chord', kind: 'calls', source: 'n00', target: 'n12'});
  const step = (steps, inputs) => ({op: 'simulate', action: 'step', id: 1, steps, ...(inputs ? {inputs} : {})});
  const script = [
    {op: 'import', graph: {nodes, edges, defaultStrategy: 'organic', ...(straight ? {defaultRouting: 'straight'} : {})}, limit: 100, scene: false},
    {op: 'simulate', action: 'start'},
    step(1), step(9), step(10), step(10), step(10), step(10),
    step(10, [{atStep: 60, pin: {node: 'n05', x: 400, y: -120}}, {atStep: 60, reheat: 0.5}]),
    step(10), step(10, [{atStep: 80, release: 'n05'}]), step(10), step(10),
    ...Array.from({length: 16}, () => step(10)),
    {op: 'simulate', action: 'step', id: 1, steps: 1000},
    {op: 'simulate', action: 'step', id: 9, steps: 1},
    {op: 'simulate', action: 'rest', id: 1},
    {op: 'simulate', action: 'stop', id: 1},
    {op: 'simulate', action: 'step', id: 1, steps: 1},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const parsed = wasmAnswers.map(a => JSON.parse(a));
  const errors = parsed.map(a => (a.ok ? null : a.error));
  const expected = [...Array(29).fill(null), 'tooManySteps', 'unknownSimulation', null, 'unknownSimulation', 'unknownSimulation'];
  if (JSON.stringify(errors) !== JSON.stringify(expected)) { simulateDiffer++; console.error(`simulate session (straight ${straight}): the answers are not the expected ones: ${JSON.stringify(errors)}`); }
  if (parsed[2].step !== 1 || parsed[7].step !== 50 || parsed[28].step !== 260 || !parsed[31].rest || parsed[31].action !== 'rest') { simulateDiffer++; console.error('simulate session: the frames are at other steps than expected'); }
  script.forEach((request, i) => {
    const tag = `${request.op} ${request.action || ''} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { simulateDiffer++; console.error(`simulate session: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { simulateDiffer++; console.error(`simulate session: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${simulateDiffer ? 'DIFFERENT' : 'same     '} simulation session${straight ? ' with straight routes' : ''} (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Held revisions (ADR 0057, D1 and D4, provisional): `hold`, reads and a `diffRows` that name it, `release`, a key that is gone, an
// over-budget hold. Every answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the
// native Node module (whose store gets the same budget of two revisions). The keys are made by the first run and replayed.
let heldDiffer = 0;
{
  const nodes = Array.from({length: 8}, (_, i) => ({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: null}));
  const edges = Array.from({length: 7}, (_, i) => ({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${i + 1}`}));
  const add = k => ({op: 'patch', scene: false, layout: 'now', patch: {nodes: [{id: `x${k}`, kind: 'fn', label: `x${k}`, parentId: null}], edges: [{id: `ex${k}`, kind: 'calls', source: 'n1', target: `x${k}`}]}});
  const script = [];
  const answers = [];
  const handle = wasmText.open();
  const send = request => {
    script.push(request);
    answers.push(wasmText.session(handle, JSON.stringify(request)));
    return JSON.parse(answers.at(-1));
  };
  send({op: 'import', graph: {nodes, edges}, limit: 100, scene: false});
  const before = send({op: 'hold', nowMs: 1000});
  send({op: 'holdBudget', count: 2});
  const exported = send({op: 'exportRows', limit: 100});
  const held = send({op: 'hold', nowMs: 1000});
  send(add(1));
  send(add(2));
  const key = held.hold;
  send({op: 'exportRows', limit: 4, hold: key, nowMs: 2000});
  send({op: 'neighbourhood', nodeId: 'n1', hops: 1, direction: 'both', hold: key, nowMs: 3000});
  send({op: 'diffRows', limit: 100, base: {hold: key}, nowMs: 3000});
  send({op: 'diffRows', limit: 100, base: {hashVersion: 1, rows: exported.rows.map(({kind, id, hash}) => ({kind, id, hash}))}});
  send({op: 'hold', nowMs: 3000});
  send({op: 'hold', nowMs: 3000});
  send({op: 'release', hold: key, nowMs: 4000});
  send({op: 'exportRows', hold: key, nowMs: 5000});
  send({op: 'diffRows', base: {hold: key}, nowMs: 5000});
  send({op: 'exportRows', hold: 'h1.1.0.0.99.1', nowMs: 5000});
  // A byte budget over 4 GiB is a budget (`u64` end to end; `usize` is 32 bits in WASM): not unlimited there.
  send({op: 'release', hold: JSON.parse(answers[11]).hold, nowMs: 6000});
  send({op: 'holdBudget', count: 1, bytes: 5 * 2 ** 30});
  send({op: 'hold', nowMs: 6000});
  send({op: 'hold', nowMs: 6000});
  // D3: the row hashes of a held revision are cached; cold and warm reads are the same bytes (and the base list's).
  const heldAt = JSON.parse(answers[19]).hold;
  send({op: 'exportRows', limit: 100, hold: heldAt, nowMs: 7000});
  send({op: 'exportRows', limit: 100, hold: heldAt, nowMs: 7000});
  send({op: 'diffRows', limit: 100, base: {hold: heldAt}, nowMs: 7000});
  send({op: 'diffRows', limit: 100, base: {hold: heldAt}, nowMs: 7000});
  wasmText.close(handle);
  const checks = [
    [before.ok === false && before.error === 'overBudget', 'a hold under the default budget is not refused'],
    [held.ok === true && /^h1\.\d+\.\d+\.\d+\.\d+\.\d+$/.test(key), 'the hold has no key'],
    [JSON.parse(answers[7]).rows.length === 4 && JSON.parse(answers[7]).revision === exported.revision, 'a read of the hold is not at its revision'],
    [JSON.parse(answers[9]).rows.length === 4 && answers[9] === answers[10], 'the held base differs from the base list'],
    [JSON.parse(answers[11]).ok === true && JSON.parse(answers[12]).error === 'overBudget', 'the third revision was not refused'],
    [JSON.parse(answers[13]).released === true, 'the release failed'],
    [['released', 'released', 'restarted'].every((reason, i) => JSON.parse(answers[14 + i]).error === 'gone' && JSON.parse(answers[14 + i]).reason === reason), 'a key that is gone was not refused as gone'],
    [JSON.parse(answers[19]).ok === true && JSON.parse(answers[20]).error === 'overBudget' && JSON.parse(answers[20]).budgetBytes === 5 * 2 ** 30, 'a budget of 5 GiB was not kept as one'],
    [answers[21] === answers[22] && answers[23] === answers[24] && JSON.parse(answers[21]).rows.length === 19 && JSON.parse(answers[23]).ok === true, 'cold and warm reads of a held revision differ'],
  ];
  for (const [ok, why] of checks) if (!ok) { heldDiffer++; console.error(`held revisions: ${why}`); if (process.env.DEBUG_HELD) answers.slice(16).forEach((a, i) => console.error(i + 16, a.slice(0, 300))); }
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    node.setRevisionBudget({count: 0});
    const session = await node.openSession();
    for (const request of script) {
      if (request.op === 'holdBudget') node.setRevisionBudget({count: 2});
      viaNode.push(await session.text(JSON.stringify(request)));
    }
    await session.close();
    node.setRevisionBudget({count: 0});
  }
  script.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    if (binary[i] !== answers[i]) { heldDiffer++; console.error(`held revisions: native command and WASM differ: ${tag}`); }
    // The module's store counts the revisions it keeps for reads beside the holds, so its `hold` answers (the numbers of an
    // over-budget one) are its own; everything else is the same bytes. The steps from #17 on (a 5 GiB budget and the cache's cold and
    // warm reads) need a hold that the module's store, with its own budget, may have refused: WASM and the native command only.
    if (node && i < 17 && viaNode[i] !== answers[i] && request.op !== 'hold' && request.op !== 'holdBudget') { heldDiffer++; console.error(`held revisions: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${heldDiffer ? 'DIFFERENT' : 'same     '} held revisions (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// An overview on a session loaded from a snapshot needs no graph (#905, provisional): the answer is the one of a session sent the graph,
// and the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
let recordDiffer = 0;
{
  const nodes = [{id: 'a', kind: 'dir', label: 'a'}];
  const edges = [];
  for (let i = 0; i < 30; i++) {
    nodes.push({id: `n${i}`, kind: 'fn', label: `n${i}`, parentId: 'a'});
    edges.push({id: `e${i}`, kind: 'calls', source: `n${i}`, target: `n${(i * 7 + 1) % 30}`});
  }
  const g = {nodes, edges};
  const overviews = [{op: 'overview'}, {op: 'overview', start: {nodes: {n1: {x: 3, y: 4, r: 5}}}}, {op: 'overview', lenses: {flat: {options: {communities: 0}}}, lens: 'flat'}];
  const make = wasmText.open();
  wasmText.session(make, JSON.stringify({op: 'import', graph: g, limit: 1000, scene: false}));
  const snapshot = JSON.parse(wasmText.session(make, JSON.stringify({op: 'export'}))).snapshot;
  wasmText.close(make);
  const script = [{op: 'load', snapshot, scene: false}, ...overviews];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const fresh = wasmText.open();
  const expected = wasmText.session(fresh, JSON.stringify({...overviews[0], graph: g}));
  wasmText.close(fresh);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  if (wasmAnswers[1] !== expected) { recordDiffer++; console.error('record session: the overview differs from the one sent the graph'); }
  script.forEach((request, i) => {
    if (binary[i] !== wasmAnswers[i]) { recordDiffer++; console.error(`record session: native command and WASM differ: ${request.op} #${i}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { recordDiffer++; console.error(`record session: native Node module and WASM differ: ${request.op} #${i}`); }
  });
  if (!wasmAnswers.every(a => JSON.parse(a).ok)) { recordDiffer++; console.error('record session: a request was refused: ' + wasmAnswers.map(a => a.slice(0, 160)).join(' / ')); }
  console.log(`${recordDiffer ? 'DIFFERENT' : 'same     '} overview on a loaded snapshot (${script.length} requests)`);
}
// The build buffer (#588, ADR 0045, provisional) in a session: begin, batches (edges before their ends, a retried batch, a gap, a
// batch over the budget, a read refused on the open buffer), seal, and the rows of the result. Every answer text must be the
// same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
let buildDiffer = 0;
{
  const mixed = graph('benchmarks/datasets/mixed-layouts.json');
  const half = Math.floor(mixed.nodes.length / 2);
  const batches = [{seq: 0, edges: mixed.edges}, {seq: 1, nodes: mixed.nodes.slice(0, half)}, {seq: 2, nodes: mixed.nodes.slice(half)}];
  // The first build of a session is number 1, the second 2 (`buildId`).
  const append = (batch, buildId = 2) => ({op: 'build', action: 'append', buildId, ...batch});
  const script = [
    {op: 'build', action: 'begin', budget: {bytes: 2000}},
    append(batches[0], 1),
    {op: 'build', action: 'abort', buildId: 1},
    {op: 'build', action: 'begin'},
    append(batches[0]),
    append(batches[0]),
    append({...batches[2], seq: 2}),
    {op: 'scene'},
    append(batches[1]),
    append(batches[2]),
    // A refused seal (a limit the import refuses) leaves the buffer open; a late request of the aborted build is refused.
    {op: 'build', action: 'seal', limit: 0, buildId: 2},
    append(batches[0], 1),
    {op: 'build', action: 'seal', limit: 200, scene: false, buildId: 2},
    {op: 'exportRows', limit: 7},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const expect = (i, check, what) => { if (!check(JSON.parse(wasmAnswers[i]))) { buildDiffer++; console.error(`build: ${what}: ${wasmAnswers[i].slice(0, 200)}`); } };
  expect(1, a => a.error === 'tooLarge' && a.scope === 'build', 'the batch over the budget was not refused');
  expect(5, a => a.ok === true && a.build?.duplicate === true, 'the retried batch was not taken once');
  expect(6, a => a.error === 'sequenceGap', 'the gap was not refused');
  expect(7, a => a.ok === false && /build is open/.test(a.error), 'a read was not refused on the open buffer');
  expect(10, a => a.ok === false && /View limit/.test(a.error), 'the seal with a bad limit was not refused');
  expect(11, a => a.ok === false && /Stale build id/.test(a.error), 'a request of the aborted build was not refused');
  expect(12, a => a.ok === true && a.build?.sealed === true, 'the seal did not apply');
  script.forEach((request, i) => {
    const tag = `${request.op}${request.action ? ` ${request.action}` : ''} #${i}`;
    const where = other => { let k = 0; while (other[k] === wasmAnswers[i][k]) k++; return ` at byte ${k}: ${JSON.stringify(other.slice(Math.max(0, k - 40), k + 60))} against ${JSON.stringify(wasmAnswers[i].slice(Math.max(0, k - 40), k + 60))}`; };
    if (binary[i] !== wasmAnswers[i]) { buildDiffer++; console.error(`build session: native command and WASM differ: ${tag}${where(binary[i])}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { buildDiffer++; console.error(`build session: native Node module and WASM differ: ${tag}${where(viaNode[i])}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${buildDiffer ? 'DIFFERENT' : 'same     '} build session (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Progress and the process-wide cap of the build buffer (#838, provisional): `status` and `limit`, and a batch over the process cap
// refused `tooLarge` with `scope: "process"`. The cap is process-wide, so the script lifts it again at its end. Every answer text must
// be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
{
  const many = Array.from({length: 120}, (_, i) => ({id: `cap-${i}`, kind: 'fn', label: `cap ${i}`, parentId: null}));
  const script = [
    {op: 'build', action: 'limit'},
    {op: 'build', action: 'begin'},
    {op: 'build', action: 'limit', processBytes: 3000},
    {op: 'build', action: 'append', buildId: 1, seq: 0, nodes: many},
    {op: 'build', action: 'append', buildId: 1, seq: 0, nodes: many.slice(0, 10)},
    {op: 'build', action: 'status', buildId: 1},
    {op: 'build', action: 'limit'},
    {op: 'build', action: 'limit', processBytes: 0},
    {op: 'build', action: 'limit', processBytes: null},
    {op: 'build', action: 'append', buildId: 1, seq: 1, nodes: many.slice(10)},
    {op: 'build', action: 'status', buildId: 1},
    {op: 'build', action: 'seal', buildId: 1, limit: 200, scene: false},
    {op: 'build', action: 'limit'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const expect = (i, check, what) => { if (!check(JSON.parse(wasmAnswers[i]))) { buildDiffer++; console.error(`build cap: ${what}: ${wasmAnswers[i].slice(0, 200)}`); } };
  expect(3, a => a.error === 'tooLarge' && a.scope === 'process' && a.cap === 3000 && a.held === 0, 'the batch over the process cap was not refused');
  expect(4, a => a.ok === true && a.build?.nodes === 10, 'a batch under the cap was refused');
  expect(5, a => a.ok === true && a.build?.next === 1, 'status did not answer the counters');
  expect(7, a => a.ok === false, 'a cap of 0 was not refused');
  expect(12, a => a.ok === true && a.build?.processBytes === null && a.build?.held === 0, 'the sealed build still counts');
  script.forEach((request, i) => {
    const tag = `build ${request.action} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { buildDiffer++; console.error(`build cap: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { buildDiffer++; console.error(`build cap: native Node module and WASM differ: ${tag}`); }
  });
  console.log(`${buildDiffer ? 'DIFFERENT' : 'same     '} build progress and process cap (${script.length} requests)`);
}
// The lookup index (#838, ADR 0045 I10, provisional) in a session: a build sealed with `index`, references that are ids, names and
// qualified names (repeated ones, an id that is also a name, absent ones, other case), a restricted `by`, a `limit` that cuts the
// matches and not the count, the index of an earlier state after a write (not asked), and the refusals. Every answer text must be
// the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
{
  const nodes = Array.from({length: 40}, (_, i) => ({id: i % 9 === 4 ? `run${i % 4}` : `lk-${i}`, kind: ['fn', 'type'][i % 2], label: `label ${i}`, parentId: null}));
  const named = {};
  nodes.forEach((n, i) => { named[n.id] = {nm: `run${i % 4}`, ...(i % 5 ? {qn: `pkg.m${i % 3}.f${i}`} : {})}; });
  const script = [
    {op: 'build', action: 'begin'},
    {op: 'build', action: 'append', buildId: 1, seq: 0, nodes, edges: [], payload: {nodes: named}},
    {op: 'build', action: 'seal', buildId: 1, limit: 100, scene: false, layout: 'defer', index: {name: 'payload:nm', qualified: 'payload:qn'}},
    {op: 'lookup', text: 'run1'},
    {op: 'lookup', text: 'run0'},
    {op: 'lookup', text: 'run0', by: ['name'], limit: 3},
    {op: 'lookup', text: 'pkg.m1.f1', by: ['qualifiedName']},
    {op: 'lookup', text: 'lk-3', by: ['id', 'name']},
    {op: 'lookup', text: 'RUN1'},
    {op: 'lookup', text: ''},
    {op: 'lookup', text: 'run1', by: ['label']},
    {op: 'closeIndex', source: 'self'},
    {op: 'payload', set: {nodes: {'lk-3': {nm: 'changed'}}}},
    {op: 'lookup', text: 'run1'},
    {op: 'import', graph: {nodes: [{id: 'solo', kind: 'fn', label: 'solo', parentId: null}], edges: []}, limit: 10, scene: false},
    {op: 'lookup', text: 'run1'},
    {op: 'build', action: 'begin'},
    {op: 'build', action: 'seal', buildId: 2, limit: 10, index: {name: 'title'}},
    {op: 'build', action: 'abort', buildId: 2},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const expect = (i, check, what) => { if (!check(JSON.parse(wasmAnswers[i]))) { buildDiffer++; console.error(`lookup: ${what}: ${wasmAnswers[i].slice(0, 200)}`); } };
  expect(2, a => a.ok === true && a.build?.index?.entries === 40, 'the seal did not make the index');
  expect(3, a => a.ok === true && a.count === a.ambiguity && a.count >= 10, 'a repeated name was not found in full');
  expect(5, a => a.ok === true && a.matches.length === 3 && a.truncated === true && a.count > 3, 'the limit cut the count');
  expect(8, a => a.ok === true && a.count === 0, 'another case matched');
  expect(9, a => a.ok === false, 'an empty text was not refused');
  expect(10, a => a.ok === false, 'a field that is not a key was not refused');
  expect(11, a => a.ok === false, 'the own index was closed');
  expect(13, a => a.ok === true && a.count === 0 && a.stale?.[0] === 'self', 'an index of an earlier state was asked');
  expect(15, a => a.ok === true && a.count === 0 && a.stale === undefined, 'an import did not end the index');
  expect(17, a => a.ok === false, 'a bad key specification was not refused');
  script.forEach((request, i) => {
    const tag = `${request.op}${request.action ? ` ${request.action}` : ''} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { buildDiffer++; console.error(`lookup: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { buildDiffer++; console.error(`lookup: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${buildDiffer ? 'DIFFERENT' : 'same     '} lookup index session (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The byte cap of a session (#590, provisional): the portable model must give the same figure and the same refusals on every
// platform, and a refusal changes nothing. Every answer text must be the same bytes in WASM, in the native `layout-command
// --sessions` and, with --node, in the native Node module. The cap is given on open natively and in band (`sessionLimit`) in WASM.
let capDiffer = 0;
{
  const mixed = graph('benchmarks/datasets/mixed-layouts.json');
  const [first, second] = mixed.nodes;
  const probe = wasmText.open();
  wasmText.session(probe, JSON.stringify({op: 'import', graph: mixed, limit: 200, scene: false}));
  const held = JSON.parse(wasmText.session(probe, '{"op":"sessionLimit"}')).bytes;
  wasmText.close(probe);
  const cap = held + 3000;
  const many = Array.from({length: 120}, (_, i) => ({id: `cap-${i}`, kind: first.kind, label: `cap ${i}`, parentId: null}));
  const script = [
    {op: 'import', graph: mixed, limit: 200, scene: false},
    {op: 'sessionLimit'},
    {op: 'export'},
    {op: 'patch', patch: {nodes: many}, scene: false},
    {op: 'patch', patch: {nodes: many, removeNodes: [second.id]}, scene: false},
    {op: 'patch', patch: {nodes: [{id: 'cap-ok', kind: first.kind, label: 'ok', parentId: null}]}, scene: false},
    {op: 'payload', set: {nodes: {[first.id]: {blob: 'x'.repeat(9000)}}}},
    {op: 'change', patch: {changeNodes: [{id: second.id, label: 'y'.repeat(9000)}]}, scene: false},
    {op: 'batch', action: 'begin'},
    {op: 'batch', action: 'write', payload: {nodes: {[first.id]: {n: 1}}}},
    {op: 'batch', action: 'write', payload: {nodes: {[first.id]: {blob: 'z'.repeat(9000)}}}},
    {op: 'batch', action: 'commit', scene: false},
    {op: 'sessionLimit', maxBytes: 10},
    {op: 'sessionLimit', maxBytes: 0},
    {op: 'changesSince', sequence: 0},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  wasmText.session(handle, JSON.stringify({op: 'sessionLimit', maxBytes: cap}));
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open', maxBytes: cap}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession({maxBytes: cap});
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const refused = wasmAnswers.filter(a => JSON.parse(a).error === 'tooLarge').length;
  if (refused < 5) { capDiffer++; console.error(`capped session: expected at least 5 tooLarge answers, got ${refused}`); }
  script.forEach((request, i) => {
    const tag = `${request.op}${request.action ? ` ${request.action}` : ''} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { capDiffer++; console.error(`capped session: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { capDiffer++; console.error(`capped session: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${capDiffer ? 'DIFFERENT' : 'same     '} capped session (${script.length} requests, ${refused} refusals)${digest ? `  ${hash}` : ''}`);
}
// A session on a scope (#448 step 2, provisional): the demand, the opening, the reads with their `completeness`, the export that
// carries the scope, and a restore. Every answer text must be the same bytes in WASM, in the native `layout-command --sessions`
// and, with --node, in the native Node module.
let scopeDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 2};
  let blocks = [];
  for (let round = 0; round < 8; round++) {
    const answer = nativeCall({op: 'openScope', scope, revision: 1, blocks, round});
    if (answer.ok) break;
    blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
  }
  const resolved = nativeCall({op: 'openScope', scope, revision: 1, blocks, round: 3});
  const cut = resolved.boundary[0];
  // Stage 8a of ADR 0044: a query that walks from a stub demands its adjacency; with the block it answers with its completeness.
  const stub = resolved.boundary.find(b => b.end === 'stub').other;
  const stubBlocks = nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: [{on: 'adjacency', ids: [stub]}]}).blocks;
  const frontierQuery = {op: 'query', query: `MATCH (n {id: '${stub}'})-[r]->(m) RETURN r.id, m.id ORDER BY r.id`, demand: {structure: true}, storeRevision: 1};
  // ADR 0044 addendum, the first page: a walk from the boundary stub with the most outgoing neighbours (more than `maxDemand: 1`, so
  // the page must cut), driven here by a probe session: the demand with its left-out set, the marked page, the next page by its cursor,
  // a cursor of another store revision (stale) and a token without its revision (an error). The script replays these requests.
  const outDegree = id => new Set(base.edges.filter(e => e.source === id && e.target && e.target !== id).map(e => e.target)).size;
  const pageStub = resolved.boundary.filter(b => b.end === 'stub').map(b => b.other).sort((x, y) => outDegree(y) - outDegree(x) || (x < y ? -1 : 1))[0];
  const pageQuery = {op: 'query', query: `MATCH (n {id: '${pageStub}'})-[*1..2]->(m) RETURN DISTINCT m.id ORDER BY m.id`, storeRevision: 1};
  const paged = {structure: true, maxDemand: 1, onTooLarge: 'page'};
  const pageRequests = [];
  const pageAnswers = [];
  {
    const probe = wasmText.open();
    wasmText.session(probe, JSON.stringify({op: 'openScope', open: true, scope, revision: 1, blocks, round: 3}));
    const drive = request => {
      pageRequests.push(request);
      const answer = JSON.parse(wasmText.session(probe, JSON.stringify(request)));
      pageAnswers.push(answer);
      return answer;
    };
    let pblocks = [];
    let demand = paged;
    let last;
    for (let round = 0; round < 40; round++) {
      last = drive({...pageQuery, demand, blocks: pblocks, round});
      if (last.error !== 'demand') break;
      if (last.demand.leftOut) demand = {...demand, leftOut: last.demand.leftOut};
      pblocks = [...pblocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: last.demand.blocks}).blocks];
    }
    const next = last.completeness?.page?.next;
    if (next) {
      drive({...pageQuery, demand: {...paged, after: {...next, storeRevision: 2}}, blocks: pblocks, round: 0});
      const {storeRevision, ...bare} = next;
      drive({...pageQuery, demand: {...paged, after: bare}, blocks: pblocks, round: 0});
      drive({...pageQuery, demand: {...paged, after: next}, blocks: pblocks, round: 0});
    }
    wasmText.close(probe);
  }
  // ADR 0052 (provisional), query continuation and the progress record: the same walk with `continuation: true`, driven by a probe
  // session: the first demand with its plan and token, the rows a store gives (a plain walk, `reachOracle`), the demand for the row
  // ids, the answer; a token of another revision and of another plan, rows out of order; and the host that loads blocks instead.
  // Every answer carries `progress`, so the records must be the same bytes in every engine.
  const walkRequests = [];
  {
    const probe = wasmText.open();
    wasmText.session(probe, JSON.stringify({op: 'openScope', open: true, scope, revision: 1, blocks, round: 3}));
    const drive = request => {
      walkRequests.push(request);
      return JSON.parse(wasmText.session(probe, JSON.stringify(request)));
    };
    const referenceOf = demands => nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands}).blocks;
    const opt = {structure: true, continuation: true};
    const first = drive({...pageQuery, demand: opt, round: 0});
    if (first.error !== 'demand' || first.demand.continue?.plan?.op !== 'reach') {
      scopeDiffer++;
      console.error(`scope session: the walk was not offered to the store (${pageStub}): ${JSON.stringify(first).slice(0, 300)}`);
    } else {
      const {token, plan} = first.demand.continue;
      const walked = reachOracle(base, plan);
      const continued = {token, rows: walked.rows, ran: {statements: 1, levels: walked.levels}};
      let answer = drive({...pageQuery, demand: opt, round: 1, continued});
      let loaded = [];
      for (let round = 2; round < 8 && answer.error === 'demand'; round++) {
        loaded = [...loaded, ...referenceOf(answer.demand.blocks)];
        answer = drive({...pageQuery, demand: opt, blocks: loaded, round, continued});
      }
      if (answer.ok !== true || answer.continuation?.used !== true || answer.progress?.phase !== 'done') {
        scopeDiffer++;
        console.error(`scope session: the continued walk did not answer (${pageStub}): ${JSON.stringify(answer).slice(0, 300)}`);
      }
      drive({...pageQuery, demand: opt, round: 1, continued: {...continued, token: {...token, storeRevision: 2}}});
      drive({...pageQuery, demand: opt, round: 1, continued: {...continued, token: {...token, p: '0000000000000000'}}});
      drive({...pageQuery, demand: opt, round: 1, continued: {...continued, rows: [...continued.rows].reverse()}});
      // The host without the capability: the blocks of every demand, the record of each.
      let plain = drive({...pageQuery, demand: opt, round: 0});
      let blocksOnly = [];
      for (let round = 1; round < 12 && plain.error === 'demand'; round++) {
        blocksOnly = [...blocksOnly, ...referenceOf(plain.demand.blocks)];
        plain = drive({...pageQuery, demand: opt, blocks: blocksOnly, round});
      }
      // A paged demand of a walk the store cannot run: the record of a page.
      drive({op: 'query', query: `MATCH (n {id: '${pageStub}'})-[*1..2]-(m) RETURN DISTINCT m.id ORDER BY m.id`, storeRevision: 1,
        demand: {...opt, maxDemand: 1, onTooLarge: 'page'}, round: 0});
    }
    wasmText.close(probe);
  }
  {
    const cut = pageAnswers.some(a => a.demand?.leftOut?.ids?.length > 0);
    const marked = pageAnswers.find(a => a.ok === true && a.completeness?.complete === false);
    const n = pageAnswers.length;
    if (!cut || !marked || !(marked.completeness.page?.left > 0) || pageAnswers[n - 3]?.error !== 'stale' || pageAnswers[n - 2]?.ok !== false || pageAnswers[n - 2]?.error === 'stale') {
      scopeDiffer++;
      console.error(`scope session: the first page did not cut, mark and refuse as expected (${pageStub}): ${JSON.stringify(pageAnswers.map(a => a.error ?? a.completeness?.complete)).slice(0, 300)}`);
    }
  }
  const script = [
    {op: 'openScope', open: true, scope, revision: 1, scene: false},
    {op: 'openScope', open: true, scope, revision: 1, blocks, round: 3},
    {op: 'details', nodeId: cut.member, scene: false},
    {op: 'neighbourhood', nodeId: cut.member, hops: 2},
    {op: 'neighbourhood', nodeId: anchor, hops: 0},
    {op: 'find', query: anchor},
    {op: 'trace', from: anchor, to: cut.member},
    // #844: a trace over a set of nodes (with a hop limit, over a budget, and refused).
    {op: 'trace', nodeIds: [anchor, cut.member]},
    {op: 'trace', nodeIds: [anchor, cut.member], hops: 2},
    {op: 'trace', nodeIds: [anchor, cut.member], maxSteps: 3, overBudget: 'answer'},
    {op: 'trace', nodeIds: [anchor]},
    {op: 'query', query: 'MATCH (n) RETURN count(n) AS n'},
    frontierQuery,
    {...frontierQuery, blocks: stubBlocks, round: 1},
    {...frontierQuery, blocks: stubBlocks.map(b => ({...b, revision: 2})), round: 1},
    ...pageRequests,
    ...walkRequests,
    {op: 'find', query: anchor, storeRevision: 2},
    {op: 'patch', patch: {removeNodes: [anchor]}, expectedRevision: 0},
    {op: 'batch', action: 'begin'},
    {op: 'add', sourceId: anchor, expectedRevision: 0},
    {op: 'payload', set: {nodes: {[anchor]: {k: 1}}}},
    {op: 'diff', graph: base, apply: true},
    {op: 'release', parts: ['content']},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
  const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'details', nodeId: cut.member, scene: false},
    {op: 'find', query: anchor}, {op: 'export'}];
  restore.forEach(request => wasmAnswers.push(wasmText.session(handle, JSON.stringify(request))));
  wasmText.close(handle);
  const all = [...script, ...restore];
  const lines = [{session: 'open'}, ...all.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of all) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const opened = JSON.parse(wasmAnswers[1]);
  if (opened.ok !== true || opened.completeness?.complete !== false || JSON.parse(wasmAnswers[2]).completeness?.openEnds < 1) { scopeDiffer++; console.error(`scope session: not flagged: ${wasmAnswers[1].slice(0, 200)}`); }
  const demandAt = script.indexOf(frontierQuery);
  const [asked, resolvedQuery, staleQuery] = [1, 2, 3].map(i => JSON.parse(wasmAnswers[demandAt + i - 1]));
  if (asked.error !== 'demand' || asked.demand?.blocks?.[0]?.ids?.[0] !== stub || resolvedQuery.ok !== true || resolvedQuery.completeness?.complete !== true || staleQuery.error !== 'stale') {
    scopeDiffer++; console.error(`scope session: the frontier query did not demand, resume and refuse a stale block as expected: ${wasmAnswers[demandAt].slice(0, 200)}`);
  }
  if (JSON.parse(wasmAnswers[wasmAnswers.length - 1]).snapshot?.partial?.storeRevision !== 1) { scopeDiffer++; console.error('scope session: the restored session lost its scope'); }
  all.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { scopeDiffer++; console.error(`scope session: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { scopeDiffer++; console.error(`scope session: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${scopeDiffer ? 'DIFFERENT' : 'same     '} scope session (${all.length} requests)${digest ? `  ${hash}` : ''}`);
}
// `lens` with `retain` on a scope session (#1218, provisional): the demand of the lens, the kept blocks, the same lens again, an
// eviction and the demand again. The same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native
// Node module.
let lensRetainDiffer = 0;
{
  const people = graph('examples/lens/people.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const load = demand => nativeCall({op: 'referenceBlocks', graph: people, revision: 1, demands: demand.blocks}).blocks;
  const scope = {kind: 'neighbourhood', anchors: [people.edges.find(e => e.kind === 'worksAt').source], hops: 0};
  const opening = [];
  for (let round = 0; round < 8; round++) {
    const answer = nativeCall({op: 'openScope', scope, revision: 1, blocks: opening, round});
    if (answer.ok) break;
    if (answer.error !== 'demand') { console.error(`lens retain openScope: ${answer.error}`); process.exit(1); }
    opening.push(...load(answer.demand));
  }
  const lens = {op: 'lens', lens: {grouping: [{by: {relation: 'worksAt', container: 'target'}}], render: {strategy: 'layered'}}, retain: true};
  const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening, scene: false};
  const demand = JSON.parse(execFileSync(native, ['--sessions'], {input: [{session: 'open'}, {session: 1, request: open}, {session: 1, request: lens}]
    .map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30}).toString().trim().split('\n').at(-1));
  if (demand.error !== 'demand') { console.error(`lens retain: no demand: ${demand.error}`); process.exit(1); }
  const script = [open, lens, {...lens, blocks: load(demand.demand), round: 1}, lens, {op: 'memory'}, {op: 'export'},
    {op: 'evictScope', keep: []}, lens];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const [, , kept, again, , , , back] = wasmAnswers.map(a => JSON.parse(a));
  if (!(kept.ok === true && kept.retained?.nodes > 0 && again.ok === true && !again.retained && back.error === 'demand')) {
    lensRetainDiffer++; console.error(`lens retain: not kept, not reused or not released: ${wasmAnswers[2].slice(0, 200)}`);
  }
  script.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    // `memory` holds figures of the host (heap), compared elsewhere.
    if (request.op === 'memory') return;
    if (binary[i] !== wasmAnswers[i]) { lensRetainDiffer++; console.error(`lens retain: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { lensRetainDiffer++; console.error(`lens retain: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.filter((_, i) => script[i].op !== 'memory').join('\n')).digest('hex').slice(0, 16);
  console.log(`${lensRetainDiffer ? 'DIFFERENT' : 'same     '} lens retain on a scope session (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The default of a large scope (#693, ADR 0051 section 6, provisional): a subtree of 1,641 members opened with no options (lifted edges
// and a budget by default, `scopeDefault` in the answer), with a budget of its own, with both named off, and one of 411 members (no
// default). Every answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the
// native Node module; the first answer must say that the default applied and the scene must hold closed containers.
let scopeDefaultDiffer = 0;
{
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const tree = (modules, per) => {
    const nodes = [{id: 'root', kind: 'k', label: 'root'}];
    const edges = [];
    for (let m = 0; m < modules; m++) {
      nodes.push({id: `m${m}`, kind: 'k', label: `m${m}`, parentId: 'root'});
      for (let l = 0; l < per; l++) {
        nodes.push({id: `m${m}l${l}`, kind: 'k', label: `m${m}l${l}`, parentId: `m${m}`});
        if (l > 0) edges.push({id: `c${m}_${l}`, kind: 'calls', source: `m${m}l${l - 1}`, target: `m${m}l${l}`});
      }
      const next = (m + 1) % modules;
      edges.push({id: `x${m}`, kind: 'calls', source: `m${m}l0`, target: `m${next}l1`}, {id: `y${m}`, kind: 'calls', source: `m${m}l0`, target: `m${next}l1`});
    }
    edges.push({id: 'loop', kind: 'calls', source: 'm0l0', target: 'm0l0'}, {id: 'back', kind: 'calls', source: 'm1l1', target: 'm0l0'});
    return {nodes, edges};
  };
  const scope = {kind: 'subtree', root: 'root'};
  const blocksFor = (base, revision = 1) => {
    let blocks = [];
    for (let round = 0; round < 40; round++) {
      const answer = nativeCall({op: 'openScope', scope, revision, blocks, round});
      if (answer.ok) return {blocks, round};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const large = blocksFor(tree(40, 40));
  const small = blocksFor(tree(10, 40));
  const large2 = blocksFor(tree(40, 40), 2);
  const expand = (extra = {}) => ({op: 'expandScope', moreDepth: 1, scene: false, blocks: large.blocks, round: large.round, ...extra});
  const refresh = (extra = {}) => ({op: 'refreshScope', storeRevision: 2, scene: false, blocks: large2.blocks, round: large2.round, ...extra});
  const open = (b, extra = {}) => ({op: 'openScope', open: true, scope, revision: 1, blocks: b.blocks, round: b.round, layout: 'defer', scene: false, ...extra});
  const script = [
    open(large), {op: 'scene'},
    open(large, {options: {levelOfDetail: {nodes: 300}}}), {op: 'scene'},
    open(large, {options: {liftEdges: false, levelOfDetail: null}}), {op: 'scene'},
    open(small), {op: 'scene'},
    // expandScope and refreshScope across the threshold: the default by the resulting member count, and an explicit choice that wins.
    open(large, {scope: {...scope, depth: 1}}), expand(), {op: 'scene'},
    open(large, {scope: {...scope, depth: 1}}), expand({options: {liftEdges: false, levelOfDetail: null}}), {op: 'scene'},
    open(small), refresh(), {op: 'scene'},
    // The choices of the session travel through a fresh re-import: an explicit off at the opening, and another option of the session.
    open(large, {options: {liftEdges: false, levelOfDetail: null}}), refresh({layout: 'fresh'}), {op: 'scene'},
    open(small, {options: {selfLoopClearance: 7}}), refresh(), {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const [first, firstScene, own, , off, offScene, below, , , expanded, expandedScene, , expandedOff, , , refreshed, , , keptOff, keptOffScene, , crossed, exported] = wasmAnswers.slice(0, 23).map(text => JSON.parse(text));
  const closed = scene => scene.scene.nodes.filter(n => n.collapsed).length;
  if (first.scopeDefault?.liftEdges !== true || first.scopeDefault?.nodes !== 1500 || closed(firstScene) < 1
    || own.scopeDefault?.nodes !== undefined || off.scopeDefault !== undefined || closed(offScene) !== 0 || below.scopeDefault !== undefined
    || expanded.scopeDefault?.members !== 1641 || closed(expandedScene) < 1 || expandedOff.ok !== true || expandedOff.scopeDefault !== undefined
    || refreshed.scopeDefault?.members !== 1641
    || keptOff.ok !== true || keptOff.scopeDefault !== undefined || closed(keptOffScene) !== 0
    || crossed.scopeDefault?.members !== 1641 || exported.snapshot?.options?.selfLoopClearance !== 7) {
    scopeDefaultDiffer++; console.error(`scope default: not as expected: ${JSON.stringify(first.scopeDefault)} ${closed(firstScene)}`);
  }
  script.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { scopeDefaultDiffer++; console.error(`scope default: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { scopeDefaultDiffer++; console.error(`scope default: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${scopeDefaultDiffer ? 'DIFFERENT' : 'same     '} scope default (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Open ends in the scene of a scope session (#447 step 3, provisional): the scene with `appearance.openEnds` (at the level `all`: the stubs as nodes, `scene.stubs`
// and their bounds, from the layout of the members and the stubs) after the opening, after a collapse, after a restore, and the stateless
// `scene` of the exported snapshot. Every answer text must be the same bytes in WASM, in the native `layout-command --sessions`
// and, with --node, in the native Node module.
let openEndsDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 2};
  let blocks = [];
  for (let round = 0; round < 8; round++) {
    const answer = nativeCall({op: 'openScope', scope, revision: 1, blocks, round});
    if (answer.ok) break;
    blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
  }
  const options = {appearance: {openEnds: 'all'}};
  const script = [
    {op: 'openScope', open: true, scope, revision: 1, blocks, round: 3, options},
    {op: 'scene'},
    {op: 'direction', direction: 'tb'},
    {op: 'scene'},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
  const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'scene'}, {op: 'scene', snapshot: exported.snapshot}];
  restore.forEach(request => wasmAnswers.push(wasmText.session(handle, JSON.stringify(request))));
  wasmText.close(handle);
  const all = [...script, ...restore];
  const lines = [{session: 'open'}, ...all.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of all) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const ends = answer => { const scene = JSON.parse(answer).scene; return (scene?.stubs ?? []).map(id => [id, scene.nodes.find(n => n.id === id)?.bounds]); };
  const opened = JSON.parse(wasmAnswers[0]);
  const cut = (opened.stubs ?? []).length;
  if (opened.ok !== true || !cut || ends(wasmAnswers[0]).length !== cut) { openEndsDiffer++; console.error(`open ends: the opening does not draw its ${cut} stubs: ${wasmAnswers[0].slice(0, 200)}`); }
  if (JSON.stringify(ends(wasmAnswers[1])) !== JSON.stringify(ends(wasmAnswers[0]))) { openEndsDiffer++; console.error('open ends: the scene differs from the opening'); }
  if (JSON.stringify(ends(wasmAnswers[3])) === JSON.stringify(ends(wasmAnswers[1]))) { openEndsDiffer++; console.error('open ends: turning the flow did not move the ends'); }
  if (JSON.stringify(ends(wasmAnswers[7])) !== JSON.stringify(ends(wasmAnswers[3])) || JSON.stringify(ends(wasmAnswers[6])) !== JSON.stringify(ends(wasmAnswers[3]))) { openEndsDiffer++; console.error('open ends: the replica draws other ends'); }
  all.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { openEndsDiffer++; console.error(`open ends: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { openEndsDiffer++; console.error(`open ends: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${openEndsDiffer ? 'DIFFERENT' : 'same     '} scope open ends (${all.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The levels of `appearance.openEnds` (#447, ADR 0032 A1, provisional): one graph with a cycle, a self-loop, parallel edges, an edge to
// an id it lacks and an edge without a target, imported at `unresolved`, `all` and `hidden` (segments, no stubs, none), then a scope
// session at `all` (the stubs as greyed nodes at their place in the hierarchy, `scene.stubs`), turned, exported and restored. Every
// answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
let levelsDiffer = 0;
{
  const mkNode = (id, parentId) => ({id, kind: 'k', label: id, ...(parentId ? {parentId} : {})});
  const mkEdge = (id, kind, source, target) => ({id, kind, source, ...(target ? {target} : {})});
  const resolved = [mkEdge('ab', 'calls', 'a', 'b'), mkEdge('ba', 'calls', 'b', 'a'), mkEdge('bb', 'calls', 'b', 'b'), mkEdge('bc1', 'calls', 'b', 'c'),
    mkEdge('bc2', 'owns', 'b', 'c'), mkEdge('cb', 'calls', 'c', 'b'), mkEdge('cc', 'calls', 'c', 'c'), mkEdge('cd', 'calls', 'c', 'd'), mkEdge('loose', 'uses', 'c')];
  const world = {
    nodes: [mkNode('pkg'), mkNode('a', 'pkg'), mkNode('b', 'pkg'), mkNode('c'), mkNode('d')],
    edges: [...resolved, mkEdge('ghost', 'calls', 'c', 'nowhere'), mkEdge('pghost', 'calls', 'a', 'gone')],
  };
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const scope = {kind: 'neighbourhood', anchors: ['c'], hops: 0};
  let blocks = [];
  let round = 0;
  for (; round < 8; round++) {
    const answer = nativeCall({op: 'openScope', scope, revision: 1, blocks, round});
    if (answer.ok) break;
    blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: world, revision: 1, demands: answer.demand.blocks}).blocks];
  }
  const level = openEnds => ({appearance: {openEnds}});
  const script = [
    {op: 'import', graph: world, limit: 100, options: level('unresolved')},
    {op: 'scene'},
    {op: 'import', graph: world, limit: 100, options: level('all')},
    {op: 'scene'},
    {op: 'import', graph: {...world, edges: resolved}, limit: 100},
    {op: 'scene'},
    {op: 'openScope', open: true, scope, revision: 1, blocks, round, options: level('all')},
    {op: 'scene'},
    {op: 'direction', direction: 'tb'},
    {op: 'scene'},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
  const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'scene'}, {op: 'scene', snapshot: exported.snapshot}];
  restore.forEach(request => wasmAnswers.push(wasmText.session(handle, JSON.stringify(request))));
  wasmText.close(handle);
  const all = [...script, ...restore];
  const lines = [{session: 'open'}, ...all.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of all) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const scene = i => JSON.parse(wasmAnswers[i]).scene ?? {};
  const kinds = i => (scene(i).openEnds ?? []).map(e => e.end).sort().join();
  if (kinds(1) !== 'noTarget,unresolved,unresolved' || kinds(3) !== kinds(1) || scene(1).stubs || scene(5).openEnds) { levelsDiffer++; console.error('open end levels: the plain imports draw other ends than expected'); }
  const stubs = (scene(7).stubs ?? []).join();
  if (stubs !== 'b,d,pkg' || (scene(7).openEnds ?? []).some(e => e.end === 'stub') || kinds(7) !== 'noTarget,unresolved') { levelsDiffer++; console.error(`open end levels: the scope at "all" draws stubs [${stubs}]`); }
  if (JSON.stringify(scene(9).stubs) !== JSON.stringify(scene(7).stubs) || JSON.stringify(scene(9).nodes) === JSON.stringify(scene(7).nodes)) { levelsDiffer++; console.error('open end levels: turning the flow did not move the stubs'); }
  const last = wasmAnswers.length - 1;
  if (JSON.stringify(scene(last).stubs) !== JSON.stringify(scene(9).stubs) || JSON.stringify(scene(last - 1).stubs) !== JSON.stringify(scene(9).stubs)) { levelsDiffer++; console.error('open end levels: the replica draws other stubs'); }
  all.forEach((request, i) => {
    const tag = `${request.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { levelsDiffer++; console.error(`open end levels: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { levelsDiffer++; console.error(`open end levels: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${levelsDiffer ? 'DIFFERENT' : 'same     '} open end levels (${all.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Expansion of a scope session (#448 step 4, provisional): the demand, the merge through the patch path and through a fresh layout,
// a block of another store revision, a restore of the expanded scope and the writes that stay refused. Every answer text must
// be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
let expandDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 1};
  const resolve = (request, send) => {
    let blocks = [];
    for (let round = 0; round < 8; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const opening = resolve({op: 'openScope', scope, revision: 1}, nativeCall);
  const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, options: {appearance: {openEnds: 'unresolved'}}};
  const all = [];
  const answers = [];
  for (const layout of ['patch', 'fresh']) {
    // A probe session finds the blocks the host would load for the expansion.
    const probe = wasmText.open();
    wasmText.session(probe, JSON.stringify(open));
    const request = {op: 'expandScope', layout};
    const found = resolve(request, r => JSON.parse(wasmText.session(probe, JSON.stringify(r))));
    wasmText.close(probe);
    const staleBlocks = found.blocks.map(b => ({...b, revision: 2}));
    const script = [
      open,
      {op: 'expandScope'},
      {...request, blocks: staleBlocks, round: found.round},
      {...request, blocks: found.blocks, round: found.round},
      {op: 'scene'},
      {op: 'details', nodeId: anchor, scene: false},
      {op: 'expandScope', at: [anchor], hops: 0},
      {op: 'patch', patch: {removeNodes: [anchor]}, expectedRevision: 0},
      {op: 'export'},
    ];
    const handle = wasmText.open();
    const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
    const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
    const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'details', nodeId: anchor, scene: false}, {op: 'export'}];
    restore.forEach(r => wasmAnswers.push(wasmText.session(handle, JSON.stringify(r))));
    wasmText.close(handle);
    const reqs = [...script, ...restore];
    const lines = [{session: 'open'}, ...reqs.map(r => ({session: 1, request: r}))];
    const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
      .toString().trim().split('\n').slice(1);
    const viaNode = [];
    if (node) {
      const session = await node.openSession();
      for (const r of reqs) viaNode.push(await session.text(JSON.stringify(r)));
      await session.close();
    }
    const expanded = JSON.parse(wasmAnswers[3]);
    if (JSON.parse(wasmAnswers[1]).error !== 'demand' || JSON.parse(wasmAnswers[2]).error !== 'stale' || expanded.expanded !== true || !(expanded.added?.nodes >= 1)) { expandDiffer++; console.error(`scope expansion (${layout}): not expanded as expected: ${wasmAnswers[3].slice(0, 200)}`); }
    if (JSON.parse(wasmAnswers[8]).snapshot?.partial?.expansions?.length !== 1) { expandDiffer++; console.error(`scope expansion (${layout}): the export lost the expansion`); }
    reqs.forEach((r, i) => {
      const tag = `${layout} ${r.op} #${i}`;
      if (binary[i] !== wasmAnswers[i]) { expandDiffer++; console.error(`scope expansion: native command and WASM differ: ${tag}`); }
      if (node && viaNode[i] !== wasmAnswers[i]) { expandDiffer++; console.error(`scope expansion: native Node module and WASM differ: ${tag}`); }
    });
    all.push(...reqs);
    answers.push(...wasmAnswers);
  }
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${expandDiffer ? 'DIFFERENT' : 'same     '} scope expansion (${all.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The form of the whole graph (#605, ADR 0048 stage 2, PR 5, provisional): a bounded, deferred import that asks for `graphForm:
// "compact"` answers what the flat one does, refuses what the compact base does not serve (naming the operation and the form), and a
// new flat import gives the session back; a stateless import with the option is refused. `memory` is not among them (its estimate
// counts sizes of Rust types, which differ on wasm32). Every answer text must be the same bytes in WASM, in the native
// `layout-command --sessions` and, with --node, in the native Node module.
let graphFormDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const anchor = base.nodes[0].id;
  const open = form => ({op: 'import', graph: base, limit: 8, layout: 'defer', scene: false, ...(form ? {graphForm: form} : {})});
  const query = {op: 'query', query: 'MATCH (n) RETURN n.kind, count(*) ORDER BY n.kind'};
  const served = [query, {op: 'find', query: base.nodes[0].label ?? anchor, scene: false}, {op: 'neighbourhood', nodeId: anchor, hops: 2, scene: false}, {op: 'details', nodeId: anchor, scene: false}];
  const script = [
    open('compact'),
    // PR 6: `query`, `find`, `neighbourhood` and `details` are served on the compact base and give what a flat session gives.
    ...served,
    {op: 'scene'},
    {op: 'expandScope', moreHops: 1},
    {op: 'trace', from: anchor, to: anchor},
    open(),
    {op: 'scene'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(r => ({session: 1, request: r}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of script) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  const flat = wasmText.open();
  const flatImport = wasmText.session(flat, JSON.stringify(open()));
  const flatServed = served.map(r => wasmText.session(flat, JSON.stringify(r)));
  wasmText.close(flat);
  const first = served.length + 1;
  const refusals = [0, 1, 2].map(i => JSON.parse(wasmAnswers[first + i]));
  served.forEach((r, i) => {
    if (wasmAnswers[i + 1] !== flatServed[i] || JSON.parse(flatServed[i]).ok !== true) { graphFormDiffer++; console.error(`graph form: ${r.op} on the compact session differs from the flat one`); }
  });
  if (wasmAnswers[0] !== flatImport || !refusals.every((a, i) => a.ok === false && a.error === 'graphForm' && a.op === script[first + i].op)) { graphFormDiffer++; console.error('graph form: the compact import differs from the flat one, or an operation was not refused as expected'); }
  script.forEach((r, i) => {
    if (binary[i] !== wasmAnswers[i]) { graphFormDiffer++; console.error(`graph form: native command and WASM differ: ${r.op} #${i}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { graphFormDiffer++; console.error(`graph form: native Node module and WASM differ: ${r.op} #${i}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${graphFormDiffer ? 'DIFFERENT' : 'same     '} graph form (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Writes on a compact session through a delta over the compact base (ADR 0054, S3, #856, provisional): the same patches, the rows of the
// whole graph, the snapshot and the reads answer on a compact session what they answer on a flat one, and a fold into a new base
// changes no read. Every answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the
// native Node module. (`memory` is not among them: its estimate counts sizes of Rust types, which differ on wasm32.)
let compactDeltaDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const ids = base.nodes.map(n => n.id);
  const open = form => ({op: 'import', graph: base, limit: 8, layout: 'defer', scene: false, graphForm: form});
  const patchA = {op: 'patch', layout: 'defer', patch: {
    nodes: [{id: `${ids[0]}/added`, kind: base.nodes[0].kind, label: 'added', parentId: ids[0]}],
    edges: [{id: 'delta-e1', kind: base.edges[0].kind, source: `${ids[0]}/added`, target: ids[1]}],
    changeNodes: [{id: ids[2], label: 'renamed'}]}};
  const patchB = {op: 'patch', layout: 'defer', patch: {removeNodes: [ids[3]], removeEdges: [base.edges[1].id],
    changeEdges: [{id: base.edges[2].id, kind: base.edges[0].kind}]}};
  // #1013: a move (every node with a parent in this graph lies below `ids[3]`, which `patchB` removes, so a top-level node moves under
  // another one), and the id removed by `patchB` added again.
  const patchC = {op: 'patch', layout: 'defer', patch: {changeNodes: [{id: ids[1], parentId: ids[0]}]}};
  const patchD = {op: 'patch', layout: 'defer', patch: {nodes: [{id: ids[3], kind: base.nodes[0].kind, label: 'again', parentId: null}]}};
  // #1013: memberships by key (a patch with a node and a group that names it), and the rows read from the columns and the delta: a small
  // page of `exportRows` and of `diffRows` against the empty base, after the writes.
  const patchE = {op: 'patch', layout: 'defer', patch: {nodes: [{id: `${ids[0]}/grouped`, kind: base.nodes[0].kind, label: 'grouped', parentId: ids[0]}],
    memberships: {dimensions: [{id: 'parity', groups: [{id: 'p1', members: [`${ids[0]}/grouped`, ids[1]]}]}]}}};
  const reads = [{op: 'exportRows', limit: 1000}, {op: 'exportRows', limit: 5}, {op: 'diffRows', base: null, limit: 5}, {op: 'query', query: 'MATCH (n) RETURN n.id, n.label ORDER BY n.id'}, {op: 'find', query: 'added'}, {op: 'export'}];
  const settled = [{op: 'query', query: 'MATCH (n) RETURN n.id, n.label ORDER BY n.id'}, {op: 'find', query: 'added'}];
  const compactScript = [open('compact'), patchA, ...reads, patchB, ...reads, patchC, patchD, patchE, ...reads, {op: 'fold'}, ...settled, {op: 'fold'}];
  const flatScript = [open('flat'), patchA, ...reads, patchB, ...reads, patchC, patchD, patchE, ...reads, ...settled];
  const handle = wasmText.open();
  const wasmAnswers = compactScript.map(r => wasmText.session(handle, JSON.stringify(r)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...compactScript.map(r => ({session: 1, request: r}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of compactScript) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  const flat = wasmText.open();
  const flatAnswers = flatScript.map(r => wasmText.session(flat, JSON.stringify(r)));
  wasmText.close(flat);
  const folded = 1 + 1 + reads.length + 1 + reads.length + 3 + reads.length;
  compactScript.forEach((r, i) => {
    if (i < folded && wasmAnswers[i] !== flatAnswers[i]) { compactDeltaDiffer++; console.error(`compact delta: ${r.op} #${i} on the compact session differs from the flat one`); }
    if (i > folded && i < folded + 1 + settled.length && wasmAnswers[i] !== flatAnswers[i - 1]) { compactDeltaDiffer++; console.error(`compact delta: ${r.op} #${i} after the fold differs from the flat one`); }
    if (JSON.parse(wasmAnswers[i]).ok !== true) { compactDeltaDiffer++; console.error(`compact delta: ${r.op} #${i} was refused: ${wasmAnswers[i].slice(0, 200)}`); }
    if (binary[i] !== wasmAnswers[i]) { compactDeltaDiffer++; console.error(`compact delta: native command and WASM differ: ${r.op} #${i}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { compactDeltaDiffer++; console.error(`compact delta: native Node module and WASM differ: ${r.op} #${i}`); }
  });
  if (JSON.parse(wasmAnswers[folded]).folded !== true || JSON.parse(wasmAnswers.at(-1)).folded !== false) { compactDeltaDiffer++; console.error('compact delta: the fold did not fold once and then find an empty delta'); }
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${compactDeltaDiffer ? 'DIFFERENT' : 'same     '} compact delta (${compactScript.length} requests)${digest ? `  ${hash}` : ''}`);
}
// A capped compact session (ADR 0054, S3, review of #1004): caps and hold budgets count in the portable model, so the same decisions
// fall on every platform whatever was read before (a walk of rows left open holds the plain graph, a read of the folded columns holds
// them: neither counts). Every answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with
// --node, in the native Node module, and at least three writes must be refused as too large.
let compactCapDiffer = 0;
// A hold's name carries the epoch of its process (the count of hold tables made so far), which differs between processes.
const noEpoch = text => text.replace(/h1\.(\d+\.\d+\.\d+)\.\d+\.(\d+)/g, 'h1.$1.E.$2');
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const [first, second] = base.nodes;
  const open = {op: 'import', graph: base, limit: 8, layout: 'defer', scene: false, graphForm: 'compact'};
  const probe = wasmText.open();
  wasmText.session(probe, JSON.stringify(open));
  const held = JSON.parse(wasmText.session(probe, '{"op":"sessionLimit"}')).bytes;
  wasmText.close(probe);
  const cap = held + 3000;
  const many = Array.from({length: 120}, (_, i) => ({id: `cap-${i}`, kind: first.kind, label: `cap ${i}`, parentId: null}));
  const script = [
    open,
    {op: 'sessionLimit', maxBytes: cap},
    {op: 'sessionLimit'},
    {op: 'holdBudget', count: 3},
    {op: 'exportRows', limit: 2},
    {op: 'find', query: first.label ?? 'a'},
    {op: 'hold'},
    {op: 'patch', layout: 'defer', patch: {nodes: many}, scene: false},
    {op: 'patch', layout: 'defer', patch: {nodes: many, removeNodes: [second.id]}, scene: false},
    {op: 'patch', layout: 'defer', patch: {nodes: [{id: 'cap-ok', kind: first.kind, label: 'ok', parentId: null}]}, scene: false},
    {op: 'patch', layout: 'defer', patch: {changeNodes: [{id: second.id, label: 'y'.repeat(9000)}]}, scene: false},
    {op: 'sessionLimit'},
    {op: 'exportRows', limit: 1000},
    {op: 'fold'},
    {op: 'exportRows', limit: 1000},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const request of script) viaNode.push(await session.text(JSON.stringify(request)));
    await session.close();
  }
  const refused = wasmAnswers.filter(a => JSON.parse(a).error === 'tooLarge').length;
  if (refused < 3) { compactCapDiffer++; console.error(`capped compact session: expected at least 3 tooLarge answers, got ${refused}: ${wasmAnswers.map(a => JSON.parse(a).error ?? 'ok').join(', ')}`); }
  script.forEach((request, i) => {
    if (noEpoch(binary[i]) !== noEpoch(wasmAnswers[i])) { compactCapDiffer++; console.error(`capped compact session: native command and WASM differ: ${request.op} #${i}\n  native ${binary[i].slice(0, 300)}\n  wasm   ${wasmAnswers[i].slice(0, 300)}`); }
    // The Node module's sessions are shared sessions: a hold there is checked against the store's budget, not `holdBudget`.
    if (node && request.op !== 'hold' && noEpoch(viaNode[i]) !== noEpoch(wasmAnswers[i])) { compactCapDiffer++; console.error(`capped compact session: native Node module and WASM differ: ${request.op} #${i}\n  node ${viaNode[i].slice(0, 300)}\n  wasm ${wasmAnswers[i].slice(0, 300)}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${compactCapDiffer ? 'DIFFERENT' : 'same     '} capped compact session (${script.length} requests, ${refused} refusals)${digest ? `  ${hash}` : ''}`);
}
// The path a request takes on a session (#1035, provisional): `reportPath: true` adds `pathTaken` (`byKey`, `plain` with its reason, or
// `flat`). Every answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native
// Node module, and each path and reason must be the expected one (a silent fallback to the plain path fails here as well).
let compactPathDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const [first, second] = base.nodes;
  const rp = request => ({...request, reportPath: true});
  const open = form => rp({op: 'import', graph: base, limit: 8, layout: 'defer', scene: false, graphForm: form});
  // The request, and the path and the reason (a part of it) that it must report.
  const steps = [
    [open('compact'), null],
    [rp({op: 'exportRows', limit: 5}), ['byKey', null]],
    [rp({op: 'patch', layout: 'defer', patch: {nodes: [{id: 'path-new', kind: first.kind, label: 'n', parentId: null}], edges: [{id: 'path-e', kind: 'calls', source: 'path-new', target: second.id}]}, scene: false}), ['byKey', null]],
    [rp({op: 'patch', layout: 'defer', patch: {changeNodes: [{id: second.id, label: 'renamed'}]}, scene: false}), ['byKey', null]],
    [rp({op: 'diffRows', base: null, limit: 5}), ['byKey', null]],
    [rp({op: 'patch', layout: 'now', patch: {changeNodes: [{id: second.id, label: 'again'}]}, scene: false}), ['plain', 'not deferred']],
    [rp({op: 'patch', layout: 'defer', patch: {removeNodes: ['path-nobody']}, scene: false}), ['plain', 'removeNodes'], 'refused'],
    [rp({op: 'exportRows', limit: 5, fields: ['label']}), ['plain', 'fields'], 'refused'],
    [rp({op: 'export'}), ['plain', 'export']],
  ];
  const flatSteps = [
    [open('flat'), null],
    [rp({op: 'exportRows', limit: 5}), ['flat', null]],
    [rp({op: 'patch', layout: 'defer', patch: {changeNodes: [{id: second.id, label: 'renamed'}]}, scene: false}), ['flat', null]],
  ];
  // An import reports no path (it is no write or read of rows); a refused request reports the path it took.
  const all = [...steps, ...flatSteps];
  const script = all.map(([request]) => request);
  const sessions = [steps.length, flatSteps.length];
  const run = async text => {
    const answers = [];
    let at = 0;
    for (const n of sessions) { answers.push(...(await text(script.slice(at, at + n)))); at += n; }
    return answers;
  };
  const viaWasm = await run(async requests => {
    const handle = wasmText.open();
    const out = requests.map(r => wasmText.session(handle, JSON.stringify(r)));
    wasmText.close(handle);
    return out;
  });
  const viaBinary = [];
  for (const requests of [script.slice(0, steps.length), script.slice(steps.length)]) {
    const lines = [{session: 'open'}, ...requests.map(request => ({session: 1, request}))];
    viaBinary.push(...execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
      .toString().trim().split('\n').slice(1));
  }
  const viaNode = [];
  if (node) {
    for (const requests of [script.slice(0, steps.length), script.slice(steps.length)]) {
      const session = await node.openSession();
      for (const request of requests) viaNode.push(await session.text(JSON.stringify(request)));
      await session.close();
    }
  }
  all.forEach(([request, expected, refused], i) => {
    const answer = JSON.parse(viaWasm[i]);
    if ((answer.ok === true) === (refused === 'refused')) { compactPathDiffer++; console.error(`compact paths: ${request.op} #${i}: ${refused ? 'not refused' : 'refused'}: ${viaWasm[i].slice(0, 200)}`); }
    if (expected) {
      const [path, why] = expected;
      const taken = answer.pathTaken ?? {};
      if (taken.path !== path || (why === null ? taken.why !== undefined : !(taken.why ?? '').includes(why))) {
        compactPathDiffer++; console.error(`compact paths: ${request.op} #${i}: expected ${path} ${why}, took ${JSON.stringify(answer.pathTaken)}`);
      }
    }
    if (noEpoch(viaBinary[i]) !== noEpoch(viaWasm[i])) { compactPathDiffer++; console.error(`compact paths: native command and WASM differ: ${request.op} #${i}\n  native ${viaBinary[i].slice(0, 300)}\n  wasm   ${viaWasm[i].slice(0, 300)}`); }
    if (node && noEpoch(viaNode[i]) !== noEpoch(viaWasm[i])) { compactPathDiffer++; console.error(`compact paths: native Node module and WASM differ: ${request.op} #${i}\n  node ${viaNode[i].slice(0, 300)}\n  wasm ${viaWasm[i].slice(0, 300)}`); }
  });
  const hash = createHash('sha256').update(viaWasm.join('\n')).digest('hex').slice(0, 16);
  console.log(`${compactPathDiffer ? 'DIFFERENT' : 'same     '} compact paths (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Export that leaves the layout pending (#827, provisional): `export` with `layout: "pending"` of a deferred import answers the source
// graph and the state without a drawing, the session is still pending, a session that loads it lays out on first use, and its
// scene, search and snapshot equal those of a session that laid out before the export. Every answer text must be the same bytes in
// WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
let pendingExportDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const open = defer => ({op: 'import', graph: base, limit: 8, scene: false, ...(defer ? {layout: 'defer'} : {})});
  const reads = [{op: 'scene'}, {op: 'find', query: base.nodes[0].label ?? base.nodes[0].id}, {op: 'export'}];
  const scripts = (snapshot) => [
    [open(true), {op: 'export', layout: 'pending'}, {op: 'layout', compute: false}, ...reads],
    [{op: 'load', snapshot, scene: false}, {op: 'layout', compute: false}, ...reads],
  ];
  const textsOf = script => {
    const handle = wasmText.open();
    const answers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
    wasmText.close(handle);
    return answers;
  };
  const first = textsOf(scripts(null)[0]);
  const exported = JSON.parse(first[1]);
  if (exported.ok !== true || exported.layoutPending !== true || exported.snapshot.graph.nodes.length !== 0 || JSON.parse(first[2]).layoutPending !== true) {
    pendingExportDiffer++; console.error('pending export: the export did not leave the layout pending');
  }
  const [pendingScript, loadScript] = scripts(exported.snapshot);
  const loaded = textsOf(loadScript);
  if (JSON.parse(loaded[0]).layoutPending !== true || JSON.parse(loaded[1]).layoutPending !== true) {
    pendingExportDiffer++; console.error('pending export: the loaded session is not layout-pending');
  }
  // The control: a session that laid out at once. Its reads equal those of the session loaded from the pending export.
  const control = textsOf([open(false), ...reads]);
  const strip = text => { const a = JSON.parse(text); delete a.laidOut; delete a.layoutState; return JSON.stringify(a); };
  reads.forEach((r, i) => {
    if (strip(loaded[2 + i]) !== strip(control[1 + i])) { pendingExportDiffer++; console.error(`pending export: the loaded session's ${r.op} differs from one laid out before the export`); }
  });
  for (const [script, wasmAnswers, tag] of [[pendingScript, first, 'export'], [loadScript, loaded, 'load']]) {
    const lines = [{session: 'open'}, ...script.map(r => ({session: 1, request: r}))];
    const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
      .toString().trim().split('\n').slice(1);
    const viaNode = [];
    if (node) {
      const session = await node.openSession();
      for (const r of script) viaNode.push(await session.text(JSON.stringify(r)));
      await session.close();
    }
    script.forEach((r, i) => {
      if (binary[i] !== wasmAnswers[i]) { pendingExportDiffer++; console.error(`pending export (${tag}): native command and WASM differ: ${r.op} #${i}`); }
      if (node && viaNode[i] !== wasmAnswers[i]) { pendingExportDiffer++; console.error(`pending export (${tag}): native Node module and WASM differ: ${r.op} #${i}`); }
    });
  }
  const hash = createHash('sha256').update(first.join('\n') + loaded.join('\n')).digest('hex').slice(0, 16);
  console.log(`${pendingExportDiffer ? 'DIFFERENT' : 'same     '} pending export (${pendingScript.length + loadScript.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Refresh of a scope session by diff (#585, provisional): the demand at the new store revision, blocks of the old revision (stale),
// the refresh through the patch path and through a fresh layout, the same revision (nothing to do), a restore of the refreshed
// scope. Every answer text must be the same bytes in WASM, in the native `layout-command --sessions` and, with --node, in the
// native Node module.
let refreshDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 1};
  // The store at revision 2: the anchor is relabelled and gets an edge to a node that is not next to it.
  const far = base.nodes.find(n => n.id !== anchor && !base.edges.some(e => (e.source === anchor && e.target === n.id) || (e.target === anchor && e.source === n.id)));
  const next = {...base, nodes: base.nodes.map(n => n.id === anchor ? {...n, label: `${n.label ?? n.id} (refreshed)`} : n),
    edges: [...base.edges, {id: 'refresh-added', kind: 'refreshed', source: anchor, target: far.id}]};
  const resolve = (request, send, source, revision) => {
    let blocks = [];
    for (let round = 0; round < 8; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: source, revision, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const opening = resolve({op: 'openScope', scope, revision: 1}, nativeCall, base, 1);
  const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, options: {appearance: {openEnds: 'unresolved'}}};
  const all = [];
  const answers = [];
  for (const layout of ['patch', 'fresh']) {
    const request = {op: 'refreshScope', storeRevision: 2, layout, options: {appearance: {openEnds: 'unresolved'}}};
    // A probe session finds the blocks the host would load at revision 2.
    const probe = wasmText.open();
    wasmText.session(probe, JSON.stringify(open));
    const found = resolve(request, r => JSON.parse(wasmText.session(probe, JSON.stringify(r))), next, 2);
    wasmText.close(probe);
    const staleBlocks = found.blocks.map(b => ({...b, revision: 1}));
    const script = [
      open,
      {op: 'refreshScope', storeRevision: 2},
      {...request, blocks: staleBlocks, round: found.round},
      {...request, blocks: found.blocks, round: found.round},
      {op: 'scene'},
      {op: 'details', nodeId: anchor, scene: false},
      {op: 'refreshScope', storeRevision: 2},
      {op: 'refreshScope'},
      {op: 'export'},
    ];
    const handle = wasmText.open();
    const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
    const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
    const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'details', nodeId: anchor, scene: false}, {op: 'export'}];
    restore.forEach(r => wasmAnswers.push(wasmText.session(handle, JSON.stringify(r))));
    wasmText.close(handle);
    const reqs = [...script, ...restore];
    const lines = [{session: 'open'}, ...reqs.map(r => ({session: 1, request: r}))];
    const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
      .toString().trim().split('\n').slice(1);
    const viaNode = [];
    if (node) {
      const session = await node.openSession();
      for (const r of reqs) viaNode.push(await session.text(JSON.stringify(r)));
      await session.close();
    }
    const refreshed = JSON.parse(wasmAnswers[3]);
    if (JSON.parse(wasmAnswers[1]).error !== 'demand' || JSON.parse(wasmAnswers[2]).error !== 'stale' || refreshed.refreshed !== true || refreshed.changed !== true || refreshed.storeRevision !== 2) { refreshDiffer++; console.error(`scope refresh (${layout}): not refreshed as expected: ${wasmAnswers[3].slice(0, 200)}`); }
    if (JSON.parse(wasmAnswers[6]).changed !== false || JSON.parse(wasmAnswers[7]).error !== 'storeRevision') { refreshDiffer++; console.error(`scope refresh (${layout}): the same revision or a missing one is not answered as expected`); }
    if (JSON.parse(wasmAnswers[8]).snapshot?.partial?.storeRevision !== 2) { refreshDiffer++; console.error(`scope refresh (${layout}): the export did not take the new store revision`); }
    reqs.forEach((r, i) => {
      const tag = `${layout} ${r.op} #${i}`;
      if (binary[i] !== wasmAnswers[i]) { refreshDiffer++; console.error(`scope refresh: native command and WASM differ: ${tag}`); }
      if (node && viaNode[i] !== wasmAnswers[i]) { refreshDiffer++; console.error(`scope refresh: native Node module and WASM differ: ${tag}`); }
    });
    all.push(...reqs);
    answers.push(...wasmAnswers);
  }
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${refreshDiffer ? 'DIFFERENT' : 'same     '} scope refresh (${all.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Paged expansion (#584 step 6b, provisional): a page of the first hop with its cursor and `page.storeRevision`, the cursor of another
// store revision or without one, and the `expansionTooLarge` refusal of `maxNew`. Same bytes in WASM, the native command and Node.
let pageDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const degree = new Map();
  for (const e of base.edges) if (e.target && e.source !== e.target) for (const n of [e.source, e.target]) degree.set(n, (degree.get(n) ?? 0) + 1);
  const hub = [...degree.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1))[0][0];
  const scope = {kind: 'neighbourhood', anchors: [hub], hops: 0};
  const resolve = (request, send) => {
    let blocks = [];
    for (let round = 0; round < 8; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const opening = resolve({op: 'openScope', scope, revision: 1}, nativeCall);
  const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, scene: false};
  const request = {op: 'expandScope', at: [hub], hops: 1, scene: false};
  const probe = wasmText.open();
  wasmText.session(probe, JSON.stringify(open));
  const page1 = resolve({...request, limit: 1}, r => JSON.parse(wasmText.session(probe, JSON.stringify(r))));
  wasmText.close(probe);
  const cursor = page1.answer.page?.next;
  const script = [
    open,
    {...request, limit: 1, blocks: page1.blocks, round: page1.round},
    {...request, limit: 1, after: cursor, storeRevision: 2, blocks: page1.blocks, round: page1.round},
    {...request, limit: 1, after: cursor, blocks: page1.blocks, round: page1.round},
    {...request, maxNew: 1, blocks: page1.blocks, round: page1.round},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(r => ({session: 1, request: r}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of script) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  const parsed = wasmAnswers.map(a => JSON.parse(a));
  if (parsed[1].page?.storeRevision !== 1 || !cursor || parsed[2].error !== 'stale' || parsed[3].error !== 'scope' || parsed[4].error !== 'expansionTooLarge') {
    pageDiffer++; console.error(`paged expansion: not answered as expected: ${wasmAnswers.slice(1, 5).map(a => a.slice(0, 120)).join(' | ')}`);
  }
  script.forEach((r, i) => {
    if (binary[i] !== wasmAnswers[i]) { pageDiffer++; console.error(`paged expansion: native command and WASM differ: ${r.op} #${i}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { pageDiffer++; console.error(`paged expansion: native Node module and WASM differ: ${r.op} #${i}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${pageDiffer ? 'DIFFERENT' : 'same     '} paged expansion (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Automatic first page at hubs (ADR 0043 step 6d, provisional): a session opened with `autoPage` pages an unpaged expansion at the hub,
// the continuation with the page's cursor, an explicit larger `limit` that wins. Same bytes in WASM, the native command and Node, and the
// unpaged request answers as the explicit `limit` request does in a session without the option.
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const degree = new Map();
  for (const e of base.edges) if (e.target && e.source !== e.target) for (const n of [e.source, e.target]) degree.set(n, (degree.get(n) ?? 0) + 1);
  const hub = [...degree.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1))[0][0];
  const scope = {kind: 'neighbourhood', anchors: [hub], hops: 0};
  const resolve = (request, send) => {
    let blocks = [];
    for (let round = 0; round < 8; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const opening = resolve({op: 'openScope', scope, revision: 1}, nativeCall);
  const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, scene: false, autoPage: {above: 1, page: 1}};
  const request = {op: 'expandScope', at: [hub], hops: 1, scene: false};
  // The demands of each step are answered once, in a probe session, so the script carries the blocks it needs.
  const probe = wasmText.open();
  const send = r => JSON.parse(wasmText.session(probe, JSON.stringify(r)));
  send(open);
  const page1 = resolve(request, send);
  const cursor = page1.answer.page?.next;
  const next = {...request, limit: 1, after: cursor, storeRevision: 1};
  const page2 = resolve(next, send);
  const all = resolve({...request, limit: 100000}, send);
  wasmText.close(probe);
  const script = [
    open,
    {...request, blocks: page1.blocks, round: page1.round},
    {...next, blocks: page2.blocks, round: page2.round},
    {...request, limit: 100000, blocks: all.blocks, round: all.round},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
  wasmText.close(handle);
  const plain = wasmText.open();
  wasmText.session(plain, JSON.stringify({...open, autoPage: undefined}));
  const explicit = wasmText.session(plain, JSON.stringify({...script[1], limit: 1}));
  wasmText.close(plain);
  const lines = [{session: 'open'}, ...script.map(r => ({session: 1, request: r}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of script) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  const parsed = wasmAnswers.map(a => JSON.parse(a));
  if (parsed[1].page?.limit !== 1 || !cursor || parsed[1].added?.nodes !== 1 || parsed[2].page?.limit !== 1 || explicit !== wasmAnswers[1]) {
    pageDiffer++; console.error(`auto page: not answered as expected: ${wasmAnswers.slice(1, 4).map(a => a.slice(0, 120)).join(' | ')}`);
  }
  script.forEach((r, i) => {
    if (binary[i] !== wasmAnswers[i]) { pageDiffer++; console.error(`auto page: native command and WASM differ: ${r.op} #${i}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { pageDiffer++; console.error(`auto page: native Node module and WASM differ: ${r.op} #${i}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${pageDiffer ? 'DIFFERENT' : 'same     '} auto page at a hub (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// A subtree scope (#448 step 5a, provisional): the demand with `children: true`, the open, the expansion at the child stubs (patch
// path and fresh layout), a block of another store revision, a restore of the expanded scope. Every answer text must be the same
// bytes in WASM, in the native `layout-command --sessions` and, with --node, in the native Node module.
let subtreeDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const root = 'vpc';
  const scope = {kind: 'subtree', root, depth: 1};
  const resolve = (request, send) => {
    let blocks = [];
    for (let round = 0; round < 8; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const first = nativeCall({op: 'openScope', scope, revision: 1});
  if (first.error !== 'demand' || first.demand?.blocks?.[0]?.children !== true) { subtreeDiffer++; console.error(`scope subtree: the first demand does not ask for children: ${JSON.stringify(first).slice(0, 200)}`); }
  const opening = resolve({op: 'openScope', scope, revision: 1}, nativeCall);
  const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, options: {appearance: {openEnds: 'unresolved'}}};
  const all = [];
  const answers = [];
  for (const layout of ['patch', 'fresh']) {
    const probe = wasmText.open();
    wasmText.session(probe, JSON.stringify(open));
    const request = {op: 'expandScope', layout};
    const found = resolve(request, r => JSON.parse(wasmText.session(probe, JSON.stringify(r))));
    wasmText.close(probe);
    const staleBlocks = found.blocks.map(b => ({...b, revision: 2}));
    const script = [
      open,
      {op: 'expandScope'},
      {...request, blocks: staleBlocks, round: found.round},
      {...request, blocks: found.blocks, round: found.round},
      {op: 'scene'},
      {op: 'details', nodeId: root, scene: false},
      {op: 'patch', patch: {removeNodes: [root]}, expectedRevision: 0},
      {op: 'export'},
    ];
    const handle = wasmText.open();
    const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
    const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
    const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'details', nodeId: root, scene: false}, {op: 'export'}];
    restore.forEach(r => wasmAnswers.push(wasmText.session(handle, JSON.stringify(r))));
    wasmText.close(handle);
    const reqs = [...script, ...restore];
    const lines = [{session: 'open'}, ...reqs.map(r => ({session: 1, request: r}))];
    const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
      .toString().trim().split('\n').slice(1);
    const viaNode = [];
    if (node) {
      const session = await node.openSession();
      for (const r of reqs) viaNode.push(await session.text(JSON.stringify(r)));
      await session.close();
    }
    const expanded = JSON.parse(wasmAnswers[3]);
    if (JSON.parse(wasmAnswers[0]).ok !== true || JSON.parse(wasmAnswers[1]).error !== 'demand' || JSON.parse(wasmAnswers[2]).error !== 'stale' || expanded.expanded !== true || !(expanded.added?.nodes >= 1)) { subtreeDiffer++; console.error(`scope subtree (${layout}): not expanded as expected: ${wasmAnswers[3].slice(0, 200)}`); }
    if (JSON.parse(wasmAnswers[7]).snapshot?.partial?.expansions?.length !== 1) { subtreeDiffer++; console.error(`scope subtree (${layout}): the export lost the expansion`); }
    reqs.forEach((r, i) => {
      const tag = `${layout} ${r.op} #${i}`;
      if (binary[i] !== wasmAnswers[i]) { subtreeDiffer++; console.error(`scope subtree: native command and WASM differ: ${tag}`); }
      if (node && viaNode[i] !== wasmAnswers[i]) { subtreeDiffer++; console.error(`scope subtree: native Node module and WASM differ: ${tag}`); }
    });
    all.push(...reqs);
    answers.push(...wasmAnswers);
  }
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${subtreeDiffer ? 'DIFFERENT' : 'same     '} scope subtree (${all.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Subtree blocks (#765, provisional): the same scope with `subtreeBlocks: true`: the demand is one block `on: "subtree"`, the open
// and an expansion by `moreDepth` take one round each, a block of another revision is `stale`, an incomplete one `blockMismatch`
// (nothing applied), and the members equal those of the level-by-level protocol. Every answer text must be the same bytes in WASM,
// in the native `layout-command --sessions` and, with --node, in the native Node module.
let subtreeBlocksDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const root = 'vpc';
  const scope = {kind: 'subtree', root, depth: 1};
  const resolve = (request, send) => {
    let blocks = [];
    for (let round = 0; round < 8; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const announce = request => ({...request, subtreeBlocks: true});
  const first = nativeCall(announce({op: 'openScope', scope, revision: 1}));
  const demanded = JSON.stringify(first.demand?.blocks);
  if (first.error !== 'demand' || demanded !== JSON.stringify([{depth: 1, on: 'subtree', root}])) { subtreeBlocksDiffer++; console.error(`scope subtree blocks: the first demand is not one subtree block: ${JSON.stringify(first).slice(0, 200)}`); }
  const opening = resolve(announce({op: 'openScope', scope, revision: 1}), nativeCall);
  if (opening.round !== 1) { subtreeBlocksDiffer++; console.error(`scope subtree blocks: the open took ${opening.round} demand rounds, not 1`); }
  const open = announce({op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, options: {appearance: {openEnds: 'unresolved'}}});
  // The members of the level-by-level protocol: the same open without the announcement.
  const levels = resolve({op: 'openScope', scope, revision: 1}, nativeCall);
  const request = announce({op: 'expandScope', moreDepth: 2});
  const probe = wasmText.open();
  wasmText.session(probe, JSON.stringify(open));
  const found = resolve(request, r => JSON.parse(wasmText.session(probe, JSON.stringify(r))));
  wasmText.close(probe);
  const incomplete = opening.blocks.map(b => ({...b, ids: b.ids.slice(1)}));
  const script = [
    open,
    {...open, blocks: opening.blocks.map(b => ({...b, revision: 2}))},
    {...open, blocks: incomplete},
    {op: 'expandScope', subtreeBlocks: true, moreDepth: 2},
    {...request, blocks: found.blocks, round: found.round},
    {op: 'scene'},
    {op: 'export'},
  ];
  const handle = wasmText.open();
  const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(r => ({session: 1, request: r}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of script) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  const parsed = wasmAnswers.map(a => JSON.parse(a));
  // The first request opens (it carries its blocks); a stale and an incomplete block are refused at the same session; the expansion by moreDepth is one round.
  if (parsed[0].ok !== true || parsed[1].error !== 'stale' || parsed[2].error !== 'blockMismatch' || parsed[3].error !== 'demand' || found.round !== 1 || parsed[4].expanded !== true) { subtreeBlocksDiffer++; console.error(`scope subtree blocks: not as expected: ${wasmAnswers.map(a => a.slice(0, 80)).join(' | ')}`); }
  // The members equal the level-by-level protocol's (a fresh session with the same scope and the demand loop of the levels).
  {
    const expectedSession = wasmText.open();
    const opened = JSON.parse(wasmText.session(expectedSession, JSON.stringify({op: 'openScope', open: true, scope, revision: 1, blocks: levels.blocks, round: levels.round, options: {appearance: {openEnds: 'unresolved'}}})));
    const keep = ({stubs, boundary, boundaryCounts, completeness}) => JSON.stringify({stubs, boundary, boundaryCounts, completeness});
    if (keep(opened) !== keep(parsed[0])) { subtreeBlocksDiffer++; console.error('scope subtree blocks: the open differs from the level-by-level open'); }
    wasmText.close(expectedSession);
  }
  script.forEach((r, i) => {
    const tag = `${r.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { subtreeBlocksDiffer++; console.error(`scope subtree blocks: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { subtreeBlocksDiffer++; console.error(`scope subtree blocks: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${subtreeBlocksDiffer ? 'DIFFERENT' : 'same     '} scope subtree blocks (${script.length} requests)${digest ? `  ${hash}` : ''}`);
}
// Budget and eviction of a scope session (#448 step 6, provisional): a budget at the opening, an expansion that evicts to make room,
// an explicit eviction by `drop` and by `keep`, a refusal of a pinned member, a restore of the budgeted scope. The bytes budget
// is a portable model, so the answers are the same on every platform. Every answer text must be the same bytes in WASM, in the
// native `layout-command --sessions` and, with --node, in the native Node module.
let evictDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 1};
  const resolve = (request, send) => {
    let blocks = [];
    for (let round = 0; round < 8; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const opening = resolve({op: 'openScope', scope, revision: 1}, nativeCall);
  const probe = wasmText.open();
  const send = r => JSON.parse(wasmText.session(probe, JSON.stringify(r)));
  const sized = send({op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, budget: {nodes: 1000000}, scene: false});
  const members = sized.scopeSize.nodes;
  const stubs = sized.stubs.filter(x => x.reasons.includes('boundary')).map(x => x.id);
  const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, budget: {nodes: members + 1}, options: {appearance: {openEnds: 'unresolved'}}};
  const script = [open];
  send(open);
  const [s1, s2, s3] = [stubs[0], stubs[1] ?? stubs[0], stubs[2] ?? stubs[0]];
  for (const request of [
    {op: 'expandScope', at: [s1]},
    {op: 'expandScope', at: [s2]},
    {op: 'evictScope', drop: [s2], layout: 'fresh'},
    {op: 'expandScope', at: [s3], keep: [s1]},
    {op: 'evictScope', drop: [anchor]},
    {op: 'evictScope', keep: []},
    {op: 'expandScope', at: [s1, s2], layout: 'fresh'},
    {op: 'scene'},
  ]) {
    if (request.op === 'expandScope') {
      const found = resolve(request, send);
      script.push({...request, blocks: found.blocks, round: found.round});
    } else {
      script.push(request);
      send(request);
    }
  }
  script.push({op: 'export'});
  wasmText.close(probe);
  const handle = wasmText.open();
  const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
  const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
  const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'evictScope', keep: []}, {op: 'export'}];
  restore.forEach(r => wasmAnswers.push(wasmText.session(handle, JSON.stringify(r))));
  wasmText.close(handle);
  const reqs = [...script, ...restore];
  const lines = [{session: 'open'}, ...reqs.map(r => ({session: 1, request: r}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of reqs) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  const parsed = wasmAnswers.map(a => JSON.parse(a));
  if (parsed[0].ok !== true || parsed[0].budget?.nodes !== members + 1) { evictDiffer++; console.error(`scope evict: not opened with the budget: ${wasmAnswers[0].slice(0, 200)}`); }
  if (!(parsed[2].evicted?.length >= 1)) { evictDiffer++; console.error(`scope evict: the second expansion did not make room: ${wasmAnswers[2].slice(0, 200)}`); }
  if (parsed[5].error !== 'pinned') { evictDiffer++; console.error(`scope evict: the anchor was not refused: ${wasmAnswers[5].slice(0, 200)}`); }
  if (!(parsed[parsed.length - 4].snapshot?.partial?.evictions?.length >= 1)) { evictDiffer++; console.error('scope evict: the export lost the evictions'); }
  reqs.forEach((r, i) => {
    const tag = `${r.op} #${i}`;
    if (binary[i] !== wasmAnswers[i]) { evictDiffer++; console.error(`scope evict: native command and WASM differ: ${tag}`); }
    if (node && viaNode[i] !== wasmAnswers[i]) { evictDiffer++; console.error(`scope evict: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${evictDiffer ? 'DIFFERENT' : 'same     '} scope evict (${reqs.length} requests)${digest ? `  ${hash}` : ''}`);
}
// A labels scope (#587 step 5b, provisional): the demand on kind, the open (all nodes of some kinds, and from an anchor), the
// expansion by kinds and around the boundary (patch path and fresh layout), a block of another store revision, the eviction back
// to the declared scope, a restore. Every answer text must be the same bytes in WASM, in the native `layout-command --sessions`
// and, with --node, in the native Node module.
let labelsDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.nodes.find(n => n.kind === 'service').id;
  const scopes = [
    {kind: 'labels', kinds: ['service', 'database']},
    {kind: 'labels', kinds: ['service', 'database'], anchors: [anchor], hops: 2},
  ];
  const resolve = (request, send) => {
    let blocks = [];
    for (let round = 0; round < 40; round++) {
      const answer = send({...request, blocks, round});
      if (answer.error !== 'demand') return {blocks, round, answer};
      blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
    }
    throw new Error('the demand never ended');
  };
  const all = [];
  const answers = [];
  for (const [index, scope] of scopes.entries()) {
    const first = nativeCall({op: 'openScope', scope, revision: 1});
    const wantFirst = index === 0 ? 'kind' : 'adjacency';
    if (first.error !== 'demand' || first.demand?.blocks?.[0]?.on !== wantFirst) { labelsDiffer++; console.error(`scope labels: the first demand is not on ${wantFirst}: ${JSON.stringify(first).slice(0, 200)}`); }
    const opening = resolve({op: 'openScope', scope, revision: 1}, nativeCall);
    const open = {op: 'openScope', open: true, scope, revision: 1, blocks: opening.blocks, round: opening.round, options: {appearance: {openEnds: 'unresolved'}}};
    for (const layout of ['patch', 'fresh']) {
      const probe = wasmText.open();
      wasmText.session(probe, JSON.stringify(open));
      const send = r => JSON.parse(wasmText.session(probe, JSON.stringify(r)));
      const kinds = {op: 'expandScope', moreKinds: ['cache'], layout};
      const foundKinds = resolve(kinds, send);
      send({...kinds, blocks: foundKinds.blocks, round: foundKinds.round});
      const around = {op: 'expandScope', hops: 1, layout};
      const foundAround = resolve(around, send);
      wasmText.close(probe);
      const script = [
        open,
        {op: 'expandScope', moreKinds: ['cache']},
        {...kinds, blocks: foundKinds.blocks.map(b => ({...b, revision: 2})), round: foundKinds.round},
        {...kinds, blocks: foundKinds.blocks, round: foundKinds.round},
        {...around, blocks: foundAround.blocks, round: foundAround.round},
        {op: 'scene'},
        {op: 'evictScope', keep: [], layout},
        {op: 'details', nodeId: anchor, scene: false},
        {op: 'export'},
      ];
      const handle = wasmText.open();
      const wasmAnswers = script.map(r => wasmText.session(handle, JSON.stringify(r)));
      const exported = JSON.parse(wasmAnswers[wasmAnswers.length - 1]);
      const restore = [{op: 'load', snapshot: exported.snapshot, scene: false}, {op: 'details', nodeId: anchor, scene: false}, {op: 'export'}];
      restore.forEach(r => wasmAnswers.push(wasmText.session(handle, JSON.stringify(r))));
      wasmText.close(handle);
      const reqs = [...script, ...restore];
      const lines = [{session: 'open'}, ...reqs.map(r => ({session: 1, request: r}))];
      const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
        .toString().trim().split('\n').slice(1);
      const viaNode = [];
      if (node) {
        const session = await node.openSession();
        for (const r of reqs) viaNode.push(await session.text(JSON.stringify(r)));
        await session.close();
      }
      const parsed = wasmAnswers.map(a => JSON.parse(a));
      if (parsed[0].ok !== true || parsed[1].demand?.blocks?.[0]?.on !== wantFirst || parsed[2].error !== 'stale' || parsed[3].expanded !== true) { labelsDiffer++; console.error(`scope labels (${index} ${layout}): not expanded as expected: ${wasmAnswers[3].slice(0, 200)}`); }
      if (parsed[6].changed !== true || parsed[8].snapshot?.partial?.evictions?.length !== 1) { labelsDiffer++; console.error(`scope labels (${index} ${layout}): not evicted as expected: ${wasmAnswers[6].slice(0, 200)}`); }
      reqs.forEach((r, i) => {
        const tag = `${index} ${layout} ${r.op} #${i}`;
        if (binary[i] !== wasmAnswers[i]) { labelsDiffer++; console.error(`scope labels: native command and WASM differ: ${tag}`); }
        if (node && viaNode[i] !== wasmAnswers[i]) { labelsDiffer++; console.error(`scope labels: native Node module and WASM differ: ${tag}`); }
      });
      all.push(...reqs);
      answers.push(...wasmAnswers);
    }
  }
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${labelsDiffer ? 'DIFFERENT' : 'same     '} scope labels (${all.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The payload budget of a scope session (ADR 0049 section 3, provisional): properties loaded on demand, the least recently read
// evicted after each answer, `memory` with the payload apart. A host (a table of properties) drives the requests through a WASM
// session and records them; the recorded script is replayed, and every answer text must be the same bytes in WASM, in the native
// `layout-command --sessions` and, with --node, in the native Node module.
let payloadDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 2};
  let blocks = [];
  for (let round = 0; round < 8; round++) {
    const answer = nativeCall({op: 'openScope', scope, revision: 1, blocks, round});
    if (answer.ok) break;
    blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
  }
  const store = {nodes: {}, edges: {}};
  base.nodes.forEach((n, i) => { store.nodes[n.id] = {loc: (i * 7) % 11, owner: `o${i % 5}`}; });
  base.edges.forEach((e, i) => { store.edges[e.id] = {since: 2015 + (i % 9)}; });
  const queries = [
    'MATCH (n) WHERE n.loc > 3 RETURN n.id, n.owner ORDER BY n.id',
    'MATCH ()-[r]->() WHERE r.since >= 2018 RETURN r.id ORDER BY r.id',
    'MATCH (a)-[r]->(b) WHERE a.loc >= 5 AND r.since > 2016 RETURN a.id, r.id, b.id ORDER BY r.id',
    'MATCH (n) WHERE n.loc > 3 RETURN n.id, n.owner ORDER BY n.id',
  ];
  // Runs the host against a fresh WASM session: the requests sent and the answer texts, in order.
  const hostRun = budget => {
    const handle = wasmText.open();
    const sent = [];
    const texts = [];
    const send = request => {
      sent.push(request);
      const text = wasmText.session(handle, JSON.stringify(request));
      texts.push(text);
      return JSON.parse(text);
    };
    let qblocks = [];
    const ask = query => {
      qblocks = [];
      let request = {op: 'query', query, ...(structure ? {demand: {structure: true}, storeRevision: 1} : {})};
      for (let round = 0; round < 12; round++) {
        const answer = send(request);
        if (!answer.demand) return answer;
        request = {...request, round: answer.demand.round};
        if (answer.demand.blocks) {
          qblocks = [...qblocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
          request.blocks = qblocks;
          continue;
        }
        const set = {nodes: {}, edges: {}};
        const loaded = {columns: [], rows: {nodes: [], edges: []}};
        for (const column of answer.demand.columns) {
          for (const e of base[column.on]) {
            const wanted = column.ids ? column.ids.includes(e.id) : column.kinds ? column.kinds.includes(e.kind) : true;
            const v = store[column.on][e.id]?.[column.key];
            if (wanted && v !== undefined) (set[column.on][e.id] ??= {})[column.key] = v;
          }
          loaded.columns.push(column);
        }
        for (const on of ['nodes', 'edges']) for (const id of answer.demand.rows[on]) { if (store[on][id]) set[on][id] = store[on][id]; loaded.rows[on].push(id); }
        send({op: 'payload', set, loaded});
      }
      throw new Error('payload budget: no answer after 12 rounds');
    };
    let structure = false;
    send({op: 'openScope', open: true, scope, revision: 1, blocks, round: 3, payloadBudget: budget});
    const rows = [];
    for (const q of queries) { rows.push(JSON.stringify(ask(q).rows)); send({op: 'memory'}); }
    structure = true;
    for (const q of queries) { rows.push(JSON.stringify(ask(q).rows)); send({op: 'memory'}); }
    send({op: 'content'});
    wasmText.close(handle);
    return {sent, texts, rows};
  };
  const wide = hostRun(2 ** 40);
  const loadedBytes = Math.max(...wide.texts.map(t => JSON.parse(t).payload?.bytes ?? 0));
  const budget = Math.max(1, Math.floor(loadedBytes / 3));
  const {sent: script, texts: wasmAnswers, rows} = hostRun(budget);
  const evicted = JSON.parse(wasmAnswers.filter(t => t.includes('"evicted"')).pop() ?? '{}').payload?.evicted;
  if (!evicted || evicted.nodes + evicted.edges === 0) { payloadDiffer++; console.error(`payload budget: nothing was evicted (budget ${budget} of ${loadedBytes}): ${JSON.stringify(evicted)}`); }
  if (JSON.stringify(rows) !== JSON.stringify(wide.rows)) { payloadDiffer++; console.error('payload budget: the rows differ from the unbudgeted run'); }
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of script) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  script.forEach((r, i) => {
    const tag = `${r.op} #${i}`;
    // `memory` counts the heap, which depends on the pointer width: only its `payload` (the portable model) is compared.
    const same = text => r.op === 'memory' ? JSON.stringify(JSON.parse(text).payload) : text;
    if (same(binary[i]) !== same(wasmAnswers[i])) { payloadDiffer++; console.error(`payload budget: native command and WASM differ: ${tag}`); }
    if (node && same(viaNode[i]) !== same(wasmAnswers[i])) { payloadDiffer++; console.error(`payload budget: native Node module and WASM differ: ${tag}`); }
  });
  const hash = createHash('sha256').update(wasmAnswers.map((t, i) => script[i].op === 'memory' ? JSON.stringify(JSON.parse(t).payload) : t).join('\n')).digest('hex').slice(0, 16);
  console.log(`${payloadDiffer ? 'DIFFERENT' : 'same     '} payload budget (${script.length} requests, budget ${budget} of ${loadedBytes} bytes, ${evicted?.nodes}+${evicted?.edges} evicted)${digest ? `  ${hash}` : ''}`);
}
// The display fields of a lens (ADR 0049 section 3, provisional): `fields` of a request, per kind for nodes and edges; the scene marks
// what is not loaded as missing and demands it, the host loads it, the next scene carries the values. A host (a table) drives a WASM
// session and records the requests; the script is replayed natively (`layout-command --sessions`, with --node the Node module) and
// every answer text must be the same bytes.
let fieldsDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const anchor = base.edges.find(e => e.target).source;
  const scope = {kind: 'neighbourhood', anchors: [anchor], hops: 2};
  let blocks = [];
  for (let round = 0; round < 8; round++) {
    const answer = nativeCall({op: 'openScope', scope, revision: 1, blocks, round});
    if (answer.ok) break;
    blocks = [...blocks, ...nativeCall({op: 'referenceBlocks', graph: base, revision: 1, demands: answer.demand.blocks}).blocks];
  }
  const store = {nodes: {}, edges: {}};
  base.nodes.forEach((n, i) => { store.nodes[n.id] = {loc: (i * 7) % 11, owner: `o${i % 5}`}; });
  base.edges.forEach((e, i) => { store.edges[e.id] = {since: 2015 + (i % 9)}; });
  const kinds = side => [...new Set(base[side].map(e => e.kind))].sort();
  const fields = {nodes: Object.fromEntries(kinds('nodes').map(k => [k, ['loc', 'owner']])), edges: Object.fromEntries(kinds('edges').map(k => [k, ['since']]))};
  const handle = wasmText.open();
  const script = [];
  const texts = [];
  const send = request => {
    script.push(request);
    const text = wasmText.session(handle, JSON.stringify(request));
    texts.push(text);
    return JSON.parse(text);
  };
  send({op: 'openScope', open: true, scope, revision: 1, blocks, round: 3, payloadBudget: 1 << 30, fields});
  let answer = send({op: 'scene', fields});
  let rounds = 0;
  let missingFirst = 0;
  const count = scene => [...scene.nodes, ...scene.routes].reduce((n, e) => n + (e.fields?.missing.length ?? 0), 0);
  missingFirst = count(answer.scene);
  while (answer.demand && rounds++ < 6) {
    const set = {nodes: {}, edges: {}};
    const loaded = {columns: [], rows: {nodes: [], edges: []}};
    for (const column of answer.demand.columns) {
      for (const id of column.ids) { const v = store[column.on][id]?.[column.key]; if (v !== undefined) (set[column.on][id] ??= {})[column.key] = v; }
      loaded.columns.push(column);
    }
    send({op: 'payload', set, loaded});
    answer = send({op: 'scene', fields, round: answer.demand.round});
  }
  send({op: 'memory'});
  wasmText.close(handle);
  const wrong = [...answer.scene.nodes.map(e => ['nodes', e]), ...answer.scene.routes.map(e => ['edges', e])]
    .filter(([on, e]) => e.fields && (e.fields.missing.length || Object.entries(e.fields.values).some(([k, v]) => v !== (store[on][e.id][k] ?? null))));
  if (!missingFirst || answer.demand || wrong.length) { fieldsDiffer++; console.error(`display fields: ${missingFirst} missing at first, ${wrong.length} wrong at the end, demand left: ${!!answer.demand}`); }
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  const viaNode = [];
  if (node) {
    const session = await node.openSession();
    for (const r of script) viaNode.push(await session.text(JSON.stringify(r)));
    await session.close();
  }
  script.forEach((r, i) => {
    // `memory` counts the heap, which depends on the pointer width: only its `payload` (the portable model) is compared.
    const same = text => r.op === 'memory' ? JSON.stringify(JSON.parse(text).payload) : text;
    if (same(binary[i]) !== same(texts[i])) { fieldsDiffer++; console.error(`display fields: native command and WASM differ: ${r.op} #${i}`); }
    if (node && same(viaNode[i]) !== same(texts[i])) { fieldsDiffer++; console.error(`display fields: native Node module and WASM differ: ${r.op} #${i}`); }
  });
  const hash = createHash('sha256').update(texts.map((t, i) => script[i].op === 'memory' ? JSON.stringify(JSON.parse(t).payload) : t).join('\n')).digest('hex').slice(0, 16);
  console.log(`${fieldsDiffer ? 'DIFFERENT' : 'same     '} display fields (${script.length} requests, ${missingFirst} fields missing at first)${digest ? `  ${hash}` : ''}`);
}
// The binary snapshot (ADR 0046, stage 1, provisional): the file `export` writes is the same bytes in the WASM engine and in the native
// Node module (with --node), and loading it gives the JSON export it came from. The native `layout-command` has no framed mode yet.
let binaryDiffer = 0;
{
  for (const [name, file, extra] of [['small', 'examples/fixtures/small.json', {}], ['cloud', 'benchmarks/datasets/cloud-architecture.json', {content: true}]]) {
    const base = graph(file);
    const importRequest = {op: 'import', graph: base, limit: 400, scene: false};
    const wasmSession = run.openSession();
    wasmSession.run(importRequest);
    if (extra.content) wasmSession.run({op: 'payload', set: {nodes: {[base.nodes[0].id]: {loc: 3, note: 'ä'}}, edges: {}}});
    const json = JSON.stringify(wasmSession.run({op: 'export'}));
    const exported = wasmSession.runFramed({op: 'export', format: 'binary', ...extra});
    const wasmBytes = Buffer.from(exported.bytes);
    const again = run.openSession();
    const loaded = again.runFramed({op: 'load', bytes: true, scene: false}, exported.bytes);
    const restored = JSON.stringify(again.run({op: 'export'}));
    let verdict = loaded.answer.ok && restored === json ? '' : ' (WASM: the loaded file does not export the same JSON)';
    if (node) {
      const session = await node.openSession();
      await session.run(importRequest);
      if (extra.content) await session.run({op: 'payload', set: {nodes: {[base.nodes[0].id]: {loc: 3, note: 'ä'}}, edges: {}}});
      const viaNode = await session.framed({op: 'export', format: 'binary', ...extra});
      if (!viaNode.bytes || !wasmBytes.equals(Buffer.from(viaNode.bytes))) verdict += ' (native Node module and WASM write different bytes)';
      const other = await node.openSession();
      const nodeLoaded = await other.framed({op: 'load', bytes: true, scene: false}, wasmBytes);
      if (!nodeLoaded.answer.ok || JSON.stringify(await other.run({op: 'export'})) !== json) verdict += ' (native Node module: the WASM file does not load to the same JSON)';
      await session.close();
      await other.close();
    }
    if (verdict) { binaryDiffer++; console.error(`binary snapshot ${name}:${verdict}`); }
    const hash = createHash('sha256').update(wasmBytes).digest('hex').slice(0, 16);
    console.log(`${verdict ? 'DIFFERENT' : 'same     '} binary snapshot ${name} (${wasmBytes.length} bytes)${digest ? `  ${hash}` : ''}`);
    wasmSession.close();
    again.close();
  }
}
// Binary row pages (#600, ADR 0046 stage 3, provisional): the pages of `exportRows` and `diffRows` as `ARQB` kind 5 files, with the
// content key, are the same bytes in the WASM engine and in the native Node module (with --node); the pages of a diff, joined in one
// buffer, give `rowsToChange` the same change (the same answer text) as the JSON rows of the same diff.
{
  const base = graph('examples/fixtures/small.json');
  const importRequest = {op: 'import', graph: base, limit: 400, scene: false};
  const edit = {op: 'change', layout: 'defer', patch: {nodes: [{id: 'page-new', kind: 'k', label: 'new'}], changeNodes: [{id: base.nodes[0].id, label: 'relabelled'}]}};
  const sessions = [];
  const open = async (head) => {
    const wasm = run.openSession();
    wasm.run(importRequest);
    if (head) wasm.run(edit);
    let viaNode = null;
    if (node) {
      viaNode = await node.openSession();
      await viaNode.run(importRequest);
      if (head) await viaNode.run(edit);
    }
    sessions.push(wasm, viaNode);
    return {wasm, node: viaNode};
  };
  let verdict = '';
  const [old, head] = [await open(false), await open(true)];
  const rows = old.wasm.run({op: 'exportRows', limit: 10000}).rows;
  const diffBase = {hashVersion: 1, rows: rows.map(({kind, id, hash}) => ({kind, id, hash}))};
  const pages = async (who, session, request) => {
    const files = [];
    for (let cursor = null; ;) {
      const r = await (who === 'wasm' ? session.runFramed({...request, cursor}) : session.framed({...request, cursor}));
      if (!r.answer.ok || !r.bytes) { verdict += ` (${who}: a page was refused: ${JSON.stringify(r.answer).slice(0, 120)})`; return files; }
      files.push(Buffer.from(r.bytes));
      cursor = r.answer.next;
      if (cursor === null) return files;
    }
  };
  const hashes = createHash('sha256');
  let total = 0;
  for (const [name, request] of [
    ['export', {op: 'exportRows', limit: 3, format: 'binary', contentKey: true}],
    ['diff', {op: 'diffRows', limit: 1, format: 'binary', contentKey: true, base: diffBase}],
  ]) {
    const wasmFiles = await pages('wasm', head.wasm, request);
    if (wasmFiles.length < 2) verdict += ` (${name}: fewer than two pages)`;
    if (node) {
      const nodeFiles = await pages('node', head.node, request);
      if (nodeFiles.length !== wasmFiles.length || nodeFiles.some((f, i) => !f.equals(wasmFiles[i]))) verdict += ` (${name}: native Node module and WASM write different pages)`;
    }
    for (const f of wasmFiles) { hashes.update(f); total += f.length; }
    if (name === 'diff') {
      const jsonRows = [];
      for (let cursor = null; ;) {
        const r = head.wasm.run({op: 'diffRows', limit: 1, base: diffBase, cursor});
        jsonRows.push(...r.rows);
        cursor = r.next;
        if (cursor === null) break;
      }
      const expected = JSON.stringify(old.wasm.run({op: 'rowsToChange', rows: jsonRows}));
      const buffer = Buffer.concat(wasmFiles);
      const ingest = await open(false);
      const got = ingest.wasm.runFramed({op: 'rowsToChange', bytes: true}, buffer);
      if (JSON.stringify(got.answer) !== expected) verdict += ' (WASM: the binary pages make another change than the JSON rows)';
      if (node) {
        const viaNode = await ingest.node.framed({op: 'rowsToChange', bytes: true}, buffer);
        if (JSON.stringify(viaNode.answer) !== expected) verdict += ' (native Node module: the binary pages make another change than the JSON rows)';
      }
      // A damaged page is refused by name in both.
      const damaged = Buffer.from(wasmFiles[0]);
      damaged[Math.floor(damaged.length / 2)] ^= 1;
      const refusedWasm = ingest.wasm.runFramed({op: 'rowsToChange', bytes: true}, damaged);
      if (refusedWasm.answer.error !== 'badBinary') verdict += ' (WASM: a damaged page is not refused as badBinary)';
      if (node) {
        const refusedNode = await ingest.node.framed({op: 'rowsToChange', bytes: true}, damaged);
        if (JSON.stringify(refusedNode.answer) !== JSON.stringify(refusedWasm.answer)) verdict += ' (native Node module: a damaged page is refused differently)';
      }
    }
  }
  for (const session of sessions) {
    if (session && typeof session.close === 'function') await session.close();
  }
  if (verdict) { binaryDiffer++; console.error(`binary row pages:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} binary row pages (${total} bytes)${digest ? `  ${hashes.digest('hex').slice(0, 16)}` : ''}`);
}
// The lookup index as a file (#838, ADR 0045 I10, ADR 0046, provisional): the index file `exportIndex` writes and the record with `LIDX`
// are the same bytes in the WASM engine and in the native Node module (with --node); a session that holds nothing but the opened
// index (from the file, and from the record) answers `lookup` with the same text as the session that sealed it.
{
  const nodes = Array.from({length: 60}, (_, i) => ({id: `lf-${i}`, kind: ['fn', 'type'][i % 2], label: `name ${i % 7}`, parentId: null}));
  const named = {};
  nodes.forEach((n, i) => { named[n.id] = {qn: `pkg.m${i % 3}.f${i % 11}`}; });
  const steps = [
    {op: 'build', action: 'begin'},
    {op: 'build', action: 'append', buildId: 1, seq: 0, nodes, edges: [], payload: {nodes: named}},
    {op: 'build', action: 'seal', buildId: 1, limit: 100, scene: false, layout: 'defer', index: {qualified: 'payload:qn'}},
  ];
  const asks = [{op: 'lookup', text: 'name 3'}, {op: 'lookup', text: 'pkg.m1.f4', by: ['qualifiedName']}, {op: 'lookup', text: 'lf-9'}, {op: 'lookup', text: 'nothing'}];
  const record = {op: 'export', format: 'binary', content: true};
  const wasmSession = run.openSession();
  for (const step of steps) wasmSession.run(step);
  const expected = asks.map(a => JSON.stringify(wasmSession.run(a)));
  const file = wasmSession.runFramed({op: 'exportIndex'});
  const full = wasmSession.runFramed(record);
  const wasmFile = Buffer.from(file.bytes ?? []);
  const wasmRecord = Buffer.from(full.bytes ?? []);
  let verdict = file.answer.ok && full.answer.ok && wasmFile.length > 0 && wasmRecord.length > wasmFile.length ? '' : ' (WASM: no index file, or the record is not larger)';
  // A session with only the opened index asks as the session that sealed it (the source is called `self` in both).
  const holds = (answers, source) => answers.map((t, i) => t === expected[i].replaceAll('"self"', JSON.stringify(source)));
  const alone = run.openSession();
  const opened = alone.runFramed({op: 'openIndex', bytes: true, source: 'x'}, file.bytes);
  const fromRecord = run.openSession();
  const openedRecord = fromRecord.runFramed({op: 'openIndex', bytes: true, source: 'y'}, full.bytes);
  if (!opened.answer.ok || !openedRecord.answer.ok) verdict += ' (WASM: an index did not open)';
  if (!holds(asks.map(a => JSON.stringify(alone.run(a))), 'x').every(Boolean)) verdict += ' (WASM: the opened index file answers another lookup)';
  if (!holds(asks.map(a => JSON.stringify(fromRecord.run(a))), 'y').every(Boolean)) verdict += ' (WASM: the opened record answers another lookup)';
  if (node) {
    const session = await node.openSession();
    for (const step of steps) await session.run(step);
    const viaNode = await session.framed({op: 'exportIndex'});
    if (!viaNode.bytes || !wasmFile.equals(Buffer.from(viaNode.bytes))) verdict += ' (native Node module and WASM write different index files)';
    const viaRecord = await session.framed(record);
    if (!viaRecord.bytes || !wasmRecord.equals(Buffer.from(viaRecord.bytes))) verdict += ' (native Node module and WASM write different records)';
    const other = await node.openSession();
    const nodeOpened = await other.framed({op: 'openIndex', bytes: true, source: 'x'}, wasmFile);
    if (!nodeOpened.answer.ok) verdict += ' (native Node module: the WASM index file does not open)';
    for (const [i, a] of asks.entries()) if (JSON.stringify(await other.run(a)) !== expected[i].replaceAll('"self"', '"x"')) verdict += ' (native Node module: an opened index answers another lookup)';
    await session.close();
    await other.close();
  }
  if (verdict) { binaryDiffer++; console.error(`lookup index file:${verdict}`); }
  const hash = createHash('sha256').update(wasmFile).update(wasmRecord).digest('hex').slice(0, 16);
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} lookup index file (${wasmFile.length} bytes, record ${wasmRecord.length})${digest ? `  ${hash}` : ''}`);
  wasmSession.close();
  alone.close();
  fromRecord.close();
}
// The keyed join across sources (#845, ADR 0058 first slice, provisional): a session whose nodes carry references as text resolves them
// against the indexes of two other sources (opened from their index files) and answers the derived edges, ambiguities, unresolved
// references and dropped keys, a refusal at `maxRows`, and the same answer when the indexes were opened in the other order. Every
// answer text must be the same bytes in the WASM engine and, with --node, in the native Node module; the expected edges are those of
// a plain nested scan over the rows made here.
{
  const targets = tag => Array.from({length: 40}, (_, i) => ({id: `${tag}-${String(i).padStart(2, '0')}`, kind: ['table', 'column'][i % 2], label: `l ${tag} ${i}`, name: i < 18 ? 'hub' : `svc${i % 5}`, qualified: `pkg.${tag}.m${i}`}));
  const [tb, tc] = [targets('b'), targets('c')];
  const referrers = Array.from({length: 24}, (_, i) => ({id: `r-${String(i).padStart(2, '0')}`, kind: i % 3 ? 'svc' : 'doc', label: `svc${i % 5}`,
    uses: [['b-03', 'svc1', 'pkg.c.m7', 'nothing', 'hub', 'hub'], 'c-09', 'svc2', ['pkg.zz.m1', 7, null, ''], ' svc1', undefined][i % 6]}));
  const seal = (rows, source) => [
    {op: 'build', action: 'begin'},
    {op: 'build', action: 'append', buildId: 1, seq: 0, nodes: rows.map(r => ({id: r.id, kind: r.kind, label: r.label, parentId: null})), edges: [],
      payload: {nodes: Object.fromEntries(rows.map(r => [r.id, {...(r.name ? {nm: r.name} : {}), ...(r.qualified ? {qn: r.qualified} : {}), ...(r.uses === undefined ? {} : {uses: r.uses})}]))}},
    {op: 'build', action: 'seal', buildId: 1, limit: 100, scene: false, layout: 'defer', index: {source, name: 'payload:nm', qualified: 'payload:qn'}},
  ];
  const fileOf = rows => {
    const t = run.openSession();
    for (const step of seal(rows, 'x')) t.run(step);
    const f = t.runFramed({op: 'exportIndex'});
    t.close();
    return Buffer.from(f.bytes ?? []);
  };
  const [fb, fc] = [fileOf(tb), fileOf(tc)];
  const asks = [
    {op: 'join', reference: 'payload:uses'},
    {op: 'join', reference: 'payload:uses', by: ['name'], maxCandidatesPerKey: 100},
    {op: 'join', reference: 'payload:uses', kinds: ['doc'], by: ['id', 'qualifiedName']},
    {op: 'join', reference: 'label', by: ['name'], maxCandidatesPerKey: 20},
    {op: 'join', reference: 'payload:uses', maxRows: 5},
    {op: 'join', reference: 'nothing'},
  ];
  const drive = async (open, text, order) => {
    const out = [];
    for (const step of seal(referrers, 'self')) await text(step);
    for (const [name, f] of order === 'bc' ? [['b', fb], ['c', fc]] : [['c', fc], ['b', fb]]) await open(name, f);
    for (const a of asks) out.push(await text(a));
    return out;
  };
  const viaWasm = async order => { const t = run.openSession(); try { return await drive(async (name, f) => t.runFramed({op: 'openIndex', bytes: true, source: name}, f), async r => JSON.stringify(t.run(r)), order); } finally { t.close(); } };
  const answers = await viaWasm('bc');
  let verdict = '';
  const parsed = answers.map(a => JSON.parse(a));
  // The nested scan.
  const scan = (text, by) => ['b', 'c'].flatMap(src => (src === 'b' ? tb : tc).filter(t => (by.includes('id') && t.id === text) || (by.includes('name') && t.name === text) || (by.includes('qualifiedName') && t.qualified === text)).map(t => `${src}/${t.id}`));
  {
    const by = ['id', 'name', 'qualifiedName'];
    const want = [];
    for (const r of [...referrers].sort((a, b) => (a.id < b.id ? -1 : 1))) {
      const list = [].concat(r.uses ?? []).filter(x => typeof x === 'string' && x !== '');
      for (const text of new Set(list)) { const m = scan(text, by).sort(); if (m.length >= 1 && m.length <= 16) for (const x of m) want.push(`${r.id}>${text}>${x}`); }
    }
    const got = parsed[0].edges.map(e => `${e.from}>${e.ref}>${e.to.source}/${e.to.id}`);
    if (JSON.stringify(got) !== JSON.stringify(want)) verdict += ' (WASM: the edges differ from the scan)';
  }
  if (!(parsed[0].ok && parsed[0].droppedKeys >= 1 && parsed[0].unresolved.length > 0 && parsed[0].ambiguousReferences > 0)) verdict += ' (WASM: the join lacks a dropped, unresolved or ambiguous reference)';
  if (!(parsed[4].ok === false && parsed[4].error === 'overBudget' && parsed[4].limit === 'maxRows')) verdict += ' (WASM: maxRows did not refuse)';
  if (parsed[5].ok !== false) verdict += ' (WASM: a bad reference was not refused)';
  const flipped = await viaWasm('cb');
  if (flipped.some((a, i) => a !== answers[i])) verdict += ' (WASM: the order the indexes were opened in shows)';
  // Backend-only mode: no framed call, the index files are base64 `data`; the native command and the WASM text engine answer the same
  // bytes (an `expectedIndexes` of the answer's own keys is answered, a changed one is refused `stale`).
  {
    const keys = Object.fromEntries(Object.entries(parsed[0].indexes).map(([name, i]) => [name, i.key]));
    const script = [...seal(referrers, 'self'),
      {op: 'openIndex', source: 'b', data: fb.toString('base64')}, {op: 'openIndex', source: 'c', data: fc.toString('base64')},
      ...asks,
      {op: 'join', reference: 'payload:uses', expectedIndexes: keys},
      {op: 'join', reference: 'payload:uses', expectedIndexes: {...keys, b: '0000000000000000'}},
      {op: 'openIndex', source: 'x', data: 'abc'},
      {op: 'openIndex', source: 'x', data: fb.toString('base64'), maxFileBytes: 100}];
    const handle = wasmText.open();
    const wasmTexts = script.map(request => wasmText.session(handle, JSON.stringify(request)));
    wasmText.close(handle);
    const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
    const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
      .toString().trim().split('\n').slice(1);
    const at = script.length - 4;
    if (JSON.parse(wasmTexts[4]).ok !== true) verdict += ' (WASM: an index did not open from data)';
    if (wasmTexts.slice(5, 5 + asks.length).some((t, i) => t !== JSON.stringify(parsed[i]))) verdict += ' (WASM: joins over indexes opened from data differ from the framed ones)';
    if (JSON.parse(wasmTexts[at]).ok !== true || JSON.parse(wasmTexts[at + 1]).error !== 'stale') verdict += ' (WASM: expectedIndexes did not answer or refuse)';
    if (JSON.parse(wasmTexts[at + 2]).ok !== false || JSON.parse(wasmTexts[at + 3]).ok !== false) verdict += ' (WASM: a bad data text was not refused)';
    script.forEach((request, i) => { if (binary[i] !== wasmTexts[i]) verdict += ` (native command and WASM differ: ${request.op} #${i})`; });
  }
  // Payload columns per kind (ADR 0058 D2): a session built with structure only gets `uses` for one kind and then the other; a join
  // that reaches a kind without the column is refused `missingColumn`; with both loaded it equals the join of the session that
  // had the payload from the start; dropped, it is refused again. Native command and WASM text engine answer the same bytes (but for
  // the heap estimates of a column).
  {
    const uses = kinds => { const rs = referrers.filter(r => kinds.includes(r.kind) && r.uses !== undefined); return {op: 'payloadColumns', load: [{kinds, ids: rs.map(r => r.id), columns: {uses: rs.map(r => r.uses)}}]}; };
    const join = {op: 'join', reference: 'payload:uses'};
    const script = [{op: 'build', action: 'begin'},
      {op: 'build', action: 'append', buildId: 1, seq: 0, nodes: referrers.map(r => ({id: r.id, kind: r.kind, label: r.label, parentId: null})), edges: [], payload: {nodes: {}}},
      {op: 'build', action: 'seal', buildId: 1, limit: 100, scene: false, layout: 'defer'},
      {op: 'openIndex', source: 'b', data: fb.toString('base64')}, {op: 'openIndex', source: 'c', data: fc.toString('base64')},
      uses(['svc']), join, uses(['doc']), join, {op: 'payloadColumns', drop: ['uses']}, join, {op: 'payloadColumns'}];
    const handle = wasmText.open();
    const wasmTexts = script.map(request => wasmText.session(handle, JSON.stringify(request)));
    wasmText.close(handle);
    const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
    const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
      .toString().trim().split('\n').slice(1);
    const [first, missing, second, whole, dropped] = [5, 6, 7, 8, 10].map(i => JSON.parse(wasmTexts[i]));
    if (!(first.ok && missing.ok === false && missing.error === 'missingColumn' && missing.key === 'uses' && missing.kinds.join() === 'doc')) verdict += ' (WASM: a column of one kind did not refuse the other kind)';
    if (!(second.ok && whole.ok && JSON.stringify(whole.edges) === JSON.stringify(parsed[0].edges) && JSON.stringify(whole.unresolved) === JSON.stringify(parsed[0].unresolved))) verdict += ' (WASM: the join over loaded columns differs from the join over the payload)';
    if (dropped.error !== 'missingColumn') verdict += ' (WASM: a dropped column did not refuse)';
    // The heap bytes of a column (`bytes`, `memoryBytes`) are estimates of the platform's own heap (as `memory`): everything else is the same text.
    const portable = text => text.replace(/"(bytes|memoryBytes)":\d+/g, '"$1":0');
    script.forEach((request, i) => { if (portable(binary[i]) !== portable(wasmTexts[i])) verdict += ` (native command and WASM differ: ${request.op} #${i} of payloadColumns)`; });
  }
  if (node) {
    const session = await node.openSession();
    try {
      const viaNode = await drive(async (name, f) => session.framed({op: 'openIndex', bytes: true, source: name}, f), async r => JSON.stringify(await session.run(r)), 'bc');
      viaNode.forEach((a, i) => { if (a !== answers[i]) verdict += ` (native Node module and WASM differ: join #${i})`; });
    } finally { await session.close(); }
  }
  if (verdict) { binaryDiffer++; console.error(`cross-source join:${verdict}`); }
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} cross-source join (${asks.length} requests)${digest ? `  ${hash}` : ''}`);
}
// The binary snapshot of a layout-pending session (#827, provisional): `export` with `layout: "pending"` writes the same bytes in the
// WASM engine and in the native Node module (with --node), the session is still pending, and a session loaded from the file lays
// out to the JSON export of one that laid out before.
let pendingFileDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const importRequest = {op: 'import', graph: base, limit: 8, scene: false};
  const control = run.openSession();
  control.run(importRequest);
  // (The export of a session that laid out for it says so: `laidOut` and `layoutState` are not part of the comparison.)
  const plain = answer => { const {laidOut, layoutState, ...rest} = answer; return JSON.stringify(rest); };
  const expected = plain(control.run({op: 'export'}));
  const request = {op: 'export', format: 'binary', content: true, layout: 'pending'};
  const wasmSession = run.openSession();
  wasmSession.run({...importRequest, layout: 'defer'});
  const exported = wasmSession.runFramed(request);
  const wasmBytes = Buffer.from(exported.bytes ?? []);
  const again = run.openSession();
  const loaded = again.runFramed({op: 'load', bytes: true, scene: false}, exported.bytes);
  let verdict = exported.answer.layoutPending === true && wasmSession.run({op: 'layout', compute: false}).layoutPending === true
    && loaded.answer.layoutPending === true && plain(again.run({op: 'export'})) === expected ? '' : ' (WASM: the pending file does not export the JSON of a session laid out first)';
  if (node) {
    const session = await node.openSession();
    await session.run({...importRequest, layout: 'defer'});
    const viaNode = await session.framed(request);
    if (!viaNode.bytes || !wasmBytes.equals(Buffer.from(viaNode.bytes))) verdict += ' (native Node module and WASM write different bytes)';
    const other = await node.openSession();
    const nodeLoaded = await other.framed({op: 'load', bytes: true, scene: false}, wasmBytes);
    if (!nodeLoaded.answer.ok || plain(await other.run({op: 'export'})) !== expected) verdict += ' (native Node module: the WASM file does not load to the same JSON)';
    await session.close();
    await other.close();
  }
  if (verdict) { pendingFileDiffer++; console.error(`binary snapshot, layout pending:${verdict}`); }
  const hash = createHash('sha256').update(wasmBytes).digest('hex').slice(0, 16);
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} binary snapshot, layout pending (${wasmBytes.length} bytes)${digest ? `  ${hash}` : ''}`);
  control.close();
  wasmSession.close();
  again.close();
}
// The binary graph (ADR 0046, stage 2, provisional): the file `export` writes for a graph (`graph` as an object) is the same bytes in
// the WASM engine and in the native Node module (with --node); imported from the file, a session answers and exports as it does
// after the JSON import.
let graphFileDiffer = 0;
{
  for (const [name, file] of [['small', 'examples/fixtures/small.json'], ['cloud', 'benchmarks/datasets/cloud-architecture.json']]) {
    const base = graph(file);
    const importRequest = {op: 'import', graph: base, limit: 400, scene: false};
    const wasmSession = run.openSession();
    const jsonAnswer = JSON.stringify(wasmSession.run(importRequest));
    const json = JSON.stringify(wasmSession.run({op: 'export'}));
    const exported = wasmSession.runFramed({op: 'export', format: 'binary', graph: base});
    const wasmBytes = Buffer.from(exported.bytes);
    const again = run.openSession();
    const imported = again.runFramed({op: 'import', bytes: true, limit: 400, scene: false}, exported.bytes);
    let verdict = JSON.stringify(imported.answer) === jsonAnswer && JSON.stringify(again.run({op: 'export'})) === json ? '' : ' (WASM: the imported file does not answer as the JSON import)';
    if (node) {
      const session = await node.openSession();
      const viaNode = await session.framed({op: 'export', format: 'binary', graph: base});
      if (!viaNode.bytes || !wasmBytes.equals(Buffer.from(viaNode.bytes))) verdict += ' (native Node module and WASM write different bytes)';
      const nodeImported = await session.framed({op: 'import', bytes: true, limit: 400, scene: false}, wasmBytes);
      if (JSON.stringify(nodeImported.answer) !== jsonAnswer || JSON.stringify(await session.run({op: 'export'})) !== json) verdict += ' (native Node module: the WASM file does not import as the JSON import does)';
      await session.close();
    }
    if (verdict) { graphFileDiffer++; console.error(`binary graph ${name}:${verdict}`); }
    const hash = createHash('sha256').update(wasmBytes).digest('hex').slice(0, 16);
    console.log(`${verdict ? 'DIFFERENT' : 'same     '} binary graph ${name} (${wasmBytes.length} bytes)${digest ? `  ${hash}` : ''}`);
    wasmSession.close();
    again.close();
  }
}
// The binary graph read into the compact columns (#600, ADR 0059, provisional): `import` with `bytes: true`, `graphForm: "compact"`
// and `layout: "defer"` on a graph file answers, holds (`memory`) and reads as the JSON import of the same graph does, in the WASM
// engine (32-bit) and, with --node, in the native Node module; a cut file is refused with the same words as the typed path gives.
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const file = Buffer.from(run.openSession().runFramed({op: 'export', format: 'binary', graph: base}).bytes);
  const head = {op: 'import', limit: 12, scene: false, layout: 'defer', graphForm: 'compact'};
  const reads = [{op: 'memory'}, {op: 'find', query: 'a'}, {op: 'neighbourhood', nodeId: base.nodes[1].id, hops: 2}, {op: 'details', nodeId: base.nodes[1].id}, {op: 'scene'}, {op: 'export'}];
  // The host's own heap counters of `memory` (the WASM allocator's) are not the session's: left out.
  const text = a => { const v = JSON.parse(a); delete v.heapBytes; delete v.heapPeakBytes; delete v.linearMemoryBytes; return JSON.stringify(v); };
  const reference = run.openSession();
  const wanted = [JSON.stringify(reference.run({...head, graph: base})), ...reads.map(r => text(JSON.stringify(reference.run(r))))];
  const wasmSession = run.openSession();
  const got = [JSON.stringify(wasmSession.runFramed({...head, bytes: true}, file).answer), ...reads.map(r => text(JSON.stringify(wasmSession.run(r))))];
  let verdict = got.every((a, i) => a === wanted[i]) ? '' : ' (WASM: the file import differs from the JSON import)';
  if (!JSON.parse(wanted[0]).ok) verdict += ' (the JSON import was refused)';
  // The export half (#600): the compact session writes the graph file from its columns, the bytes a flat session writes.
  const flatSession = run.openSession();
  flatSession.run({...head, graphForm: undefined, graph: base});
  const asked = {op: 'export', format: 'binary', graph: true};
  const flatFile = Buffer.from(flatSession.runFramed(asked).bytes);
  const compactFile = Buffer.from(wasmSession.runFramed(asked).bytes);
  if (!flatFile.length || !flatFile.equals(compactFile)) verdict += ' (WASM: the compact session writes another file than the flat one)';
  flatSession.close();
  const cut = JSON.stringify(wasmSession.runFramed({...head, bytes: true}, file.subarray(0, file.length - 9)).answer);
  const typed = JSON.stringify(run.openSession().runFramed({op: 'import', limit: 12, scene: false, bytes: true}, file.subarray(0, file.length - 9)).answer);
  if (JSON.parse(cut).ok !== false || cut !== typed) verdict += ' (WASM: a cut file is not refused as the typed path refuses it)';
  if (node) {
    // The native module's `memory` carries its own host counters: its reference is the JSON import in the native module.
    const control = await node.openSession();
    const nodeWanted = [JSON.stringify(await control.run({...head, graph: base})), ...(await Promise.all(reads.map(async r => text(JSON.stringify(await control.run(r))))))];
    await control.close();
    const session = await node.openSession();
    const viaNode = [JSON.stringify((await session.framed({...head, bytes: true}, file)).answer)];
    for (const r of reads) viaNode.push(text(JSON.stringify(await session.run(r))));
    viaNode.forEach((a, i) => { if (a !== nodeWanted[i]) verdict += ` (native Node module differs from its JSON import: #${i})`; });
    viaNode.forEach((a, i) => { if (i !== 1 && a !== wanted[i]) verdict += ` (native Node module differs from the WASM JSON import: #${i})`; });
    const nodeFile = await session.framed(asked);
    if (!nodeFile.bytes || !compactFile.equals(Buffer.from(nodeFile.bytes))) verdict += ' (native Node module writes another file from the compact columns than WASM)';
    const nodeCut = JSON.stringify((await session.framed({...head, bytes: true}, file.subarray(0, file.length - 9))).answer);
    if (nodeCut !== cut) verdict += ' (native Node module refuses a cut file in other words)';
    await session.close();
  }
  if (verdict) { graphFileDiffer++; console.error(`binary graph compact:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} binary graph read into the compact columns (${reads.length + 1} answers, and the file written back)`);
  reference.close();
  wasmSession.close();
}
// A snapshot file with its layout pending, loaded into the compact columns (#600, provisional): `load` with `bytes: true` and
// `graphForm: "compact"` answers, holds and reads as the JSON `load` of the same snapshot does (WASM, 32-bit, and with --node the
// native Node module); a cut file is refused as the typed path refuses it.
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const maker = run.openSession();
  maker.run({op: 'layoutMode', mode: 'onDemand'});
  maker.run({op: 'import', graph: base, limit: 12, scene: false});
  const snapshot = maker.run({op: 'export', layout: 'pending'}).snapshot;
  const file = Buffer.from(maker.runFramed({op: 'export', format: 'binary', layout: 'pending'}).bytes);
  maker.close();
  const head = {op: 'load', scene: false, graphForm: 'compact'};
  const reads = [{op: 'memory'}, {op: 'find', query: 'a'}, {op: 'neighbourhood', nodeId: base.nodes[1].id, hops: 2}, {op: 'details', nodeId: base.nodes[1].id}, {op: 'export', format: 'binary', graph: true}];
  const text = a => { const v = JSON.parse(a); delete v.heapBytes; delete v.heapPeakBytes; delete v.linearMemoryBytes; return JSON.stringify(v); };
  const reference = run.openSession();
  const wanted = [JSON.stringify(reference.run({...head, snapshot})), ...reads.slice(0, 4).map(r => text(JSON.stringify(reference.run(r))))];
  const wasmSession = run.openSession();
  const got = [JSON.stringify(wasmSession.runFramed({...head, bytes: true}, file).answer), ...reads.slice(0, 4).map(r => text(JSON.stringify(wasmSession.run(r))))];
  let verdict = got.every((a, i) => a === wanted[i]) ? '' : ' (WASM: the file load differs from the JSON load)';
  if (!JSON.parse(wanted[0]).ok) verdict += ' (the JSON load was refused)';
  if (JSON.parse(JSON.stringify(wasmSession.run({op: 'memory'}))).graphForm !== 'compact') verdict += ' (WASM: the session is not compact)';
  const cut = JSON.stringify(wasmSession.runFramed({...head, bytes: true}, file.subarray(0, file.length - 9)).answer);
  const typed = JSON.stringify(run.openSession().runFramed({op: 'load', scene: false, bytes: true}, file.subarray(0, file.length - 9)).answer);
  if (JSON.parse(cut).ok !== false || cut !== typed) verdict += ' (WASM: a cut file is not refused as the typed path refuses it)';
  const wasmFile = Buffer.from(wasmSession.runFramed(reads[4]).bytes);
  if (node) {
    const control = await node.openSession();
    const nodeWanted = [JSON.stringify(await control.run({...head, snapshot})), ...(await Promise.all(reads.slice(0, 4).map(async r => text(JSON.stringify(await control.run(r))))))];
    await control.close();
    const session = await node.openSession();
    const viaNode = [JSON.stringify((await session.framed({...head, bytes: true}, file)).answer)];
    for (const r of reads.slice(0, 4)) viaNode.push(text(JSON.stringify(await session.run(r))));
    viaNode.forEach((a, i) => { if (a !== nodeWanted[i]) verdict += ` (native Node module differs from its JSON load: #${i})`; });
    viaNode.forEach((a, i) => { if (i !== 1 && a !== wanted[i]) verdict += ` (native Node module differs from the WASM JSON load: #${i})`; });
    const nodeFile = await session.framed(reads[4]);
    if (!nodeFile.bytes || !wasmFile.equals(Buffer.from(nodeFile.bytes))) verdict += ' (native Node module writes another graph file than WASM after the load)';
    const nodeCut = JSON.stringify((await session.framed({...head, bytes: true}, file.subarray(0, file.length - 9))).answer);
    if (nodeCut !== cut) verdict += ' (native Node module refuses a cut file in other words)';
    await session.close();
  }
  if (verdict) { graphFileDiffer++; console.error(`binary snapshot compact load:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} binary snapshot loaded into the compact columns (${got.length} answers, and the graph file written back)`);
  reference.close();
  wasmSession.close();
}
// The stateless framed call (#600, ADR 0046 section 3.3, provisional): `import` with `bytes: true` outside any session reads the graph
// file beside the request and answers as the import of the same graph as JSON does, in the WASM engine (`lw_run_framed`, 32-bit) and,
// with --node, in the native Node module (`dispatchFramed`); a cut file is refused as a session refuses it, and a buffer beside any
// other request is `unexpectedBytes`.
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const file = Buffer.from(run.openSession().runFramed({op: 'export', format: 'binary', graph: base}).bytes);
  const head = {op: 'import', limit: 12, scene: false};
  const wanted = JSON.stringify(run({...head, graph: base}));
  const cutFile = file.subarray(0, file.length - 9);
  const sessionCut = JSON.stringify(run.openSession().runFramed({...head, bytes: true}, cutFile).answer);
  let verdict = '';
  const wasm = run.framed({...head, bytes: true}, file);
  if (JSON.stringify(wasm.answer) !== wanted || wasm.bytes) verdict += ' (WASM: the stateless file import differs from the JSON import)';
  if (!JSON.parse(wanted).ok) verdict += ' (the JSON import was refused)';
  const wasmCut = JSON.stringify(run.framed({...head, bytes: true}, cutFile).answer);
  if (JSON.parse(wasmCut).ok !== false || wasmCut !== sessionCut) verdict += ' (WASM: a cut file is not refused as a session refuses it)';
  const wasmStray = JSON.stringify(run.framed({op: 'scene'}, file).answer);
  if (JSON.parse(wasmStray).error !== 'unexpectedBytes') verdict += ' (WASM: a buffer beside another request is not refused by name)';
  if (node) {
    const viaNode = await node.framed({...head, bytes: true}, file);
    if (JSON.stringify(viaNode.answer) !== wanted || viaNode.bytes) verdict += ' (native Node module: the stateless file import differs from the JSON import)';
    const nodeCut = JSON.stringify((await node.framed({...head, bytes: true}, cutFile)).answer);
    if (nodeCut !== wasmCut) verdict += ' (native Node module refuses a cut file in other words)';
    const nodeStray = JSON.stringify((await node.framed({op: 'scene'}, file)).answer);
    if (nodeStray !== wasmStray) verdict += ' (native Node module refuses a stray buffer in other words)';
  }
  if (verdict) { graphFileDiffer++; console.error(`binary stateless dispatch:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} stateless dispatch with a graph file (import, a cut file, a stray buffer)`);
}
// A graph file read in place (#600 step 5, ADR 0046 "Decided for step 5", provisional): `query` with `bytes: true` over the file beside
// the request, with and without the id index `LKUP` (`export` with `lookup: true`), answers as the query in a session that imported the
// graph, in the WASM engine (32-bit) and, with --node, in the native Node module; both write the same bytes, and a file with a wrong
// `LKUP` order or a cut file is refused by name in the same words. (Built with the cargo feature `query`.)
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const writer = run.openSession();
  const plain = Buffer.from(writer.runFramed({op: 'export', format: 'binary', graph: base}).bytes);
  const indexed = Buffer.from(writer.runFramed({op: 'export', format: 'binary', graph: base, lookup: true}).bytes);
  writer.close();
  const reference = run.openSession();
  reference.run({op: 'import', graph: base, limit: 10000, scene: false});
  const first = base.nodes[1].id.replace(/'/g, "\\'");
  const queries = [
    'MATCH (n) RETURN n.kind, count(*) ORDER BY n.kind',
    'MATCH (a)-[r]->(b) RETURN a.id, type(r), r.id, b.id ORDER BY r.id LIMIT 30',
    `MATCH (n {id: '${first}'})-[r]->(m) RETURN r.id, m.id ORDER BY r.id`,
    "MATCH (n {id: 'no such id'}) RETURN n.id",
  ];
  let verdict = indexed.length > plain.length ? '' : ' (WASM: the file with lookup is not larger)';
  const asked = queries.map(query => ({op: 'query', bytes: true, query}));
  const wanted = queries.map(query => JSON.stringify(reference.run({op: 'query', query})));
  if (wanted.some(a => !JSON.parse(a).ok)) verdict += ' (the session query was refused)';
  asked.forEach((request, i) => {
    for (const [name, file] of [['without LKUP', plain], ['with LKUP', indexed]]) {
      const got = run.framed(request, file);
      if (JSON.stringify(got.answer) !== wanted[i] || got.bytes) verdict += ` (WASM ${name}: query ${i} differs from the session)`;
    }
  });
  // A wrong `LKUP` order (two numbers of the first list swapped, checksums off) and a cut file.
  const damaged = Buffer.from(indexed);
  const probe = Buffer.alloc(8);
  const sortedNodes = base.nodes.map((n, i) => [Buffer.from(n.id), i]).sort((a, b) => Buffer.compare(a[0], b[0]) || a[1] - b[1]).map(([, i]) => i);
  sortedNodes.slice(0, 2).forEach((n, k) => probe.writeUInt32LE(n, k * 4));
  const at = indexed.indexOf(probe);
  if (at < 0) verdict += ' (the index is not in the file)';
  else { damaged.writeUInt32LE(sortedNodes[1], at); damaged.writeUInt32LE(sortedNodes[0], at + 4); }
  const bad = {...asked[0], verifyCrc: false};
  const wasmBad = JSON.stringify(run.framed(bad, damaged).answer);
  const wasmCut = JSON.stringify(run.framed(asked[0], indexed.subarray(0, indexed.length - 9)).answer);
  if (JSON.parse(wasmBad).error !== 'badBinary' || JSON.parse(wasmBad).section !== 'LKUP') verdict += ' (WASM: a wrong LKUP order is not refused by name)';
  if (JSON.parse(wasmCut).error !== 'badBinary') verdict += ' (WASM: a cut file is not refused by name)';
  if (node) {
    const session = await node.openSession();
    const nodeFile = Buffer.from((await session.framed({op: 'export', format: 'binary', graph: base, lookup: true})).bytes);
    if (!nodeFile.equals(indexed)) verdict += ' (native Node module writes another file with lookup than WASM)';
    for (const [i, request] of asked.entries()) {
      for (const [name, file] of [['without LKUP', plain], ['with LKUP', indexed]]) {
        const got = await node.framed(request, file);
        if (JSON.stringify(got.answer) !== wanted[i]) verdict += ` (native Node module ${name}: query ${i} differs from the session)`;
      }
    }
    if (JSON.stringify((await node.framed(bad, damaged)).answer) !== wasmBad) verdict += ' (native Node module refuses a wrong LKUP order in other words)';
    if (JSON.stringify((await node.framed(asked[0], indexed.subarray(0, indexed.length - 9))).answer) !== wasmCut) verdict += ' (native Node module refuses a cut file in other words)';
    await session.close();
  }
  if (verdict) { graphFileDiffer++; console.error(`binary graph read in place:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} query over a graph file in place (${queries.length} queries with and without LKUP, a wrong order, a cut file)`);
  reference.close();
}
// Column batches of the build buffer (#913, provisional): the batches as JSON columns (the same answer texts in WASM, in the native
// `layout-command --sessions` and, with --node, in the native Node module) and as binary frames (WASM and, with --node, the native
// Node module) seal to what `import` of the same graph (sorted by id) answers and exports.
let columnsDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const byId = (a, b) => Buffer.compare(Buffer.from(a.id), Buffer.from(b.id));
  const sorted = {nodes: [...base.nodes].sort(byId), edges: [...base.edges].sort(byId)};
  const oracle = run.openSession();
  const imported = oracle.run({op: 'import', graph: sorted, limit: 400, scene: false});
  const exported = JSON.stringify(oracle.run({op: 'export'}));
  const columnsOf = (nodes, edges) => ({nodeIds: nodes.map(n => n.id), nodeKinds: nodes.map(n => n.kind), nodeLabels: nodes.map(n => n.label ?? ''),
    nodeParents: nodes.map(n => n.parentId ?? null), edgeIds: edges.map(e => e.id), edgeKinds: edges.map(e => e.kind), edgeSources: edges.map(e => e.source),
    edgeTargets: edges.map(e => e.target ?? null), edgeWeights: edges.map(e => e.weight ?? null)});
  const size = 8;
  const batches = [];
  for (let at = 0; at < Math.max(base.nodes.length, base.edges.length); at += size) batches.push(columnsOf(base.nodes.slice(at, at + size), base.edges.slice(at, at + size)));
  const tail = [{op: 'build', action: 'seal', buildId: 1, limit: 400, scene: false}, {op: 'export'}];
  const json = [{op: 'build', action: 'begin'}, ...batches.map((columns, seq) => ({op: 'build', action: 'append', buildId: 1, seq, columns})), ...tail];
  const handle = wasmText.open();
  const wasmAnswers = json.map(request => wasmText.session(handle, JSON.stringify(request)));
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...json.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  let verdict = '';
  const sealed = JSON.parse(wasmAnswers[wasmAnswers.length - 2]);
  const {build, ...rest} = sealed;
  if (!sealed.ok || build?.sealed !== true || JSON.stringify(rest) !== JSON.stringify(imported)) verdict += ' (WASM: the JSON columns do not seal to the import)';
  if (JSON.stringify(JSON.parse(wasmAnswers[wasmAnswers.length - 1])) !== exported) verdict += ' (WASM: the export differs from the import)';
  if (binary.join('\n') !== wasmAnswers.join('\n')) verdict += ' (native command and WASM answer differently)';
  const framed = async (open, call) => {
    const answers = [await open.begin()];
    for (const [seq, columns] of batches.entries()) answers.push((await call({op: 'build', action: 'append', buildId: 1, seq, bytes: true}, encodeColumnBatch(columns))).answer);
    answers.push((await call(tail[0])).answer, (await call(tail[1])).answer);
    return answers.map(a => JSON.stringify(a));
  };
  const wasmFrames = run.openSession();
  const viaFrames = await framed({begin: async () => wasmFrames.run({op: 'build', action: 'begin'})}, async (request, bytes) => ({answer: wasmFrames.runFramed(request, bytes).answer}));
  if (JSON.stringify(JSON.parse(viaFrames[viaFrames.length - 1])) !== exported) verdict += ' (WASM: the frames do not seal to the import)';
  if (viaFrames[viaFrames.length - 2] !== JSON.stringify(sealed)) verdict += ' (WASM: frames and JSON columns seal to different answers)';
  if (node) {
    const session = await node.openSession();
    const viaNode = await framed({begin: () => session.run({op: 'build', action: 'begin'})}, (request, bytes) => session.framed(request, bytes));
    if (viaNode.join('\n') !== viaFrames.join('\n')) verdict += ' (native Node module and WASM answer the frames differently)';
    await session.close();
  }
  if (verdict) { columnsDiffer++; console.error(`build columns:${verdict}`); }
  const hash = createHash('sha256').update(wasmAnswers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} build column batches (${batches.length} batches)${digest ? `  ${hash}` : ''}`);
  oracle.close();
  wasmFrames.close();
}
// A source opened from a binary snapshot record (#905, provisional): with lenses, the answers of its views are the bytes of those of a
// source opened from the graph, in WASM and, with --node, in the native Node module; a lean record is refused in both.
let recordSourceDiffer = 0;
{
  const base = graph('examples/fixtures/small.json');
  const lenses = {by: {groups: Object.fromEntries(base.nodes.map((n, i) => [n.id, [`g${i % 3}`]]))}};
  const writer = run.openSession();
  writer.run({op: 'import', graph: base, limit: 400, scene: false});
  const file = writer.runFramed({op: 'export', format: 'binary'}).bytes;
  const lean = writer.runFramed({op: 'export', format: 'binary', omitSource: true}).bytes;
  writer.close();
  const script = async (source, sync) => {
    const wait = value => sync ? value : Promise.resolve(value);
    const view = await wait(source.openView({lens: 'by'}));
    const out = [source.info, view.opened, await wait(view.overview({options: {communities: 0}})), (await wait(source.openView({limit: 100}))).opened];
    await wait(source.close());
    return JSON.stringify(out);
  };
  const expected = await script(run.openSource(base, {lenses}), true);
  let verdict = '';
  if (await script(run.openSource(null, {lenses, record: file}), true) !== expected) verdict += ' (WASM: the record source answers differently)';
  try { run.openSource(null, {record: lean}); verdict += ' (WASM: a lean record was not refused)'; } catch (error) { if (!/sourceDigest/.test(error.message)) verdict += ` (WASM: refusal does not name sourceDigest: ${error.message})`; }
  if (node) {
    if (await script(await node.openSource(null, {lenses, record: file}), false) !== expected) verdict += ' (native Node module: the record source answers differently)';
    try { await node.openSource(null, {record: lean}); verdict += ' (native Node module: a lean record was not refused)'; } catch (error) { if (!/sourceDigest/.test(error.message)) verdict += ` (native Node module: refusal does not name sourceDigest: ${error.message})`; }
  }
  if (verdict) { recordSourceDiffer++; console.error(`source from a record:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} source from a binary record`);
}
// Lens state in the binary record (#910, provisional): a record written with lenses and overview places gives them back to a source
// opened from it, in WASM and, with --node, in the native Node module, and a record without them is the record of before.
let lensStateDiffer = 0;
{
  const base = graph('examples/fixtures/small.json');
  const lenses = {by: {groups: Object.fromEntries(base.nodes.map((n, i) => [n.id, [`g${i % 3}`]]))}};
  const probe = run.openSource(base, {lenses});
  const drawn = probe.openView({lens: 'by'}).overview({options: {communities: 0}}).overview;
  probe.close();
  const overviews = {by: {ids: drawn.ids, x: drawn.x, y: drawn.y, r: drawn.r, parent: drawn.parent}};
  const writer = run.openSession();
  writer.run({op: 'import', graph: base, limit: 400, scene: false});
  const plain = writer.runFramed({op: 'export', format: 'binary'}).bytes;
  const file = writer.runFramed({op: 'export', format: 'binary', lenses, overviews}).bytes;
  writer.close();
  const script = async (source, sync) => {
    const wait = value => sync ? value : Promise.resolve(value);
    const out = [source.info.record, await wait(source.lensPlaces()), await wait(source.lensPlaces({lens: 'by'}))];
    await wait(source.close());
    return JSON.stringify(out);
  };
  const expected = await script(run.openSource(null, {record: file}), true);
  let verdict = '';
  if (!/"by":/.test(expected) || !JSON.parse(expected)[2].ok) verdict += ' (WASM: the places did not come back)';
  if (plain.length >= file.length) verdict += ' (the record with state is not larger)';
  if (run.openSource(null, {record: plain}).info.record !== undefined) verdict += ' (WASM: state out of a plain record)';
  if (node) {
    if (await script(await node.openSource(null, {record: file}), false) !== expected) verdict += ' (native Node module: the places differ)';
  }
  if (verdict) { lensStateDiffer++; console.error(`lens state in a record:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} lens state in a binary record`);
}
// A checkpoint of an open build and its resume (#838, ADR 0045 I7, provisional): the checkpoint file is the same bytes in WASM and, with
// --node, in the native Node module (the native `layout-command` has no framed mode); the build checkpointed after one batch and resumed in
// a session of the other engine seals to the straight build's answer, export and rows.
let checkpointDiffer = 0;
{
  const base = graph('benchmarks/datasets/cloud-architecture.json');
  const size = 7;
  const batches = [];
  for (let at = 0; at < Math.max(base.nodes.length, base.edges.length); at += size) {
    batches.push({nodes: base.nodes.slice(at, at + size), edges: base.edges.slice(at, at + size), payload: {nodes: {[base.nodes[at]?.id ?? 'none']: {at}}}});
  }
  const split = Math.floor(batches.length / 2);
  const appendTo = (session, from, to) => async () => {
    for (let seq = from; seq < to; seq++) await session.run({op: 'build', action: 'append', buildId: 1, seq: seq - from, ...batches[seq]});
  };
  const finish = async session => {
    // (Without the build's own counters: the batches taken and the bytes counted are those of this session's build.)
    const {build: _counters, ...sealed} = await session.run({op: 'build', action: 'seal', buildId: 1, limit: 400, scene: false});
    const exported = await session.run({op: 'export'});
    const content = await session.run({op: 'content'});
    const file = await session.framed({op: 'export', format: 'binary', content: true});
    return JSON.stringify([sealed, exported, content]) + Buffer.from(file.bytes).toString('base64');
  };
  const wasmOpen = () => { const s = run.openSession(); return {run: async r => s.run(r), framed: async (r, b) => s.runFramed(r, b), close: async () => s.close()}; };
  const engines = [['WASM', wasmOpen], ...(node ? [['native Node module', async () => node.openSession()]] : [])];
  let verdict = '';
  const straightOf = async open => { const s = await open(); await s.run({op: 'build', action: 'begin'}); await appendTo(s, 0, batches.length)(); const out = await finish(s); await s.close(); return out; };
  const reference = await straightOf(wasmOpen);
  const files = [];
  for (const [name, open] of engines) {
    if (await straightOf(open) !== reference) verdict += ` (${name}: the straight build differs from WASM)`;
    const writer = await open();
    await writer.run({op: 'build', action: 'begin'});
    await appendTo(writer, 0, split)();
    const written = await writer.framed({op: 'build', action: 'checkpoint', buildId: 1, meta: 'position'});
    files.push(Buffer.from(written.bytes ?? []));
    if (!written.answer.ok || !written.bytes) verdict += ` (${name}: no checkpoint file)`;
    await writer.close();
  }
  if (files.some(f => !f.equals(files[0]))) verdict += ' (the checkpoint files differ between the engines)';
  // Resume the first engine's file in every engine.
  for (const [name, open] of engines) {
    const reader = await open();
    const resumed = await reader.framed({op: 'build', action: 'resume', bytes: true}, files[0]);
    if (!resumed.answer.ok || resumed.answer.build?.meta !== 'position') verdict += ` (${name}: the resume was refused)`;
    await appendTo(reader, split, batches.length)();
    if (await finish(reader) !== reference) verdict += ` (${name}: the resumed build does not seal to the straight build)`;
    await reader.close();
  }
  if (verdict) { checkpointDiffer++; console.error(`build checkpoint:${verdict}`); }
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} build checkpoint and resume (${batches.length} batches, split after ${split})${digest ? `  ${createHash('sha256').update(files[0]).digest('hex').slice(0, 16)}` : ''}`);
}
// A lens on a scope session (#1028, ADR 0055 L5, provisional): the demands of a relation grouping and of a `subgraph`, the lens after
// the blocks, another revision and a refused shape; the same answer texts in WASM and in the native `layout-command --sessions`.
let lensScopeDiffer = 0;
{
  const base = graph('examples/lens/people.json');
  const nativeCall = request => JSON.parse(execFileSync(native, {input: JSON.stringify(request), maxBuffer: 1 << 30}).toString());
  const blocksOf = demands => nativeCall({op: 'referenceBlocks', graph: base, revision: 7, demands}).blocks;
  const handle = wasmText.open();
  const sent = [], answers = [];
  const ask = request => {
    sent.push(request);
    answers.push(wasmText.session(handle, JSON.stringify(request)));
    return JSON.parse(answers.at(-1));
  };
  let verdict = '';
  const loop = (request, done) => {
    let blocks = [];
    for (let round = 0; round < 20; round++) {
      const answer = ask({...request, blocks, round});
      if (answer.error !== 'demand') { if (!done(answer)) verdict += ` (${request.op}: ${answer.error ?? 'unexpected answer'})`; return round; }
      blocks = [...blocks, ...blocksOf(answer.demand.blocks)];
    }
    verdict += ` (${request.op}: never complete)`;
    return 0;
  };
  loop({op: 'openScope', open: true, revision: 7, scope: {kind: 'neighbourhood', anchors: ['p1'], hops: 0}}, a => a.ok);
  const grouping = [{by: {relation: 'worksAt', container: 'target'}}];
  const render = {strategy: 'layered'};
  const relationRounds = loop({op: 'lens', lens: {grouping, render}, storeRevision: 7}, a => a.ok);
  const subgraph = {seeds: {subtree: 'p1'}, expand: {hops: 2}};
  const subgraphRounds = loop({op: 'lens', lens: {grouping, render, subgraph}, storeRevision: 7}, a => a.ok);
  for (const strategy of ['pack', 'organic']) loop({op: 'lens', lens: {grouping, render: {strategy}, subgraph}, threads: 4}, a => a.ok);
  if (!(relationRounds && subgraphRounds)) verdict += ' (no demand)';
  if (ask({op: 'lens', lens: {grouping, render}, storeRevision: 8}).error !== 'stale') verdict += ' (another revision is not stale)';
  if (ask({op: 'lens', lens: {grouping, render, subgraph: {seeds: {query: 'MATCH (n) RETURN n'}}}}).ok !== false) verdict += ' (a query seed is not refused)';
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...sent.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  if (binary.join('\n') !== answers.join('\n')) verdict += ' (native command and WASM answer differently)';
  if (verdict) { lensScopeDiffer++; console.error(`lens on a scope session:${verdict}`); }
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} lens on a scope session (${sent.length} requests)${digest ? `  ${hash}` : ''}`);
}
// ADR 0023 D1 (provisional): `sceneDifference` in a session and between two snapshots. Every answer text must be the same
// bytes in WASM, in the native `layout-command` and, with --node, in the native Node module; applying each difference must
// give the scene `scene` answers, and a difference asked from another version is refused.
let sceneDifferenceDiffer = 0;
{
  const small = graph('examples/fixtures/small.json');
  const handle = wasmText.open();
  const script = [], answers = [];
  const ask = request => { script.push(request); answers.push(wasmText.session(handle, JSON.stringify(request))); return JSON.parse(answers.at(-1)); };
  ask({op: 'import', graph: small, limit: 100, scene: false});
  let held = applySceneDifference(null, ask({op: 'sceneDifference'}));
  const first = held.version;
  let verdict = '';
  for (const edit of [{op: 'toggle', nodeId: 'root'}, {op: 'toggle', nodeId: 'root'}, {op: 'direction', nodeId: null, direction: 'tb'}]) {
    ask({...edit, scene: false});
    held = applySceneDifference(held, ask({op: 'sceneDifference', from: held.version}));
    if (JSON.stringify(held.scene) !== JSON.stringify(ask({op: 'scene'}).scene)) verdict += ` (${edit.op}: not the later scene)`;
  }
  if (ask({op: 'sceneDifference', from: first}).reason !== 'otherVersion') verdict += ' (another version is not refused)';
  // #1233: the whole scene where the difference would not be shorter (the toggle of the root on this graph), and a byte cap
  // that the kept scene does not fit (`tooLarge`, the version held before stays).
  ask({op: 'toggle', nodeId: 'root', scene: false});
  const whole = ask({op: 'sceneDifference', from: held.version});
  if (whole.reason !== 'differenceNotSmaller' || !whole.scene) verdict += ' (no whole scene where the difference is not shorter)';
  held = applySceneDifference(held, whole);
  // The collapsed scene is kept; capped at what the session holds, the expanded one does not fit.
  ask({op: 'sessionLimit', maxBytes: ask({op: 'sessionLimit'}).bytes});
  ask({op: 'toggle', nodeId: 'root', scene: false});
  if (ask({op: 'sceneDifference', from: held.version}).error !== 'tooLarge') verdict += ' (a kept scene over the cap is not refused)';
  wasmText.close(handle);
  const lines = [{session: 'open'}, ...script.map(request => ({session: 1, request}))];
  const binary = execFileSync(native, ['--sessions'], {input: lines.map(l => JSON.stringify(l)).join('\n') + '\n', maxBuffer: 1 << 30})
    .toString().trim().split('\n').slice(1);
  if (binary.join('\n') !== answers.join('\n')) verdict += ' (native command and WASM answer differently)';
  if (node) {
    const session = await node.openSession();
    for (let i = 0; i < script.length; i++) {
      if (await session.text(JSON.stringify(script[i])) !== answers[i]) verdict += ` (native module differs: ${script[i].op} #${i})`;
    }
    await session.close();
  }
  const snapshot = run({op: 'import', graph: small, limit: 100}).snapshot;
  const toggled = run({op: 'toggle', snapshot, nodeId: 'root', expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion}).snapshot;
  for (const request of [{op: 'sceneDifference', snapshot}, {op: 'sceneDifference', base: snapshot, snapshot: toggled}]) {
    const body = JSON.stringify(request);
    const mine = wasmText.run(body);
    if (execFileSync(native, {input: body, maxBuffer: 1 << 30}).toString().trim() !== mine || (node && await node.text(body) !== mine)) verdict += ' (without a session: not the same bytes)';
    answers.push(mine);
  }
  if (verdict) { sceneDifferenceDiffer = 1; console.error(`scene difference:${verdict}`); }
  const hash = createHash('sha256').update(answers.join('\n')).digest('hex').slice(0, 16);
  console.log(`${verdict ? 'DIFFERENT' : 'same     '} scene difference (${answers.length} answers)${digest ? `  ${hash}` : ''}`);
}
console.log(`${process.platform}-${process.arch}: ${requests.length - differ} of ${requests.length} identical between native and WASM`);
process.exit(differ || nodeSessionsDiffer || viewsDiffer || batchDiffer || foldDiffer || nowDiffer || simulateDiffer || heldDiffer || recordDiffer || buildDiffer || capDiffer || scopeDiffer || scopeDefaultDiffer || openEndsDiffer || levelsDiffer || expandDiffer || graphFormDiffer || compactDeltaDiffer || compactCapDiffer || compactPathDiffer || pendingExportDiffer || refreshDiffer || pageDiffer || subtreeDiffer || subtreeBlocksDiffer || evictDiffer || labelsDiffer || payloadDiffer || fieldsDiffer || binaryDiffer || pendingFileDiffer || graphFileDiffer || recordSourceDiffer || columnsDiffer || lensStateDiffer || checkpointDiffer || lensScopeDiffer || sceneDifferenceDiffer ? 1 : 0);
