// node abl.mjs REQDIR FILTER: per view, A, B fresh, B warm (WARM_OPTIONS merged into options for warm) with bends by edge class.
import {readFileSync, readdirSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
const {metrics, normalizeArqlet} = await import(process.env.ARQLET_ROOT + '/benchmarks/eval/lib.mjs');
const BIN = process.env.LAYOUT_COMMAND;
const WO = process.env.WARM_OPTIONS ? JSON.parse(process.env.WARM_OPTIONS) : null;
const SELF = process.env.SELF;
const [dir, only] = process.argv.slice(2);
const call = rq => { const r = spawnSync(BIN, {input: JSON.stringify(rq), encoding: 'utf8', maxBuffer: 1<<30}); try { return JSON.parse(r.stdout); } catch { return {ok:false,error:(r.stderr||'').slice(0,200)}; } };
const bendsOf = (s, pred) => { let b = 0, n = 0; for (const r of s.routes) { if (!pred(r.id)) continue; b += Math.max(0, r.points.length - 2); n++; } return [b, n]; };
const sc = s => { const m = metrics(normalizeArqlet(s)); return {bends: m.bends, cross: m.crossings + m.sharedEndpointCrossings, hits: m.lineNodeHits, ov: m.siblingOverlaps + m.crossBranchOverlaps}; };
for (const f of readdirSync(dir).filter(f => f.endsWith('.json') && (!only || f.includes(only))).sort()) {
  const request = JSON.parse(readFileSync(`${dir}/${f}`, 'utf8')); const g = request.graph;
  const parents = new Set(g.nodes.map(n => n.parentId).filter(Boolean));
  const leaves = g.nodes.filter(n => !parents.has(n.id));
  if (leaves.length < 20) continue;
  const drop = new Set(leaves.filter((_, i) => i % 10 === 9).map(n => n.id));
  const small = {...g, nodes: g.nodes.filter(n => !drop.has(n.id)), edges: g.edges.filter(e => !drop.has(e.source) && !drop.has(e.target))};
  const A = call({...request, graph: small, limit: small.nodes.length});
  const B = call(request);
  if (!A.ok || !B.ok) continue;
  const base = SELF ? B.snapshot : A.snapshot;
  const wr = {...request, start: {carry: true, snapshot: base, expectedRevision: base.revision}};
  if (WO) wr.options = {...(request.options||{}), ...WO};
  const W = call(wr);
  if (!W.ok) { console.log(JSON.stringify({view: f, error: String(W.error).slice(0,100)})); continue; }
  const eNew = new Set(g.edges.filter(e => drop.has(e.source) || drop.has(e.target)).map(e => e.id));
  const old = id => !eNew.has(id), nw = id => eNew.has(id);
  const kept = (() => { let k = 0, n = 0; for (const id of Object.keys(A.snapshot.boxes)) { const a = A.snapshot.boxes[id], b = W.snapshot.boxes[id]; if (!b) continue; n++; if (Math.hypot(a.x-b.x, a.y-b.y) <= 1) k++; } return k / Math.max(n,1); })();
  console.log(JSON.stringify({view: f.replace('.json',''), fresh: {...sc(B.snapshot), old: bendsOf(B.snapshot, old), nw: bendsOf(B.snapshot, nw)}, warm: {...sc(W.snapshot), old: bendsOf(W.snapshot, old), nw: bendsOf(W.snapshot, nw), kept}}));
}
