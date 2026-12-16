// node score2.mjs DIR... : scores every DIR/*.out (an Arqlet import answer) with the engine's metrics; one JSON line per view.
import {readFileSync, readdirSync} from 'node:fs';
const {metrics, normalizeArqlet} = await import(process.env.ARQLET_ROOT + '/benchmarks/eval/lib.mjs');
const pick = m => ({overlaps: m.siblingOverlaps + m.crossBranchOverlaps, crossings: m.crossings + m.sharedEndpointCrossings, hits: m.lineNodeHits, bends: m.bends, length: Math.round(m.totalLength ?? 0)});
for (const dir of process.argv.slice(2)) {
  for (const f of readdirSync(dir).filter(f => f.endsWith('.out')).sort()) {
    const name = f.replace('.out', '');
    let row;
    try {
      const j = JSON.parse(readFileSync(`${dir}/${f}`, 'utf8'));
      if (!j.ok) { console.log(JSON.stringify({dir, name, error: j.error})); continue; }
      const s = j.snapshot;
      const norm = normalizeArqlet(s);
      const leaves = norm.nodes.filter(n => !n.container);
      const xs = norm.nodes.flatMap(n => [n.x, n.x + n.w]), ys = norm.nodes.flatMap(n => [n.y, n.y + n.h]);
      const area = (Math.max(...xs) - Math.min(...xs)) * (Math.max(...ys) - Math.min(...ys));
      const mean = leaves.reduce((a, n) => a + n.w * n.h, 0) / Math.max(leaves.length, 1);
      row = {dir, name, nodes: leaves.length, edges: norm.edges.length, geom: s.geometryIssues.length, route: s.routingIssues?.length ?? 0, ...pick(metrics(norm)), area: +(area / Math.max(leaves.length, 1) / mean).toFixed(1)};
    } catch (e) { row = {dir, name, error: String(e).slice(0, 100)}; }
    console.log(JSON.stringify(row));
  }
}
