#!/usr/bin/env node
// Shortest-path semantics across stores (evaluation only, #514 follow-up): Arqlet's shortestPath and allShortestPaths against the
// pinned external stores Relate and Grafeo (benchmarks/eval/oracle-stores/package.json, relate-driver/Cargo.toml). The engine is not
// changed; no new dependency (Node built-ins and the packages the store harness already pins). Synthetic data only. Not in CI.
//
//   node benchmarks/eval/oracle-stores/shortest-semantics.mjs [--seeds 6] [--pairs 2] [--out PREFIX] [--md FILE]
//        [--systems arqlet,relate,grafeo] [--families core,pin,...] [--timeout 30000] [--arqlet-bin PATH] [--relate-bin PATH]
//   node --test benchmarks/eval/oracle-stores/shortest-semantics.test.mjs     (the reference oracle and the classifier)
//
// Cases: (1) seeded random multigraphs like crates/query-cypher/tests/bidirectional.rs (self-loops, parallel edges, cycles, two edge
// types, an isolated node), the families listed in FAMILIES, each with a reference computed here from the definition (edge-unique
// trails); (2) the shortest-path cases of examples/cypher (cases.jsonl, generated.jsonl with the regression corpus), run as written.
// Per case and system: refused or not (error class), the signature of the answer (shortestPath: row count, length, validity against
// the reference; allShortestPaths: the set of node and edge id sequences), row order as information. The classes are in classify().
//
// Arqlet runs through the arqlet-query CLI (cargo build --profile fast -p arqlet-query-cli), Relate through relate-driver (a child
// process, built to target/relate-driver), Grafeo in a worker child process (@grafeo-db/js). LadybugDB is not run (arm64 libssl missing).
import {spawn, spawnSync, execFileSync} from 'node:child_process';
import {createInterface} from 'node:readline';
import {existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join, resolve} from 'node:path';
import os from 'node:os';

const HERE = import.meta.dirname;
const ROOT = resolve(HERE, '../../..');
const SELF = import.meta.filename;

// ---------------------------------------------------------------------------------------------------------------- generators

