// node run.mjs BIN REQUEST_DIR > rows.jsonl   (ARQLET_ROOT = a folder with benchmarks/eval)
// Per request, variants `default` (no options) and `auto` (options.organicMethod "auto"), one process per run under `/usr/bin/time -l`
// (instructions retired, summed over the steps of a two-step view). Scored with the engine's metrics (benchmarks/eval/lib.mjs), as
// organic-bus-phases-398-20261223/run.mjs. Two-step views (manifest `followUp`: pin, drag) import, then run the operation on the answer.
import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
import {loadavg} from 'node:os';
import {createHash} from 'node:crypto';
const [bin, dir, only] = process.argv.slice(2);
const {metrics, normalizeArqlet} = await import(process.env.ARQLET_ROOT + '/benchmarks/eval/lib.mjs');
const manifest = JSON.parse(readFileSync(`${dir}/manifest.json`, 'utf8'));
const variants = {default: {}, auto: {organicMethod: 'auto'}};
function run(req) {
  const p = spawnSync('/usr/bin/time', ['-l', bin], {input: JSON.stringify(req), maxBuffer: 1 << 30, timeout: 1200000});
  const err = (p.stderr || '').toString(), m = /(\d+)\s+instructions retired/.exec(err);
  if (p.error) throw p.error;
  return {j: JSON.parse(p.stdout.toString()), instr: m ? +m[1] : 0};
}
for (const v of manifest) {
  if (only && !v.name.includes(only)) continue;
  const base = JSON.parse(readFileSync(`${dir}/${v.name}.json`, 'utf8'));
  for (const [vname, opts] of Object.entries(variants)) {
    const row = {name: v.name, cat: v.cat, variant: vname, load: +loadavg()[0].toFixed(0)};
    try {
      let {j, instr} = run({...base, options: {...(base.options || {}), ...opts}});
      if (j.ok && v.followUp) {
        const steps = v.followUp.op === 'drag'
          ? [1, 2].map(seq => ({op: 'move', gestureId: 'g', seq, phase: seq === 1 ? 'begin' : 'finish', node: v.followUp.node, position: v.followUp.position, release: false}))
          : [v.followUp];
        for (const st of steps) {
          const s = j.snapshot;
          const r = run({...st, snapshot: s, expectedRevision: s.revision, expectedLayoutVersion: s.layoutVersion, scene: false});
          j = r.j; instr += r.instr;
          if (!j.ok) break;
        }
      }
      row.instr = instr;
      if (!j.ok) { row.error = String(j.error).slice(0, 160); console.log(JSON.stringify(row)); continue; }
      const s = j.snapshot, norm = normalizeArqlet(s), m = metrics(norm);
      const leaves = norm.nodes.filter(n => !n.container);
      const xs = norm.nodes.flatMap(n => [n.x, n.x + n.w]), ys = norm.nodes.flatMap(n => [n.y, n.y + n.h]);
      const mean = leaves.reduce((a, n) => a + n.w * n.h, 0) / Math.max(leaves.length, 1);
      row.nodes = leaves.length; row.edges = norm.edges.length; row.geom = s.geometryIssues.length; row.route = s.routingIssues?.length ?? 0;
      row.overlaps = m.siblingOverlaps + m.crossBranchOverlaps; row.hits = m.lineNodeHits; row.crossings = m.crossings + m.sharedEndpointCrossings;
      row.bends = m.bends; row.length = Math.round(m.totalLength ?? 0);
      row.area = +((Math.max(...xs) - Math.min(...xs)) * (Math.max(...ys) - Math.min(...ys)) / Math.max(leaves.length, 1) / mean).toFixed(1);
      row.geomHash = createHash('sha256').update(JSON.stringify(norm.nodes.map(n => [n.id, n.x, n.y, n.w, n.h]))).digest('hex').slice(0, 12);
      row.diag = (s.layoutDiagnostics || s.diagnostics || []).filter?.(d => JSON.stringify(d).includes('organicMethod auto')).map(d => JSON.stringify(d).slice(0, 200));
    } catch (e) { row.error = String(e).slice(0, 120); }
    console.log(JSON.stringify(row));
  }
}
