// node run.mjs REQDIR [NAME-FILTER] : for each organic import request of REQDIR (mkall.mjs of organic-stress-default-722-20261216),
// the import with and without `organicWarmStart`, then four edits on each (through `dispatch`, as `layout-command` reads
// them): patch add (2 nodes with an edge each), patch remove (3 nodes), patch add (1 edge), filter with `compact` (hide the
// most frequent edge kind). One JSON line per view and edit: the share of unchanged nodes that keep their box (within `TOL`
// layout units), the displacement of the others, the engine's metrics, instructions retired of the edit's process.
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

const pick = m => ({overlaps: m.siblingOverlaps + m.crossBranchOverlaps, crossings: m.crossings + m.sharedEndpointCrossings, hits: m.lineNodeHits, bends: m.bends});
function score(s) {
  const norm = normalizeArqlet(s);
  const xs = norm.nodes.flatMap(n => [n.x, n.x + n.w]), ys = norm.nodes.flatMap(n => [n.y, n.y + n.h]);
  const area = (Math.max(...xs) - Math.min(...xs)) * (Math.max(...ys) - Math.min(...ys));
  const edgesDrawn = s.routes.length;
  const directed = s.graph.edges.every(e => { const r = s.routes.find(q => q.id === e.id); return !r || (r.source ?? e.source) === e.source; });
  return {...pick(metrics(norm)), area: Math.round(area / 1000), edges: s.graph.edges.length, drawn: edgesDrawn, geom: s.geometryIssues.length, directed};
}

function keptShare(before, after, removed = new Set()) {
  // `kept`: absolute position within TOL. `keptShifted`: within TOL after the whole drawing's common shift (the median
  // displacement), which a continuation makes when a new box stands left of or above the margin of the frame.
  const moves = [];
  for (const [id, a] of Object.entries(before.boxes)) {
    const b = after.boxes[id];
    if (!b || removed.has(id)) continue;
    moves.push([b.x - a.x, b.y - a.y]);
  }
  const median = v => v.slice().sort((p, q) => p - q)[v.length >> 1] ?? 0;
  const [mx, my] = [median(moves.map(m => m[0])), median(moves.map(m => m[1]))];
  const far = moves.map(m => Math.hypot(m[0], m[1])).filter(d => d > TOL).sort((p, q) => p - q);
  return {
    kept: moves.filter(m => Math.hypot(m[0], m[1]) <= TOL).length,
    keptShifted: moves.filter(m => Math.hypot(m[0] - mx, m[1] - my) <= TOL).length,
    of: moves.length, shift: [Math.round(mx), Math.round(my)],
    medianMoved: far.length ? Math.round(far[far.length >> 1]) : 0, maxMoved: far.length ? Math.round(far[far.length - 1]) : 0,
  };
}

function edits(s) {
  const nodes = s.graph.nodes;
  const parents = new Set(nodes.map(n => n.parentId).filter(Boolean));
  const leaves = nodes.filter(n => !parents.has(n.id));
  if (leaves.length < 12) return [];
  const kinds = new Map();
  for (const e of s.graph.edges) kinds.set(e.kind, (kinds.get(e.kind) ?? 0) + 1);
  const kind = [...kinds.entries()].sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1))[0]?.[0] ?? 'link';
  const at = i => leaves[Math.floor((i * leaves.length) / 7)];
  const mk = (id, anchor) => ({id, kind: 'entity', label: id, ...(anchor.parentId ? {parentId: anchor.parentId} : {})});
  const [a, b, c, d, e] = [at(1), at(3), at(4), at(5), at(6)];
  return [
    ['add2', {op: 'patch', patch: {nodes: [mk('w723a', a), mk('w723b', b)], edges: [{id: 'we723a', kind, source: 'w723a', target: a.id}, {id: 'we723b', kind, source: b.id, target: 'w723b'}]}}, new Set()],
    ['remove3', {op: 'patch', patch: {removeNodes: [c.id, d.id, e.id]}}, new Set([c.id, d.id, e.id])],
    ['addEdge', {op: 'patch', patch: {edges: [{id: 'we723c', kind, source: a.id, target: e.id}]}}, new Set()],
    ['compact', {op: 'filter', hide: {edgeKinds: [kind], compact: true}}, new Set()],
  ];
}

for (const f of readdirSync(dir).filter(f => f.endsWith('.json') && (!only || f.includes(only))).sort()) {
  const name = f.replace('.json', '');
  const request = JSON.parse(readFileSync(`${dir}/${f}`, 'utf8'));
  const imports = {};
  for (const mode of ['default', 'warm']) {
    const options = {...(request.options ?? {}), ...(mode === 'warm' ? {organicWarmStart: true} : {})};
    imports[mode] = call({...request, ...(Object.keys(options).length ? {options} : {})});
  }
  const same = imports.default.answer.ok && imports.warm.answer.ok
    && JSON.stringify(imports.default.answer.snapshot.boxes) === JSON.stringify(imports.warm.answer.snapshot.boxes)
    && JSON.stringify(imports.default.answer.snapshot.routes) === JSON.stringify(imports.warm.answer.snapshot.routes);
  console.log(JSON.stringify({view: name, edit: 'import', sameAsDefault: same, instrDefault: imports.default.instr, instrWarm: imports.warm.instr, ok: imports.default.answer.ok && imports.warm.answer.ok, ...(imports.default.answer.ok ? {earlier: score(imports.default.answer.snapshot)} : {})}));
  if (!imports.default.answer.ok) continue;
  for (const [edit, body, removed] of edits(imports.default.answer.snapshot)) {
    const row = {view: name, edit};
    for (const mode of ['default', 'warm']) {
      const s = imports[mode].answer.snapshot;
      const {answer, instr} = call({...body, snapshot: s, expectedRevision: s.revision, expectedLayoutVersion: s.layoutVersion, scene: false});
      if (!answer.ok) { row[mode] = {error: String(answer.error).slice(0, 120)}; continue; }
      row.boxes = {...(row.boxes ?? {}), [mode]: JSON.stringify(answer.snapshot.boxes)};
      try { row[mode] = {...keptShare(s, answer.snapshot, removed), instr, ...score(answer.snapshot)}; } catch (err) { row[mode] = {error: String(err).slice(0, 120)}; }
    }
    row.differs = row.boxes?.default !== row.boxes?.warm;
    delete row.boxes;
    console.log(JSON.stringify(row));
  }
}