class Rng {
  constructor(seed) { this.s = BigInt.asUintN(64, BigInt(seed) * 0x2545f4914f6cdd1dn | 1n); }
  below(n) {
    this.s = BigInt.asUintN(64, this.s + 0x9e3779b97f4a7c15n);
    let z = this.s;
    z = BigInt.asUintN(64, (z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n);
    z = BigInt.asUintN(64, (z ^ (z >> 27n)) * 0x94d049bb133111ebn);
    return Number((z ^ (z >> 31n)) % BigInt(n));
  }
}

/** The graph of bidirectional.rs (6..14 nodes, about 1..2 edges per node, types A (2/3) and B), plus labels A/B, the property `w`
 *  on nodes and edges, and one isolated node `n<N>` (so that "no path" exists in every graph). */
export function randomGraph(seed) {
  const rng = new Rng(seed);
  const n = 6 + rng.below(9);
  const m = n + rng.below(n + 4);
  const edges = [];
  for (let i = 0; i < m; i++) {
    const s = rng.below(n), t = rng.below(n), type = rng.below(3) === 0 ? 'B' : 'A';
    edges.push({id: `e${i}`, source: `n${s}`, target: `n${t}`, type, props: {id: `e${i}`, w: rng.below(4)}});
  }
  const nodes = [];
  for (let i = 0; i < n; i++) {
    const label = rng.below(3) === 0 ? 'B' : 'A';
    nodes.push({id: `n${i}`, label, props: {id: `n${i}`, w: rng.below(3), tag: label}});
  }
  nodes.push({id: `n${n}`, label: 'A', props: {id: `n${n}`, w: 0, tag: 'A'}});
  return {name: `rand${seed}`, nodes, edges, isolated: `n${n}`};
}

// ---------------------------------------------------------------------------------------------------------------- reference

const INF = Infinity;
export const RANGES = {
  '*': [1, INF], '*..4': [1, 4], '*0..4': [0, 4], '*1..3': [1, 3], '*0..': [0, INF], '*..1': [1, 1], '*2..4': [2, 4], '*2..': [2, INF],
};

export function adjacency(ds) {
  const adj = {out: new Map(), in: new Map(), both: new Map()};
  for (const nd of ds.nodes) for (const k of Object.keys(adj)) adj[k].set(nd.id, []);
  for (const e of ds.edges) {
    if (!adj.out.has(e.source) || !adj.out.has(e.target)) continue; // unresolved: excluded
    adj.out.get(e.source).push({e, other: e.target});
    adj.in.get(e.target).push({e, other: e.source});
    adj.both.get(e.source).push({e, other: e.target});
    if (e.source !== e.target) adj.both.get(e.target).push({e, other: e.source});
  }
  return adj;
}

/** Every edge-unique trail of the fewest edges in [lo, hi] from a to b (in the direction of the pattern, along the filters), by
 *  iterative deepening with a reachability table: the definition of the paths of allShortestPaths, with no search strategy in it. */
export function shortestTrails(ds, adj, {a, b, dir, edgeOK = () => true, nodeOK = () => true, lo, hi}) {
  const node = new Map(ds.nodes.map(x => [x.id, x]));
  if (!node.has(a) || !node.has(b) || !nodeOK(node.get(a)) || !nodeOK(node.get(b))) return {min: null, paths: []};
  const steps = id => adj[dir].get(id).filter(s => edgeOK(s.e) && nodeOK(node.get(s.other)));
  const lmax = Math.min(hi, ds.nodes.length + ds.edges.length);
  const can = [new Set([b])];
  for (let k = 1; k <= lmax; k++) {
    const prev = can[k - 1], cur = new Set();
    for (const nd of ds.nodes) if (steps(nd.id).some(s => prev.has(s.other))) cur.add(nd.id);
    can.push(cur);
  }
  for (let l = lo; l <= lmax; l++) {
    if (!can[l].has(a)) continue;
    const found = [];
    const used = new Set();
    const walk = (at, left, nodes, edges) => {
      if (left === 0) { if (at === b) found.push({nodes: [...nodes], edges: [...edges]}); return; }
      for (const s of steps(at)) {
        if (used.has(s.e.id) || !can[left - 1].has(s.other)) continue;
        used.add(s.e.id); nodes.push(s.other); edges.push(s.e.id);
        walk(s.other, left - 1, nodes, edges);
        used.delete(s.e.id); nodes.pop(); edges.pop();
      }
    };
    walk(a, l, [a], []);
    if (found.length) return {min: l, paths: found};
  }
  return {min: null, paths: []};
}

export const pathKey = (nodes, edges) => `${nodes.join(',')}|${edges.join(',')}`;

// ---------------------------------------------------------------------------------------------------------------- signatures

/** What a system's rows say, as a string two systems can agree on. `rows` are [nodeIds, edgeIds] (or [null, null]).
 *  mode: 'shortest' (row count, length, path valid against `valid`), 'all' (the set of paths and the count), 'limit' (count, valid). */
export function signature(mode, rows, valid) {
  const real = rows.filter(r => r[0] !== null && r[0] !== undefined);
  const nulls = rows.length - real.length;
  const keys = real.map(r => pathKey(r[0], r[1]));
  if (mode === 'all') return `${rows.length}:${nulls ? 'null' : [...keys].sort().join(';')}`;
  const ok = keys.every(k => valid.has(k));
  if (mode === 'limit') return `${rows.length}:${nulls ? 'null' : ok ? 'ok' : 'invalid'}`;
  return `${rows.length}:${real.length ? real[0][1].length : 'x'}${real.length && !ok ? '!' : ''}${real.length > 1 ? '+' : ''}`;
}

/** Rows [y, nodeIds, edgeIds] of the batch cases: the signature (every row names its y); `refs` has the reference per y. */
export function batchSignature(mode, list, refs, rows) {
  const entries = [];
  if (!rows) {
    for (const y of list) {
      const r = refs.get(y);
      if (r.min === null) continue;
      if (mode === 'all') for (const p of r.paths) entries.push(`${y}|${pathKey(p.nodes, p.edges)}`);
      else entries.push(`${y}:${r.min}`);
    }
  } else {
    for (const [y, ns, es] of rows) {
      if (mode === 'all') entries.push(`${y}|${pathKey(ns, es)}`);
      else { const ok = refs.get(y)?.paths.some(p => pathKey(p.nodes, p.edges) === pathKey(ns, es)); entries.push(`${y}:${es.length}${ok ? '' : '!'}`); }
    }
  }
  return `${entries.length}:${entries.sort().join(';')}`;
}

/** The signature a correct system gives, from the reference. */
export function expectedSignature(mode, ref, optional) {
  if (ref.min === null) return optional ? `1:${mode === 'shortest' ? 'x' : 'null'}` : `0:${mode === 'shortest' ? 'x' : mode === 'limit' ? 'ok' : ''}`;
  if (mode === 'all') return `${ref.paths.length}:${ref.paths.map(p => pathKey(p.nodes, p.edges)).sort().join(';')}`;
  if (mode === 'limit') return '1:ok';
  return `1:${ref.min}`;
}

// ---------------------------------------------------------------------------------------------------------------- classes

/** sig strings: `refused:<class>`, `timeout`, or an answer. Returns the class of the difference among the three systems. */
export function classify({arqlet, relate, grafeo}) {
  const refused = s => s.startsWith('refused:') || s === 'timeout';
  if (arqlet === relate && relate === grafeo) return 'agree';
  const others = [relate, grafeo];
  if (refused(arqlet)) {
    if (others.every(refused)) return 'agree-refused';
    if (others.every(s => !refused(s))) return 'support-gap';
    return 'implementation-defined';
  }
  if (others.every(refused)) return 'implementation-defined';
  if (!refused(relate) && !refused(grafeo) && relate === grafeo) return 'arqlet-deviates';
  return 'implementation-defined';
}

export function errorClass(message) {
  const m = String(message);
  if (/\b(timed out|timeout)\b/i.test(m) && !/hop|step|budget/i.test(m)) return 'timeout';
  if (/CommonEndNodes|start and end nodes are the same/i.test(m)) return 'same-end-nodes';
  if (/syntax|parse|unexpected token|expected .* found|lexical/i.test(m)) return 'syntax';
  if (/unsupported|not supported|not implemented|unimplemented|not yet|cannot be used|does not support|unknown function|unknown procedure/i.test(m)) return 'unsupported';
  if (/hop limit|max[-_ ]?hops|step limit|work budget|row limit|exceeds? the (hop|step|row)/i.test(m)) return 'limit';
  return 'other';
}

// ---------------------------------------------------------------------------------------------------------------- value helpers

const lit = v => typeof v === 'string' ? `'${v.replaceAll('\\', '\\\\').replaceAll("'", "\\'")}'` : typeof v === 'boolean' || typeof v === 'number' ? String(v) : v === null ? 'null' : JSON.stringify(v);
const quote = n => /^[A-Za-z_][A-Za-z0-9_]*$/.test(n) ? n : `\`${n.replaceAll('`', '``')}\``;
const propMap = p => `{${Object.entries(p).map(([k, v]) => `${quote(k)}: ${lit(v)}`).join(', ')}}`;

/** Rows to plain JSON: nodes and edges of the CLI form to their ids, maps unwrapped, integers as numbers. */
export function normalize(v) {
  if (v === null || v === undefined) return null;
  if (Array.isArray(v)) return v.map(normalize);
  if (typeof v === 'object') {
    if ('node' in v && Object.keys(v).length === 1) return v.node;
    if ('edge' in v && Object.keys(v).length === 1) return v.edge;
    if ('map' in v && Object.keys(v).length === 1) return Object.fromEntries(Object.entries(v.map).map(([k, x]) => [k, normalize(x)]));
    if ('path' in v) return {nodes: v.path.nodes.map(normalize), edges: v.path.relationships.map(normalize)};
    if ('_labels' in v || '_source' in v) return v.id ?? null;
    return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, normalize(x)]));
  }
  // Relate gives a path as the Debug text of its value: the ids are the `id` properties in order, nodes before edges.
  if (typeof v === 'string' && v.startsWith('Path(Path {')) {
    const at = v.indexOf('rels: [');
    const [nodes, edges] = [v.slice(0, at), v.slice(at)];
    const ids = t => [...t.matchAll(/\("id", String\("([^"]*)"\)\)/g)].map(m => m[1]);
    return {nodes: ids(nodes), edges: ids(edges)};
  }
  return v;
}

// ---------------------------------------------------------------------------------------------------------------- systems

class ArqletSystem {
  constructor(bin, timeout) { this.bin = bin; this.timeout = timeout; this.dir = mkdtempSync(join(tmpdir(), 'shortest-sem-')); this.name = 'arqlet'; }
  async load(ds) {
    this.graphFile = join(this.dir, 'graph.json');
    this.payloadFile = join(this.dir, 'payload.json');
    const payload = {nodes: {}, edges: {}};
    for (const n of ds.nodes) { const {id, kind, label, ...rest} = n.props; if (Object.keys(rest).length) payload.nodes[n.id] = rest; }
    for (const e of ds.edges) { const {id, kind, ...rest} = e.props; if (Object.keys(rest).length) payload.edges[e.id] = rest; }
    writeFileSync(this.graphFile, JSON.stringify({
      nodes: ds.nodes.map(n => ({id: n.id, kind: n.label, label: n.props.label ?? n.label, parentId: null})),
      edges: ds.edges.map(e => ({id: e.id, kind: e.type, source: e.source, target: e.target})),
    }));
    writeFileSync(this.payloadFile, JSON.stringify(payload));
  }
  async query(q, params = {}) {
    const args = [this.graphFile, q, '--json', '--payload', this.payloadFile];
    for (const [k, v] of Object.entries(params)) args.push('--param', `${k}=${JSON.stringify(v)}`);
    const r = spawnSync(this.bin, args, {encoding: 'utf8', timeout: this.timeout, maxBuffer: 1 << 28});
    if (r.error) return {ok: false, cls: 'timeout', error: String(r.error.message)};
    if (r.status !== 0) { const msg = (r.stderr || r.stdout).trim().replace(/^arqlet-query: /, ''); return {ok: false, cls: errorClass(msg), error: msg}; }
    return {ok: true, rows: JSON.parse(r.stdout).rows.map(row => row.map(normalize))};
  }
  async close() { rmSync(this.dir, {recursive: true, force: true}); }
}

/** A child process with a JSON-lines request/answer protocol, restarted (and its data reloaded) after a timeout. */
class LineProcess {
  constructor(command, args, timeout) { this.command = command; this.args = args; this.timeout = timeout; }
  start() {
    const child = spawn(this.command, this.args, {stdio: ['pipe', 'pipe', 'inherit']});
    const waiting = [];
    this.child = child;
    this.waiting = waiting;
    createInterface({input: child.stdout}).on('line', line => waiting.shift()?.(JSON.parse(line)));
    child.on('exit', () => { for (const w of waiting.splice(0)) w({ok: false, error: 'process exited'}); });
  }
  async call(req) {
    if (!this.child) this.start();
    const child = this.child, waiting = this.waiting;
    return new Promise(resolve => {
      const timer = setTimeout(() => { waiting.length = 0; child.kill('SIGKILL'); if (this.child === child) this.child = null; resolve({ok: false, error: 'timeout', timedOut: true}); }, this.timeout);
      waiting.push(a => { clearTimeout(timer); resolve(a); });
      child.stdin.write(JSON.stringify(req) + '\n');
    });
  }
  stop() { this.child?.kill(); this.child = null; }
}

class RelateSystem {
  constructor(bin, timeout) { this.name = 'relate'; this.p = new LineProcess(bin, [], timeout); }
  async run(text, params) {
    const a = await this.p.call({cmd: 'query', text, ...(params && Object.keys(params).length ? {params} : {})});
    if (a.timedOut) { this.ds && (await this.load(this.ds, true)); return {ok: false, cls: 'timeout', error: 'timeout'}; }
    return a.ok ? {ok: true, rows: a.rows.map(r => r.map(normalize))} : {ok: false, cls: errorClass(a.error), error: a.error};
  }
  async load(ds, reload = false) {
    this.ds = ds;
    if (!reload) this.p.stop();
    else this.p.stop();
    for (const n of ds.nodes) { const a = await this.run(`CREATE (:${quote(n.label)} ${propMap(n.props)})`); if (!a.ok) throw new Error(`relate load: ${a.error}`); }
    for (const e of ds.edges) {
      if (!ds.nodes.some(n => n.id === e.source) || !ds.nodes.some(n => n.id === e.target)) continue;
      const a = await this.run(`MATCH (a {id: ${lit(e.source)}}), (b {id: ${lit(e.target)}}) CREATE (a)-[:${quote(e.type)} ${propMap(e.props)}]->(b)`);
      if (!a.ok) throw new Error(`relate load: ${a.error}`);
    }
  }
  query(q, params) { return this.run(q, params); }
  async close() { this.p.stop(); }
}

class GrafeoSystem {
  constructor(timeout) { this.name = 'grafeo'; this.p = new LineProcess(process.execPath, [SELF, '--grafeo-worker'], timeout); }
  async load(ds) {
    this.ds = ds;
    this.p.stop();
    const a = await this.p.call({cmd: 'load', ds});
    if (!a.ok) throw new Error(`grafeo load: ${a.error}`);
  }
  async query(q, params) {
    const a = await this.p.call({cmd: 'query', q, params: params && Object.keys(params).length ? params : undefined});
    if (a.timedOut) { await this.load(this.ds); return {ok: false, cls: 'timeout', error: 'timeout'}; }
    return a.ok ? {ok: true, rows: a.rows.map(r => r.map(normalize))} : {ok: false, cls: errorClass(a.error), error: a.error};
  }
  async close() { this.p.stop(); }
}

async function grafeoWorker() {
  const {GrafeoDB} = await import(join(HERE, 'node_modules/@grafeo-db/js/index.js'));
  let db;
  const answer = a => process.stdout.write(JSON.stringify(a) + '\n');
  createInterface({input: process.stdin}).on('line', async line => {
    const req = JSON.parse(line);
    try {
      if (req.cmd === 'load') {
        db?.close();
        db = GrafeoDB.create();
        const ids = new Map();
        const byLabel = new Map();
        for (const n of req.ds.nodes) { if (!byLabel.has(n.label)) byLabel.set(n.label, []); byLabel.get(n.label).push(n); }
        for (const [label, list] of byLabel) {
          const made = await db.batchCreateNodesWithProps(label, list.map(n => n.props));
          list.forEach((n, i) => ids.set(n.id, made[i]));
        }
        await db.batchCreateEdges(req.ds.edges.filter(e => ids.has(e.source) && ids.has(e.target)).map(e => ({src: ids.get(e.source), dst: ids.get(e.target), type: e.type, properties: e.props})));
        answer({ok: true});
      } else {
        const r = await db.executeLanguage('cypher', req.q, req.params);
        answer({ok: true, rows: r.rows()});
      }
    } catch (e) { answer({ok: false, error: String(e?.message ?? e)}); }
  });
}

// ---------------------------------------------------------------------------------------------------------------- cases

const PROJ = '[n IN nodes(p) | n.id] AS ns, [r IN relationships(p) | r.id] AS es';
const ARROWS = {out: ['-', '->'], in: ['<-', '-'], both: ['-', '-']};
const TYPES = [['', null], [':A', new Set(['A'])], [':A|B', new Set(['A', 'B'])]];
const FNS = ['shortestPath', 'allShortestPaths'];
const DIRS = ['out', 'in', 'both'];

/** A case with a reference: the query text (with the projection of PROJ), and what a correct system answers. */
function refCase(ds, adj, fam, id, tags, text, ref, {optional = false, mode, params, alt, alt2} = {}) {
  const fn = tags.fn;
  const m = mode ?? (fn === 'allShortestPaths' ? 'all' : 'shortest');
  const refs = [ref, ...(alt ? [alt] : []), ...(alt2 ? [alt2] : [])];
  return {id, family: fam, tags, tieOpen: !!tags.ambiguous, ds: ds.name, query: text.replace('@P', PROJ), params: params ?? {}, mode: m, optional, refs,
    valid: new Set(refs.flatMap(r => r.paths.map(p => pathKey(p.nodes, p.edges)))), expected: refs.map(r => expectedSignature(m, r, optional))};
}

export const FAMILIES = ['core', 'pin', 'start-end', 'no-path', 'filters', 'optional', 'where-path', 'limit1', 'batch'];

export function randomCases(seeds, pairs, families = FAMILIES) {
  const out = [];
  const want = f => families.includes(f);
  for (let seed = 1; seed <= seeds; seed++) {
    const ds = randomGraph(seed), adj = adjacency(ds);
    const rng = new Rng(seed + 9000);
    const real = ds.nodes.length - 1;
    const pick = () => `n${rng.below(real)}`;
    const pairList = Array.from({length: pairs}, () => [pick(), pick()]);
    const withDistinct = pairList.map(([a, b], i) => i === 0 && a === b ? [a, `n${(Number(a.slice(1)) + 1) % real}`] : [a, b]);
    // Start equal to end: only a zero-length path (min 0) answers; a closed trail never does (the rule the three systems and Neo4j
    // share where they answer at all; Relate refuses the call). Everything else is the definition (shortestTrails).
    const ref = (a, b, dir, o = {}) => (a === b && (o.lo ?? 1) > 0 ? {min: null, paths: []} : shortestTrails(ds, adj, {a, b, dir, lo: 1, hi: INF, ...o}));
    const refR = (a, b, dir, range, o = {}) => ref(a, b, dir, {lo: RANGES[range][0], hi: RANGES[range][1], ...o});
    const patt = (dir, rel, a, b) => `(a {id: '${a}'})${ARROWS[dir][0]}[${rel}]${ARROWS[dir][1]}(b {id: '${b}'})`;
    for (const [a, b] of withDistinct) {
      for (const dir of DIRS) for (const fn of FNS) {
        const tag = x => ({fn, dir, a, b, ...x});
        if (want('core')) {
          for (const [types, set] of TYPES) for (const range of Object.keys(RANGES)) {
            const r = refR(a, b, dir, range, {edgeOK: e => !set || set.has(e.type)});
            out.push(refCase(ds, adj, 'core', `core/${ds.name}/${a}-${b}/${fn}/${dir}/${types || 'any'}/${range}`, tag({types: types || 'any', range}),
              `MATCH p = ${fn}(${patt(dir, `${types}${range}`, a, b)}) RETURN @P`, r));
          }
        }
        if (want('pin')) {
          const r = refR(a, b, dir, '*');
          const rel = '*';
          const [l, rr] = ARROWS[dir];
          const variants = {
            map: [`MATCH p = ${fn}((a {id: '${a}'})${l}[${rel}]${rr}(b {id: '${b}'})) RETURN @P`, {}],
            where: [`MATCH p = ${fn}((a {id: '${a}'})${l}[${rel}]${rr}(b)) WHERE b.id = '${b}' RETURN @P`, {}],
            'where-flipped': [`MATCH p = ${fn}((a {id: '${a}'})${l}[${rel}]${rr}(b)) WHERE '${b}' = b.id AND 1 = 1 RETURN @P`, {}],
            'where-in': [`MATCH p = ${fn}((a {id: '${a}'})${l}[${rel}]${rr}(b)) WHERE b.id IN ['${b}'] RETURN @P`, {}],
            'where-both': [`MATCH p = ${fn}((a)${l}[${rel}]${rr}(b)) WHERE a.id = '${a}' AND b.id = '${b}' RETURN @P`, {}],
            param: [`MATCH p = ${fn}((a {id: $x})${l}[${rel}]${rr}(b {id: $y})) RETURN @P`, {x: a, y: b}],
            'param-where': [`MATCH p = ${fn}((a {id: '${a}'})${l}[${rel}]${rr}(b)) WHERE b.id = $y RETURN @P`, {y: b}],
            'match-then': [`MATCH (a {id: '${a}'}) MATCH (b {id: '${b}'}) MATCH p = ${fn}((a)${l}[${rel}]${rr}(b)) RETURN @P`, {}],
          };
          for (const [name, [text, params]] of Object.entries(variants)) out.push(refCase(ds, adj, 'pin', `pin/${ds.name}/${a}-${b}/${fn}/${dir}/${name}`, tag({pin: name}), text, r, {params}));
        }
        if (want('filters')) {
          for (const [rel, edgeOK, nodeOK, name] of [
            [':A*..4 {w: 1}', e => e.type === 'A' && e.props.w === 1, undefined, 'rel-prop-typed'],
            ['*{w: 1}', e => e.props.w === 1, undefined, 'rel-prop'],
            ['*..3 {w: 1}', e => e.props.w === 1, undefined, 'rel-prop-bounded'],
          ]) {
            const r = ref(a, b, dir, {edgeOK, lo: 1, hi: rel.includes('*..4') ? 4 : rel.includes('*..3') ? 3 : INF});
            out.push(refCase(ds, adj, 'filters', `filters/${ds.name}/${a}-${b}/${fn}/${dir}/${name}`, tag({filter: name}), `MATCH p = ${fn}(${patt(dir, rel, a, b)}) RETURN @P`, r));
          }
          const node = ds.nodes.find(x => x.id === b);
          const [l, rr] = ARROWS[dir];
          const wantLabel = node.label === 'A' ? 'B' : 'A';
          for (const [lab, name] of [[node.label, 'end-label-match'], [wantLabel, 'end-label-mismatch']]) {
            const r = ref(a, b, dir, {nodeOK: () => true});
            const rr2 = lab === node.label ? r : {min: null, paths: []};
            out.push(refCase(ds, adj, 'filters', `filters/${ds.name}/${a}-${b}/${fn}/${dir}/${name}`, tag({filter: name}),
              `MATCH p = ${fn}((a {id: '${a}'})${l}[*]${rr}(b:${lab} {id: '${b}'})) RETURN @P`, rr2));
          }
          const [pl, pr] = ARROWS[dir];
          const wv = node.props.w;
          for (const [w, name] of [[wv, 'end-prop-match'], [wv + 1, 'end-prop-mismatch']]) {
            const r = ref(a, b, dir);
            out.push(refCase(ds, adj, 'filters', `filters/${ds.name}/${a}-${b}/${fn}/${dir}/${name}`, tag({filter: name}),
              `MATCH p = ${fn}((a {id: '${a}'})${pl}[*]${pr}(b {id: '${b}', w: ${w}})) RETURN @P`, w === wv ? r : {min: null, paths: []}));
          }
        }
        if (want('optional')) {
          const [l, rr] = ARROWS[dir];
          for (const [x, y, name] of [[a, b, 'pair'], [a, ds.isolated, 'no-path']]) {
            const r = ref(x, y, dir);
            out.push(refCase(ds, adj, 'optional', `optional/${ds.name}/${x}-${y}/${fn}/${dir}/${name}`, tag({optional: name, b: y}),
              `MATCH (a {id: '${x}'}), (b {id: '${y}'}) OPTIONAL MATCH p = ${fn}((a)${l}[*]${rr}(b)) RETURN @P`, r, {optional: true}));
            out.push(refCase(ds, adj, 'optional', `optional/${ds.name}/${x}-${y}/${fn}/${dir}/${name}-alone`, tag({optional: `${name}-alone`, b: y}),
              `OPTIONAL MATCH p = ${fn}((a {id: '${x}'})${l}[*]${rr}(b {id: '${y}'})) RETURN @P`, r, {optional: true}));
          }
        }
        if (want('where-path')) {
          const [l, rr] = ARROWS[dir];
          for (const k of [0, 1, 2]) {
            const preds = [
              [`all(r IN relationships(p) WHERE r.w <> ${k})`, {edgeOK: e => e.props.w !== k}, 'all-rel'],
              [`none(r IN relationships(p) WHERE r.w = ${k})`, {edgeOK: e => e.props.w !== k}, 'none-rel'],
              [`none(n IN nodes(p) WHERE n.w = ${k})`, {nodeOK: x => x.props.w !== k}, 'none-node'],
              [`all(n IN nodes(p) WHERE n.tag = 'A')`, {nodeOK: x => x.props.tag === 'A'}, 'all-node-tag'],
              // The same predicates without all()/none()/any(), which Arqlet's function table lacks: a list comprehension and size().
              [`size([r IN relationships(p) WHERE r.w = ${k}]) = 0`, {edgeOK: e => e.props.w !== k}, 'size-rel'],
              [`size([n IN nodes(p) WHERE n.w = ${k}]) = 0`, {nodeOK: x => x.props.w !== k}, 'size-node'],
            ];
            if (k > 0 && !(preds.length)) continue;
            for (const [text, during, name] of preds) {
              if (name === 'all-node-tag' && k > 0) continue;
              const after = ref(a, b, dir, {lo: 1, hi: 5});
              const keep = p => {
                const nodesOk = p.nodes.every(id => (during.nodeOK ?? (() => true))(ds.nodes.find(x => x.id === id)));
                const edgesOk = p.edges.every(id => (during.edgeOK ?? (() => true))(ds.edges.find(x => x.id === id)));
                return nodesOk && edgesOk;
              };
              const afterFiltered = {min: after.min, paths: after.paths.filter(keep)};
              if (!afterFiltered.paths.length) { afterFiltered.min = null; afterFiltered.paths = []; }
              const duringRef = ref(a, b, dir, {...during, lo: 1, hi: 5});
              // shortestPath picks one of the equally short paths and then the WHERE filters it: with some of them clean, either answer is possible.
              const ambiguous = fn === 'shortestPath' && afterFiltered.paths.length > 0 && afterFiltered.paths.length < after.paths.length;
              const bites = ambiguous || JSON.stringify(duringRef) !== JSON.stringify(afterFiltered);
              out.push(refCase(ds, adj, 'where-path', `where-path/${ds.name}/${a}-${b}/${fn}/${dir}/${name}-${k}`, tag({pred: name, k, bites, ambiguous}),
                `MATCH p = ${fn}((a {id: '${a}'})${l}[*..5]${rr}(b {id: '${b}'})) WHERE ${text} RETURN @P`, duringRef, {alt: afterFiltered, alt2: ambiguous ? {min: null, paths: []} : undefined}));
            }
          }
        }
        if (want('limit1')) {
          const [l, rr] = ARROWS[dir];
          const r = ref(a, b, dir);
          out.push(refCase(ds, adj, 'limit1', `limit1/${ds.name}/${a}-${b}/${fn}/${dir}`, tag({}), `MATCH p = ${fn}((a {id: '${a}'})${l}[*]${rr}(b {id: '${b}'})) RETURN @P LIMIT 1`, r, {mode: 'limit'}));
          const rf = ref(a, b, dir, {lo: 1, hi: 3});
          out.push(refCase(ds, adj, 'limit1', `limit1/${ds.name}/${a}-${b}/${fn}/${dir}/bounded`, tag({range: '*..3'}), `MATCH p = ${fn}((a {id: '${a}'})${l}[*..3]${rr}(b {id: '${b}'})) RETURN @P LIMIT 1`, rf, {mode: 'limit'}));
        }
      }
      if (want('start-end')) {
        for (const dir of DIRS) for (const fn of FNS) for (const range of Object.keys(RANGES)) {
          const r = refR(a, a, dir, range);
          out.push(refCase(ds, adj, 'start-end', `start-end/${ds.name}/${a}/${fn}/${dir}/${range}`, {fn, dir, a, b: a, range}, `MATCH p = ${fn}(${patt(dir, range, a, a)}) RETURN @P`, r));
        }
      }
      if (want('no-path')) {
        for (const dir of DIRS) for (const fn of FNS) for (const range of ['*', '*..4', '*0..', '*2..']) {
          const r = refR(a, ds.isolated, dir, range);
          out.push(refCase(ds, adj, 'no-path', `no-path/${ds.name}/${a}/${fn}/${dir}/${range}`, {fn, dir, a, b: ds.isolated, range}, `MATCH p = ${fn}(${patt(dir, range, a, ds.isolated)}) RETURN @P`, r));
        }
      }
    }
    if (want('batch')) {
      // Rows that share a start or an end (#429): many ends of one start, many starts of one end; a repeated id and the isolated node among them.
      const hub = pick();
      const picks = Array.from({length: 5}, pick).map(x => x === hub ? ds.isolated : x);
      const lists = {plain: [...picks, ds.isolated, picks[0]], 'with-start-equal-end': [...picks, hub, ds.isolated, picks[0]]};
      for (const [listName, list] of Object.entries(lists)) {
      const lit = `[${list.map(x => `'${x}'`).join(', ')}]`;
      for (const dir of DIRS) for (const fn of FNS) for (const range of ['*', '*..4', '*0..']) {
        const [l, rr] = ARROWS[dir];
        const [lo, hi] = RANGES[range];
        const mode = fn === 'allShortestPaths' ? 'all' : 'shortest';
        for (const form of ['many-ends', 'many-starts']) {
          const refs = new Map(list.map(y => [y, form === 'many-ends' ? (hub === y && lo > 0 ? {min: null, paths: []} : shortestTrails(ds, adj, {a: hub, b: y, dir, lo, hi})) : (hub === y && lo > 0 ? {min: null, paths: []} : shortestTrails(ds, adj, {a: y, b: hub, dir, lo, hi}))]));
          const text = form === 'many-ends'
            ? `MATCH (a {id: '${hub}'}) UNWIND ${lit} AS y MATCH (b {id: y}) MATCH p = ${fn}((a)${l}[${range}]${rr}(b)) RETURN y, @P`
            : `UNWIND ${lit} AS x MATCH (a {id: x}) MATCH (b {id: '${hub}'}) MATCH p = ${fn}((a)${l}[${range}]${rr}(b)) RETURN x, @P`;
          out.push({id: `batch/${ds.name}/${hub}/${fn}/${dir}/${range}/${form}/${listName}`, family: 'batch', tags: {fn, dir, range, form, list: listName}, ds: ds.name, query: text.replace('@P', PROJ), params: {},
            mode, batch: {list, refs}, expected: [batchSignature(mode, list, refs)]});
        }
      }
      }
    }
    out.datasets ??= new Map();
    out.datasets.set(ds.name, ds);
  }
  return out;
}

// ---------------------------------------------------------------------------------------------------------------- fixtures

function fixtureDataset(name, graphFile, payloadFile) {
  const g = JSON.parse(readFileSync(graphFile, 'utf8'));
  const payload = payloadFile ? JSON.parse(readFileSync(payloadFile, 'utf8')) : {nodes: {}, edges: {}};
  const nodes = g.nodes.map(n => ({id: n.id, label: n.kind, props: {id: n.id, kind: n.kind, label: n.label, ...(payload.nodes?.[n.id] ?? {})}}));
  const known = new Set(nodes.map(n => n.id));
  const edges = g.edges.filter(e => known.has(e.source) && known.has(e.target)).map(e => ({id: e.id, source: e.source, target: e.target, type: e.kind, props: {id: e.id, kind: e.kind, ...(payload.edges?.[e.id] ?? {})}}));
  return {name, nodes, edges};
}

function generatedDataset(g) {
  const nodes = g.nodes.map(n => ({id: n.id, label: n.label, props: {id: n.id, w: n.w}}));
  const edges = g.edges.map(e => ({id: e.id, source: `n${e.source}`, target: `n${e.target}`, type: e.type, props: {id: e.id, w: e.w}}));
  return {name: `gen${g.seed}`, nodes, edges};
}

const hasPathContent = q => /\bp\b/.test(q.replace(/\b(length|count)\(p\)/g, '').replace(/MATCH\s+p\s*=|OPTIONAL MATCH\s+p\s*=/g, '').replace(/\bshortestPath\b/g, ''));

// The pinned rows of a path value name nodes and edges as 'node 0' (positions), not ids: not comparable, so only the systems are compared.
const comparable = rows => rows === undefined || JSON.stringify(rows).includes('"path"') ? undefined : rows.map(r => r.map(normalize));

export function givenCases() {
  const cy = join(ROOT, 'examples/cypher');
  const datasets = new Map();
  const cases = [];
  const ds = (name, file, payload) => { if (!datasets.has(name)) datasets.set(name, fixtureDataset(name, join(cy, 'graphs', file), payload && join(cy, 'payloads', payload))); return name; };
  for (const line of readFileSync(join(cy, 'cases.jsonl'), 'utf8').split('\n').filter(Boolean)) {
    const c = JSON.parse(line);
    if (!/shortest/i.test(c.query)) continue;
    const name = ds(c.graph, `${c.graph}.json`, c.payload ? `${c.payload}.json` : undefined);
    cases.push({id: `fixture/${c.id}`, family: 'fixture', ds: name, query: c.query, params: {}, expected: comparable(c.rows), ordered: c.ordered, oracleStatus: c.status, tieOpen: !/allShortestPaths/.test(c.query) && hasPathContent(c.query)});
  }
  const gens = new Map();
  const seen = new Set();
  for (const line of readFileSync(join(cy, 'generated.jsonl'), 'utf8').split('\n').filter(Boolean)) {
    const c = JSON.parse(line);
    if (c.kind === 'graph') { const d = generatedDataset(c); gens.set(c.seed, d); datasets.set(d.name, d); }
    else if (c.kind === 'case' && /shortest/i.test(c.query)) {
      const key = `${c.seed}\n${c.query}`;
      if (seen.has(key)) continue;
      seen.add(key);
      cases.push({id: `generated/${c.id}@gen${c.seed}`, family: c.id.startsWith('reg-') ? 'regression' : 'generated', ds: `gen${c.seed}`, query: c.query, params: {}, expected: comparable(c.rows), ordered: c.ordered, oracleStatus: 'supported', tieOpen: !/allShortestPaths/.test(c.query) && hasPathContent(c.query)});
    }
  }
  cases.datasets = datasets;
  return cases;
}

// ---------------------------------------------------------------------------------------------------------------- run

// The order of collect() is unspecified: lists of scalars are compared sorted when the query collects.
function rowsSignature(rows, query = '') {
  const fix = v => Array.isArray(v) && /collect\(/.test(query) && v.every(x => x === null || typeof x !== 'object') ? [...v].sort() : v;
  return JSON.stringify(rows.map(r => JSON.stringify(r.map(fix))).sort());
}

function judge(c, answer) {
  if (!answer.ok) return {sig: answer.cls === 'timeout' ? 'timeout' : `refused:${answer.cls}`, refused: true};
  if (c.batch) {
    const sig = batchSignature(c.mode, c.batch.list, c.batch.refs, answer.rows);
    return {sig, refused: false, correct: c.expected.includes(sig), n: answer.rows.length, matched: c.expected.map((e, i) => e === sig ? i : -1).filter(i => i >= 0)};
  }
  if (c.refs) {
    const bad = answer.rows.find(r => !Array.isArray(r) || r.length !== (c.batch ? 3 : 2));
    if (bad) throw new Error(`row shape: expected ${c.batch ? 3 : 2} columns in ${c.id}, got ${JSON.stringify(bad)}`);
    const rows = answer.rows;
    const sig = signature(c.mode, rows, c.valid);
    return {sig, refused: false, correct: c.expected.includes(sig), n: rows.length, matched: c.expected.map((e, i) => e === sig ? i : -1).filter(i => i >= 0)};
  }
  const sig = rowsSignature(answer.rows, c.query);
  const want = c.expected ? rowsSignature(c.expected, c.query) : null;
  return {sig, refused: false, correct: want === null ? null : sig === want, n: answer.rows.length};
}

export function parseArgs(argv) {
  const o = {seeds: 6, pairs: 2, systems: ['arqlet', 'relate', 'grafeo'], families: FAMILIES, timeout: 20000, given: true};
  for (let i = 0; i < argv.length; i++) {
    const k = argv[i];
    if (k === '--seeds') o.seeds = Number(argv[++i]);
    else if (k === '--pairs') o.pairs = Number(argv[++i]);
    else if (k === '--out') o.out = argv[++i];
    else if (k === '--md') o.md = argv[++i];
    else if (k === '--systems') o.systems = argv[++i].split(',');
    else if (k === '--families') o.families = argv[++i].split(',');
    else if (k === '--timeout') o.timeout = Number(argv[++i]);
    else if (k === '--arqlet-bin') o.arqletBin = argv[++i];
    else if (k === '--relate-bin') o.relateBin = argv[++i];
    else if (k === '--no-given') o.given = false;
    else if (k === '--no-random') o.random = false;
  }
  return o;
}

async function main() {
  const o = parseArgs(process.argv.slice(2));
  const arqletBin = o.arqletBin ?? join(ROOT, 'target/fast/arqlet-query');
  const relateBin = o.relateBin ?? join(ROOT, 'target/relate-driver/release/oracle-stores-relate-driver');
  const missing = [];
  if (o.systems.includes('arqlet') && !existsSync(arqletBin)) missing.push(`${arqletBin} (cargo build --profile fast -p arqlet-query-cli)`);
  if (o.systems.includes('relate') && !existsSync(relateBin)) missing.push(`${relateBin} (cd benchmarks/eval/oracle-stores/relate-driver && CARGO_TARGET_DIR=../../../../target/relate-driver cargo build --release --locked)`);
  if (o.systems.includes('grafeo') && !existsSync(join(HERE, 'node_modules/@grafeo-db/js'))) missing.push('node_modules (cd benchmarks/eval/oracle-stores && npm ci)');
  if (missing.length) { console.error(`missing: ${missing.join('; ')}`); process.exit(2); }

  const systems = {};
  if (o.systems.includes('arqlet')) systems.arqlet = new ArqletSystem(arqletBin, o.timeout);
  if (o.systems.includes('relate')) systems.relate = new RelateSystem(relateBin, o.timeout);
  if (o.systems.includes('grafeo')) systems.grafeo = new GrafeoSystem(o.timeout);

  const cases = [];
  const datasets = new Map();
  if (o.random !== false) { const r = randomCases(o.seeds, o.pairs, o.families); cases.push(...r); for (const [k, v] of r.datasets) datasets.set(k, v); }
  if (o.given) { const g = givenCases(); cases.push(...g); for (const [k, v] of g.datasets) datasets.set(k, v); }

  const byDs = new Map();
  for (const c of cases) { if (!byDs.has(c.ds)) byDs.set(c.ds, []); byDs.get(c.ds).push(c); }
  const results = [];
  let done = 0;
  for (const [name, list] of byDs) {
    const ds = datasets.get(name);
    for (const s of Object.values(systems)) await s.load(ds);
    for (const c of list) {
      const per = {};
      const order = {};
      for (const [sn, s] of Object.entries(systems)) {
        const t0 = performance.now();
        const a = await s.query(c.query, c.params);
        const ms = Math.round(performance.now() - t0);
        per[sn] = {...judge(c, a), ms, ...(a.ok ? {} : {error: String(a.error).slice(0, 300)})};
        if (a.ok) order[sn] = JSON.stringify(a.rows);
        if (a.ok && (!c.refs || a.rows.length <= 4)) per[sn].rows = a.rows;
      }
      const sigs = Object.fromEntries(Object.keys(systems).map(k => [k, per[k].sig]));
      const cls = Object.keys(systems).length === 3 ? classify(sigs) : 'n/a';
      let finalClass = cls;
      // A tie-then-filter case (shortestPath picks one of several equally short paths, a WHERE on the path filters it) is moved to
      // implementation-defined only when Arqlet's answer is one of the reference's readings; the raw class is kept as rawClass.
      // Cases pinned from examples/cypher with path content (no reference) are moved when Arqlet answers.
      const tieMove = c.tags?.ambiguous ? per.arqlet?.correct === true : c.tieOpen && !per.arqlet?.refused;
      if (tieMove && cls !== 'agree' && cls !== 'agree-refused') finalClass = 'implementation-defined';
      const sameOrder = cls === 'agree' && Object.keys(order).length === 3 ? (order.arqlet === order.relate && order.relate === order.grafeo) : null;
      results.push({id: c.id, family: c.family, tags: c.tags ?? {}, ds: c.ds, query: c.query, params: c.params, tieOpen: !!c.tieOpen, rawClass: cls, class: finalClass, sameOrder, per, oracleStatus: c.oracleStatus});
      if (++done % 500 === 0) console.error(`${done}/${cases.length}`);
    }
  }
  for (const s of Object.values(systems)) await s.close();

  const meta = {
    date: new Date().toISOString(), revision: git(['rev-parse', 'HEAD']), branch: git(['rev-parse', '--abbrev-ref', 'HEAD']), machine: `${os.cpus()[0].model}, ${Math.round(os.totalmem() / 2 ** 30)} GiB, ${os.platform()} ${os.release()} ${os.arch()}`,
    node: process.version, options: {seeds: o.seeds, pairs: o.pairs, families: o.families, timeout: o.timeout}, cases: cases.length,
    versions: {arqlet: `arqlet-query CLI, ${versionOf()}, profile fast`, relate: 'relate 1.6.0 (relate-driver, release)', grafeo: `@grafeo-db/js ${JSON.parse(readFileSync(join(HERE, 'node_modules/@grafeo-db/js/package.json'), 'utf8')).version}`},
  };
  if (o.out) { mkdirSync(resolve(o.out, '..'), {recursive: true}); writeFileSync(`${o.out}.jsonl`, results.map(r => JSON.stringify(r)).join('\n') + '\n'); writeFileSync(`${o.out}.meta.json`, JSON.stringify(meta, null, 2)); }
  const md = report(results, meta);
  if (o.md) writeFileSync(o.md, md); else console.log(md);
}

const git = args => { try { return execFileSync('git', args, {cwd: ROOT, encoding: 'utf8'}).trim(); } catch { return 'unknown'; } };
const versionOf = () => `workspace ${/\[workspace\.package\][^[]*?version = "([^"]+)"/s.exec(readFileSync(join(ROOT, 'Cargo.toml'), 'utf8'))?.[1] ?? '?'}`;

// ---------------------------------------------------------------------------------------------------------------- report

export function report(results, meta) {
  const L = [];
  const names = ['arqlet', 'relate', 'grafeo'].filter(k => results[0]?.per[k]);
  const countBy = (list, f) => { const m = new Map(); for (const r of list) { const k = f(r); m.set(k, (m.get(k) ?? 0) + 1); } return m; };
  const classes = ['agree', 'agree-refused', 'arqlet-deviates', 'support-gap', 'implementation-defined'];
  L.push(`Cases: ${meta.cases}; revision ${meta.revision}; ${meta.date}`, '');
  L.push('### Classes by family', '', `| family | cases | ${classes.join(' | ')} |`, `|---|---|${classes.map(() => '---').join('|')}|`);
  const fams = [...new Set(results.map(r => r.family))];
  for (const f of [...fams, 'all']) {
    const list = f === 'all' ? results : results.filter(r => r.family === f);
    const m = countBy(list, r => r.class);
    L.push(`| ${f} | ${list.length} | ${classes.map(c => m.get(c) ?? 0).join(' | ')} |`);
  }
  L.push('', '### Against the reference (random families: right / wrong / refused per system)', '', `| family | cases | ${names.map(n => `${n} right | ${n} wrong | ${n} refused`).join(' | ')} |`, `|---|---|${names.map(() => '---|---|---').join('|')}|`);
  for (const f of fams) {
    const list = results.filter(r => r.family === f && r.per.arqlet && !['fixture', 'generated', 'regression'].includes(r.family));
    if (!list.length) continue;
    const cell = n => { const c = list.filter(r => r.per[n].correct === true).length, rf = list.filter(r => r.per[n].refused).length; return `${c} | ${list.filter(r => !r.per[n].refused && r.per[n].correct === false).length} | ${rf}`; };
    L.push(`| ${f} | ${list.length} | ${names.map(cell).join(' | ')} |`);
  }
  const bites = results.filter(r => r.family === 'where-path' && r.tags.bites);
  if (bites.length) {
    L.push('', `### WHERE on the path: during the search or after it (${bites.length} cases where the two readings differ)`, '',
      'Reading "during": the predicate restricts the search (a longer clean path is found). Reading "after": the shortest paths are found first, then filtered. A refusal means the predicate was not run.', '',
      `| predicate | system | during | after | neither | refused |`, '|---|---|---|---|---|---|');
    for (const pred of [...new Set(bites.map(r => r.tags.pred))]) for (const n of names) {
      const list = bites.filter(r => r.tags.pred === pred);
      const cnt = f => list.filter(r => !r.per[n].refused && f(r.per[n].matched ?? [])).length;
      L.push(`| ${pred} | ${n} | ${cnt(m => m.includes(0) && !m.includes(1) && !m.includes(2))} | ${cnt(m => (m.includes(1) || m.includes(2)) && !m.includes(0))} | ${cnt(m => !m.length)} | ${list.filter(r => r.per[n].refused).length} |`);
    }
  }
  const fixture = results.filter(r => ['fixture', 'generated', 'regression'].includes(r.family));
  if (fixture.length) {
    L.push('', '### Against the pinned expectation (examples/cypher: right / wrong / refused per system; rows that hold path values are pinned by position and not compared, so right + wrong + refused can be less than the cases)', '', `| family | cases | ${names.map(n => `${n} right | ${n} wrong | ${n} refused`).join(' | ')} |`, `|---|---|${names.map(() => '---|---|---').join('|')}|`);
    for (const f of ['fixture', 'generated', 'regression']) {
      const list = fixture.filter(r => r.family === f);
      if (!list.length) continue;
      const cell = n => { const c = list.filter(r => r.per[n].correct === true).length, rf = list.filter(r => r.per[n].refused).length; return `${c} | ${list.filter(r => !r.per[n].refused && r.per[n].correct === false).length} | ${rf}`; };
      L.push(`| ${f} | ${list.length} | ${names.map(cell).join(' | ')} |`);
    }
  }
  const raw = results.filter(r => r.rawClass === 'arqlet-deviates').length;
  const moved = results.filter(r => r.rawClass !== r.class);
  L.push('', `Before the tie override: ${raw} arqlet-deviates; ${moved.length} cases moved to implementation-defined (${moved.filter(r => r.rawClass === 'arqlet-deviates').length} of them from arqlet-deviates). The claim that Arqlet is never wrong rests on the reference tables (right / wrong columns), not on the classes.`);
  const diff = results.filter(r => !['agree', 'agree-refused'].includes(r.class));
  const order = results.filter(r => r.sameOrder !== null);
  L.push('', `Row order (information): of ${order.length} cases where all three agree and answer, ${order.filter(r => r.sameOrder).length} have the same row order in all three.`);
  const status = p => p.refused ? p.sig.replace('refused:', 'refused ') : p.correct === true ? 'right' : p.correct === false ? 'WRONG' : 'answers';
  const patterns = new Map();
  for (const r of diff) {
    const key = `${r.class} | ${r.family} | ${names.map(n => `${n}: ${status(r.per[n])}`).join(' | ')}`;
    const e = patterns.get(key) ?? {n: 0, example: r.id, query: r.query};
    e.n++;
    patterns.set(key, e);
  }
  L.push('', '### Patterns of the differences (class | family | status of each system; "right" is against the reference or the pinned rows, "answers" where there is none)', '', '| class | family | ' + names.join(' | ') + ' | cases | example |', '|---|---|' + names.map(() => '---|').join('') + '---|---|');
  for (const [k, e] of [...patterns].sort((x, y) => x[0].localeCompare(y[0]))) { const [cls, fam, ...st] = k.split(' | '); L.push(`| ${cls} | ${fam} | ${st.map(x => x.replace(/^\w+: /, '')).join(' | ')} | ${e.n} | \`${e.example}\` |`); }
  L.push('', '### Time per query (information only: wall time of one call on tiny graphs; Arqlet includes the start of the CLI process, Relate the pipe, Grafeo a worker pipe; no performance claim)', '', '| system | median ms | p99 ms | max ms | slowest case |', '|---|---|---|---|---|');
  for (const n of names) {
    const t = results.map(r => ({ms: r.per[n].ms ?? 0, id: r.id})).sort((x, y) => x.ms - y.ms);
    L.push(`| ${n} | ${t[Math.floor(t.length / 2)].ms} | ${t[Math.floor(t.length * 0.99)].ms} | ${t.at(-1).ms} | \`${t.at(-1).id}\` |`);
  }
  L.push('', '### Differing cases by feature (non-agreeing; count per class)', '', '| feature | arqlet-deviates | support-gap | implementation-defined |', '|---|---|---|---|');
  const feats = new Map();
  for (const r of diff) {
    const t = r.tags;
    const keys = [`fn=${t.fn ?? '-'}`, `dir=${t.dir ?? '-'}`, t.range && `range=${t.range}`, t.types && `types=${t.types}`, t.pin && `pin=${t.pin}`, t.filter && `filter=${t.filter}`, t.optional && `optional=${t.optional}`, t.pred && `pred=${t.pred}`].filter(Boolean);
    for (const k of [`family=${r.family}`, ...keys]) { if (!feats.has(k)) feats.set(k, {}); const e = feats.get(k); e[r.class] = (e[r.class] ?? 0) + 1; }
  }
  for (const [k, e] of [...feats].sort((x, y) => x[0].localeCompare(y[0]))) L.push(`| ${k} | ${e['arqlet-deviates'] ?? 0} | ${e['support-gap'] ?? 0} | ${e['implementation-defined'] ?? 0} |`);
  return L.join('\n') + '\n';
}

// `--report-from PREFIX` writes the report again from PREFIX.jsonl and PREFIX.meta.json (no store is started).
if (process.argv.includes('--grafeo-worker')) grafeoWorker();
else if (process.argv.includes('--report-from')) {
  const prefix = process.argv[process.argv.indexOf('--report-from') + 1];
  const results = readFileSync(`${prefix}.jsonl`, 'utf8').trim().split('\n').map(l => JSON.parse(l));
  process.stdout.write(report(results, JSON.parse(readFileSync(`${prefix}.meta.json`, 'utf8'))));
}
else if (process.argv[1] && resolve(process.argv[1]) === SELF) main();
