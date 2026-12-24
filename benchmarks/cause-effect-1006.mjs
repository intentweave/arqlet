// Provisional (#1006): a cause-effect graph of 12 causes, 8 gates and 6 effects, generated from a seed, laid out by the native
// `layout-command` with the default options, with `causeEffectOptions(graph)` (causes first layer, effects last) and with
// `causeEffectOptions(graph, {orderBy: 'no'})` (the same, and the causes and effects in the order of a field, here a random numbering).
// Crossings, bends and area are computed here from the scene's routes and bounds (crossings: proper intersections of segments of two
// routes; bends: interior points of routes; area: the scene's width times height). Judged as DEFAULT_OBJECTIVES do: crossings, then bends.
//
//   cargo build --profile fast -p arqlet-runtime --bin layout-command
//   node benchmarks/cause-effect-1006.mjs [--seeds 20]
//
// `LAYOUT_COMMAND` names another build. Layouts are deterministic: one run per seed and variant is enough.
import {spawnSync} from 'node:child_process';
import {causeEffectOptions} from '../packages/viewer/cause-effect.js';

const args = process.argv.slice(2), at = args.indexOf('--seeds');
const SEEDS = at >= 0 ? Number(args[at + 1]) : 20;
const command = process.env.LAYOUT_COMMAND ?? new URL('../target/fast/layout-command', import.meta.url).pathname;

function rng(seed) {   // mulberry32
  let a = seed >>> 0;
  return () => { a = (a + 0x6D2B79F5) >>> 0; let t = a; t = Math.imul(t ^ (t >>> 15), t | 1); t ^= t + Math.imul(t ^ (t >>> 7), t | 61); return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
}

/** 12 causes, 8 gates (AND, OR or NOT; two or three inputs, one for NOT, from causes and earlier gates), 6 effects (each fed by one gate; every gate leads somewhere). */
export function generate(seed) {
  const r = rng(seed), pick = a => a[Math.floor(r() * a.length)];
  const causes = Array.from({length: 12}, (_, i) => `C${i + 1}`), gates = Array.from({length: 8}, (_, i) => `G${i + 1}`), effects = Array.from({length: 6}, (_, i) => `E${i + 1}`);
  const edges = [], used = new Set(), fed = new Set();
  const edge = (source, target) => { edges.push({id: `${r() < 0.2 && target.startsWith('G') ? 'neg' : 'f'}:${source}:${target}`, kind: 'flow', source, target}); used.add(source); fed.add(target); };
  const label = {};
  gates.forEach((g, i) => {
    label[g] = i % 4 === 3 ? 'NOT' : r() < 0.5 ? 'AND' : 'OR';
    const pool = [...causes, ...causes, ...gates.slice(0, i)], chosen = new Set(), n = label[g] === 'NOT' ? 1 : 2 + (r() < 0.4 ? 1 : 0);
    while (chosen.size < n) chosen.add(pick(pool));
    for (const s of chosen) edge(s, g);
  });
  for (const c of causes) if (!used.has(c)) edge(c, pick(gates.filter(g => label[g] !== 'NOT')));
  const sinks = gates.filter(g => !used.has(g));
  effects.forEach((e, i) => edge(sinks[i] ?? pick(gates.slice(4)), e));
  for (const g of sinks.slice(effects.length)) edge(g, pick(effects));
  const numbers = causes.concat(effects).map(id => [id, r()]);
  const no = Object.fromEntries(numbers);
  // Negated edges (`neg:`) get the kind `negated` as the preset draws them.
  for (const e of edges) if (e.id.startsWith('neg:')) e.kind = 'negated';
  const nodes = [...causes.map(id => ({id, kind: 'cause', label: id, parentId: null, no: no[id]})), ...gates.map(id => ({id, kind: 'gate', label: label[id], parentId: null, shape: 'circle'})),
    ...effects.map(id => ({id, kind: 'effect', label: id, parentId: null, no: no[id]}))];
  return {defaultDirection: 'lr', nodes, edges};
}

function call(request) {
  const out = spawnSync(command, [], {input: JSON.stringify(request), encoding: 'utf8', maxBuffer: 1 << 30});
  const answer = JSON.parse(out.stdout);
  if (!answer.ok) throw Error(answer.error);
  return answer;
}

function cross(p, q, r, s) {
  const d = (a, b, c) => (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
  const [d1, d2, d3, d4] = [d(r, s, p), d(r, s, q), d(p, q, r), d(p, q, s)];
  return d1 * d2 < 0 && d3 * d4 < 0;
}

export function measure(scene, graph) {
  const complete = graph.edges.every(e => { const r = scene.routes.find(x => x.id === e.id); return r && r.source === e.source && r.target === e.target && r.points.length >= 2; });
  let crossings = 0, bends = 0;
  for (const [i, a] of scene.routes.entries()) {
    bends += Math.max(0, a.points.length - 2);
    for (const b of scene.routes.slice(i + 1)) for (let j = 1; j < a.points.length; j++) for (let k = 1; k < b.points.length; k++) if (cross(a.points[j - 1], a.points[j], b.points[k - 1], b.points[k])) crossings++;
  }
  return {crossings, bends, area: Math.round(scene.bounds.width * scene.bounds.height), complete};
}

const variants = [['default options', () => ({})], ['causeEffectOptions', g => causeEffectOptions(g)], ['causeEffectOptions, orderBy no', g => causeEffectOptions(g, {orderBy: 'no'})]];
if (import.meta.url === `file://${process.argv[1]}`) {
  const rows = variants.map(() => []);
  for (let seed = 1; seed <= SEEDS; seed++) {
    const graph = generate(seed);
    variants.forEach(([, options], v) => {
      const {snapshot} = call({op: 'import', graph, limit: graph.nodes.length, options: options(graph)});
      const m = measure(call({op: 'scene', snapshot}).scene, graph);
      if (!m.complete) throw Error(`seed ${seed}: an edge is missing or reversed`);
      rows[v].push(m);
    });
  }
  const sum = (a, k) => a.reduce((s, m) => s + m[k], 0), mean = (a, k) => (sum(a, k) / a.length).toFixed(1);
  console.log(`seeds 1..${SEEDS}, 12 causes, 8 gates, 6 effects\n`);
  console.log('| variant | crossings (mean, total) | bends (mean, total) | area (mean) |\n|---|---|---|---|');
  variants.forEach(([name], v) => console.log(`| ${name} | ${mean(rows[v], 'crossings')}, ${sum(rows[v], 'crossings')} | ${mean(rows[v], 'bends')}, ${sum(rows[v], 'bends')} | ${Math.round(sum(rows[v], 'area') / SEEDS)} |`));
  console.log('\nper seed (crossings/bends/area):');
  for (let s = 0; s < SEEDS; s++) console.log(`seed ${s + 1}: ${variants.map((_, v) => `${rows[v][s].crossings}/${rows[v][s].bends}/${rows[v][s].area}`).join('  |  ')}`);
  const wins = (a, b) => rows[a].filter((m, s) => m.crossings < rows[b][s].crossings || (m.crossings === rows[b][s].crossings && m.bends < rows[b][s].bends)).length;
  console.log(`\nseeds where causeEffectOptions is better than default (crossings, then bends): ${wins(1, 0)}; worse: ${wins(0, 1)}`);
}
