// node run.mjs BIN VARIANTS_JSON REQUEST.json... > rows.jsonl   (ARQLET_ROOT = a folder with benchmarks/eval and benchmarks/datasets)
// One process per run under `/usr/bin/time -l`; options of the variant are merged into the request's `options`; the answer is scored
// with the engine's metrics (benchmarks/eval/lib.mjs), as score2.mjs of organic-stress-default-722-20261216.
import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {loadavg} from 'node:os';
const [bin, variantsJson, ...files] = process.argv.slice(2);
const variants = JSON.parse(variantsJson);
const {metrics, normalizeArqlet} = await import(process.env.ARQLET_ROOT + '/benchmarks/eval/lib.mjs');
for (const f of files) {
  const base = JSON.parse(readFileSync(f, 'utf8'));
  const name = f.replace(/.*\//, '').replace('.json', '');
  for (const [vname, opts] of Object.entries(variants)) {
    const req = {...base, timings: true, options: {...(base.options || {}), ...opts}};
    const p = spawnSync('/usr/bin/time', ['-l', bin], {input: JSON.stringify(req), maxBuffer: 1 << 30, timeout: 900000});
    const err = (p.stderr || '').toString();
    const num = re => { const m = re.exec(err); return m ? +m[1].replace(',', '.') : null; };
    const row = {name, variant: vname, load: +loadavg()[0].toFixed(0), instr: num(/(\d+)\s+instructions retired/), user: num(/([\d.,]+)\s+user/), rss: num(/(\d+)\s+maximum resident/)};
    if (p.error) { console.log(JSON.stringify({...row, error: String(p.error)})); continue; }
    try {
      const j = JSON.parse(p.stdout.toString());
      if (!j.ok) { console.log(JSON.stringify({...row, error: String(j.error).slice(0, 120)})); continue; }
      const s = j.snapshot, norm = normalizeArqlet(s), m = metrics(norm);
      const leaves = norm.nodes.filter(n => !n.container);
      const xs = norm.nodes.flatMap(n => [n.x, n.x + n.w]), ys = norm.nodes.flatMap(n => [n.y, n.y + n.h]);
      const mean = leaves.reduce((a, n) => a + n.w * n.h, 0) / Math.max(leaves.length, 1);
      row.nodes = leaves.length; row.edges = norm.edges.length; row.geom = s.geometryIssues.length;
      row.overlaps = m.siblingOverlaps + m.crossBranchOverlaps; row.hits = m.lineNodeHits; row.crossings = m.crossings + m.sharedEndpointCrossings;
      row.bends = m.bends; row.area = +((Math.max(...xs) - Math.min(...xs)) * (Math.max(...ys) - Math.min(...ys)) / Math.max(leaves.length, 1) / mean).toFixed(1);
      row.ms = Object.fromEntries(Object.entries(j.timings || {}).filter(([, v]) => v >= 1).map(([k, v]) => [k, Math.round(v)]));
    } catch (e) { row.error = String(e).slice(0, 100); }
    console.log(JSON.stringify(row));
  }
}
