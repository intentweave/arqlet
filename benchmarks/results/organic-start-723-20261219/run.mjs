// node run.mjs REQDIR [NAME-FILTER]: for each organic import request of REQDIR (mkall.mjs of organic-stress-default-722-20261216),
// A = the graph without every 10th leaf (and its edges), B = the whole graph (the "further aspect"). Imports: A fresh, B fresh,
// B with `start: {carry: true, snapshot: A, expectedRevision: 0}`. One JSON line per view: displacement of the nodes both
// drawings have (share within TOL units, median and max as a share of A's extent, order of node pairs kept), the engine's
// metrics of B fresh and B continued, instructions retired of the whole process (`/usr/bin/time -l`).
// Env: LAYOUT_COMMAND (the binary), ARQLET_ROOT (the repository, for benchmarks/eval/lib.mjs).
import {readFileSync, readdirSync} from 'node:fs';
import {spawnSync} from 'node:child_process';

const {metrics, normalizeArqlet} = await import(process.env.ARQLET_ROOT + '/benchmarks/eval/lib.mjs');
const BIN = process.env.LAYOUT_COMMAND;
const TOL = 1;
const [dir, only] = process.argv.slice(2);

function call(request) {
  const r = spawnSync('/usr/bin/time', ['-l', BIN], {input: JSON.stringify(request), encoding: 'utf8', maxBuffer: 1 << 30});
  const m = /(\d+)\s+instructions retired/.exec(r.stderr ?? '');
  let answer;
  try { answer = JSON.parse(r.stdout); } catch { answer = {ok: false, error: 'unparsable: ' + (r.stderr ?? '').slice(0, 200)}; }
  return {answer, instr: m ? +m[1] : null};
}

function score(s) {
  const norm = normalizeArqlet(s);
  const m = metrics(norm);
  const xs = norm.nodes.flatMap(n => [n.x, n.x + n.w]), ys = norm.nodes.flatMap(n => [n.y, n.y + n.h]);
  const area = (Math.max(...xs) - Math.min(...xs)) * (Math.max(...ys) - Math.min(...ys));
  return {overlaps: m.siblingOverlaps + m.crossBranchOverlaps, crossings: m.crossings + m.sharedEndpointCrossings, hits: m.lineNodeHits, bends: m.bends, area: Math.round(area / 1000), geom: s.geometryIssues.length, drawn: s.routes.length, edges: s.graph.edges.length};
}

const centre = b => [b.x + b.width / 2, b.y + b.height / 2];
function moved(before, after) {
  const ids = Object.keys(before.boxes).filter(id => after.boxes[id]);
  const cs = Object.values(before.boxes).map(centre);
  const span = k => Math.max(...cs.map(c => c[k])) - Math.min(...cs.map(c => c[k]));
  const size = Math.max(span(0), span(1)) || 1;
  const d = ids.map(id => { const a = centre(before.boxes[id]), b = centre(after.boxes[id]); return Math.hypot(a[0] - b[0], a[1] - b[1]); });
  const sorted = d.map(v => v / size).sort((p, q) => p - q);
  // order of pairs: a deterministic sample of at most 20000 pairs (index stride)
  let same = 0, pairs = 0;
  const n = ids.length, stride = Math.max(1, Math.floor((n * (n - 1) / 2) / 20000));
  let k = 0;
  for (let i = 0; i < n; i++) for (let j = i + 1; j < n; j++, k++) {
    if (k % stride) continue;
    const [p, q, r, s] = [centre(before.boxes[ids[i]]), centre(before.boxes[ids[j]]), centre(after.boxes[ids[i]]), centre(after.boxes[ids[j]])];
    for (const c of [0, 1]) { pairs++; if (Math.sign(p[c] - q[c]) === Math.sign(r[c] - s[c])) same++; }
  }
  return {of: ids.length, kept: d.filter(v => v <= TOL).length, median: +sorted[sorted.length >> 1]?.toFixed(4), max: +sorted[sorted.length - 1]?.toFixed(4), order: +(same / Math.max(pairs, 1)).toFixed(4)};
}

for (const f of readdirSync(dir).filter(f => f.endsWith('.json') && (!only || f.includes(only))).sort()) {
  const name = f.replace('.json', '');
  const request = JSON.parse(readFileSync(`${dir}/${f}`, 'utf8'));
  const g = request.graph;
  const parents = new Set(g.nodes.map(n => n.parentId).filter(Boolean));
  const leaves = g.nodes.filter(n => !parents.has(n.id));
  if (leaves.length < 20) continue;
  const drop = new Set(leaves.filter((_, i) => i % 10 === 9).map(n => n.id));
  const small = {...g, nodes: g.nodes.filter(n => !drop.has(n.id)), edges: g.edges.filter(e => !drop.has(e.source) && !drop.has(e.target))};
  const A = call({...request, graph: small, limit: small.nodes.length});
  const B = call(request);
  if (!A.answer.ok || !B.answer.ok) { console.log(JSON.stringify({view: name, error: (A.answer.error ?? B.answer.error ?? '').slice(0, 120)})); continue; }
  const sa = A.answer.snapshot;
  const W = call({...request, start: {carry: true, snapshot: sa, expectedRevision: sa.revision}});
  if (!W.answer.ok) { console.log(JSON.stringify({view: name, error: String(W.answer.error).slice(0, 120)})); continue; }
  const row = {view: name, nodes: g.nodes.length, dropped: drop.size,
    fresh: {...moved(sa, B.answer.snapshot), ...score(B.answer.snapshot), instr: B.instr},
    warm: {...moved(sa, W.answer.snapshot), ...score(W.answer.snapshot), instr: W.instr},
    added: W.answer.added?.length, removed: W.answer.removed?.length, instrA: A.instr};
  console.log(JSON.stringify(row));
}
