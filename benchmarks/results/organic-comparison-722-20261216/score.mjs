// node score.mjs FILE...   FILE = results/lib-KEY-LIB.json (positions) or results/out-KEY-TAG.json (an Arqlet answer)
// Scores with the engine's own `metrics` operation (benchmarks/eval/lib.mjs): node overlaps, crossings, line-node hits.
// Every drawing is scored with straight edges between box borders (centre to centre, cut where it leaves each box), the way
// benchmarks/eval/organic.mjs does; an Arqlet answer is scored a second time on its own routes.
import {readFileSync} from 'node:fs';
import {inputGraph} from './gen.mjs';
const {metrics, normalizeArqlet} = await import(process.env.ARQLET_ROOT + '/benchmarks/eval/lib.mjs');

function straight(edges, boxes) {
  // boxes: id -> {x, y, w, h} (top-left); the line runs from the centre of one box to the centre of the other, cut at the borders.
  return edges.map(e => {
    const A = boxes.get(e.source), B = boxes.get(e.target);
    const a = {x: A.x + A.w / 2, y: A.y + A.h / 2}, b = {x: B.x + B.w / 2, y: B.y + B.h / 2};
    const dx = b.x - a.x, dy = b.y - a.y;
    const cutA = Math.min(A.w / 2 / Math.max(Math.abs(dx), 1e-9), A.h / 2 / Math.max(Math.abs(dy), 1e-9), 0.5);
    const cutB = Math.min(B.w / 2 / Math.max(Math.abs(dx), 1e-9), B.h / 2 / Math.max(Math.abs(dy), 1e-9), 0.5);
    const ca = cutA < 0.5 - 1e-6 ? cutA : 0, cb = cutB < 0.5 - 1e-6 ? cutB : 0;
    return {id: e.id, source: e.source, target: e.target, points: [{x: a.x + dx * ca, y: a.y + dy * ca}, {x: b.x - dx * cb, y: b.y - dy * cb}]};
  });
}
const pick = m => ({overlaps: m.siblingOverlaps + m.crossBranchOverlaps, crossings: m.crossings + m.sharedEndpointCrossings, hits: m.lineNodeHits, bends: m.bends, length: Math.round(m.totalLength ?? 0)});

for (const file of process.argv.slice(2)) {
  const j = JSON.parse(readFileSync(file, 'utf8'));
  const base = file.split('/').pop();
  if (j.positions) {
    const g = inputGraph(j.key);
    const edges = g.edges.filter(e => e.source !== e.target);
    const boxes = new Map(g.nodes.map(n => { const [cx, cy] = j.positions[n.id]; return [n.id, {x: cx - 90, y: cy - 27, w: 180, h: 54}]; }));
    const nodes = [...boxes].map(([id, b]) => ({id, parentId: null, container: false, ...b}));
    const xs = nodes.flatMap(n => [n.x, n.x + n.w]), ys = nodes.flatMap(n => [n.y, n.y + n.h]);
    const m = metrics({nodes, edges: straight(edges, boxes)});
    const area = (Math.max(...xs) - Math.min(...xs)) * (Math.max(...ys) - Math.min(...ys));
    console.log(JSON.stringify({file: base, lib: j.lib, key: j.key, layoutMs: j.layoutMs, ...pick(m), areaPerNodeBox: +(area / nodes.length / (180 * 54)).toFixed(1)}));
  } else {
    const s = j.snapshot;
    const norm = normalizeArqlet(s);
    const sizes = new Set(norm.nodes.map(n => `${n.w}x${n.h}`));
    const key = base.split('-')[1];
    const boxes = new Map(norm.nodes.map(n => [n.id, {x: n.x, y: n.y, w: n.w, h: n.h}]));
    const edges = norm.edges;
    const ms = straight(edges, boxes);
    const own = metrics(norm);
    const asLines = metrics({nodes: norm.nodes, edges: ms});
    const xs = norm.nodes.flatMap(n => [n.x, n.x + n.w]), ys = norm.nodes.flatMap(n => [n.y, n.y + n.h]);
    const area = (Math.max(...xs) - Math.min(...xs)) * (Math.max(...ys) - Math.min(...ys));
    console.log(JSON.stringify({file: base, key, sizes: [...sizes], geometryIssues: s.geometryIssues.length, routingIssues: s.routingIssues?.length, timings: j.timings,
      ownRoutes: pick(own), asStraightLines: pick(asLines), areaPerNodeBox: +(area / norm.nodes.length / (180 * 54)).toFixed(1)}));
  }
}
