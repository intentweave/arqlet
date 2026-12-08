// Shared code of the comparison oracle (issue #452, docs/competitive-analysis.md section 8): load handling, the stability metrics
// between two consecutive drawings (one implementation for every engine), and small statistics. Evaluation only; provisional.
import {loadavg, cpus, arch, platform, release, totalmem} from 'node:os';
import {execFileSync} from 'node:child_process';

export const median = v => { if (!v.length) return null; const s = [...v].sort((a, b) => a - b); const m = s.length >> 1; return s.length % 2 ? s[m] : (s[m - 1] + s[m]) / 2; };
export const pct = (v, p) => { if (!v.length) return null; const s = [...v].sort((a, b) => a - b); return s[Math.min(s.length - 1, Math.floor(p * s.length))]; };
export const mean = v => v.length ? v.reduce((a, b) => a + b, 0) / v.length : null;
export const r2 = v => v == null ? null : Math.round(v * 100) / 100;
export const r4 = v => v == null ? null : Math.round(v * 10000) / 10000;
export const load1 = () => Math.round(loadavg()[0] * 100) / 100;
const sleep = ms => new Promise(r => setTimeout(r, ms));

// Waits (re-checks every 3 minutes, up to `maxMin`) until the 1-minute load average is at most `limit`. Returns the load at the end and
// whether the wait ran out with the load still above the limit (`timedOut`): the series then starts anyway and its rows are indicative.
export async function waitForLoad(limit = 4, maxMin = 30) {
  const until = Date.now() + maxMin * 60000;
  let waited = false;
  while (load1() > limit && Date.now() < until) {
    waited = true;
    console.error(`load ${load1()} > ${limit}: waiting`);
    await sleep(180000);
  }
  const load = load1();
  if (load > limit) console.error(`load ${load} still above ${limit} after ${maxMin} min: starting anyway, the times are indicative`);
  return {load, waited, timedOut: load > limit};
}

export function machine() {
  const c = cpus();
  let rustc = '', model = '', commit = '', dirty = '';
  try { rustc = execFileSync('rustc', ['--version'], {encoding: 'utf8'}).trim(); } catch {}
  try { model = execFileSync('sysctl', ['-n', 'machdep.cpu.brand_string'], {encoding: 'utf8'}).trim(); } catch { model = c[0]?.model ?? ''; }
  try { commit = execFileSync('git', ['rev-parse', '--short', 'HEAD'], {encoding: 'utf8'}).trim(); dirty = execFileSync('git', ['status', '--porcelain', '--untracked-files=no', '--', '.', ':!benchmarks/results'], {encoding: 'utf8'}).trim() ? ' (+ uncommitted changes outside benchmarks/results)' : ''; } catch {}
  return {cpu: model, cores: c.length, arch: arch(), os: `${platform()} ${release()}`, memGB: Math.round(totalmem() / 2 ** 30), node: process.version, rustc, revision: commit + dirty};
}

// ---------- stability between two drawings ----------
// A drawing: {nodes: Map id -> {x, y, w, h, parent}, edges: Map id -> [x0, y0, x1, y1, ...]} in absolute coordinates.
// `flow` is 'x' (lr) or 'y' (tb), the axis the layers lie along.
const EXACT = 0.01;   // an exact keep: the same position up to the float noise of a sum
const TOL = 10;       // within tolerance: 10 units (a leaf is 180 x 54)

// Discordant pairs among siblings (nodes of one parent kept in both drawings): pairs that lie at different values of `axis` in the
// earlier drawing (more than 1 unit apart) and in the opposite order in the later one. Counted with a Fenwick tree, O(n log n).
function discordant(items) {
  // items: [prev, next] pairs
  const n = items.length;
  if (n < 2) return [0, 0];
  const q = v => Math.round(v);
  const nexts = [...new Set(items.map(i => q(i[1])))].sort((a, b) => a - b);
  const rank = new Map(nexts.map((v, i) => [v, i + 1]));
  const tree = new Array(nexts.length + 2).fill(0);
  const add = i => { for (; i < tree.length; i += i & -i) tree[i]++; };
  const sum = i => { let s = 0; for (; i > 0; i -= i & -i) s += tree[i]; return s; };
  const sorted = items.map(i => [q(i[0]), rank.get(q(i[1]))]).sort((a, b) => a[0] - b[0]);
  let disc = 0, comparable = 0, seen = 0;
  for (let i = 0; i < sorted.length;) {
    let j = i;
    while (j < sorted.length && sorted[j][0] === sorted[i][0]) j++;
    for (let k = i; k < j; k++) {
      comparable += seen;
      disc += seen - sum(sorted[k][1]);   // earlier (strictly smaller prev) with next rank strictly greater
    }
    for (let k = i; k < j; k++) { add(sorted[k][1]); seen++; }
    i = j;
  }
  return [disc, comparable];
}

export function stability(prev, next, flow = 'x') {
  const kept = [];
  for (const [id, b] of next.nodes) {
    const a = prev.nodes.get(id);
    if (a && Math.abs(a.w - b.w) < 0.5 && Math.abs(a.h - b.h) < 0.5) kept.push(id);
  }
  const disp = [], dxs = [], dys = [];
  const exactIds = new Set();
  for (const id of kept) {
    const a = prev.nodes.get(id), b = next.nodes.get(id);
    const dx = b.x - a.x, dy = b.y - a.y, d = Math.hypot(dx, dy);
    disp.push(d); dxs.push(dx); dys.push(dy);
    if (d <= EXACT) exactIds.add(id);
  }
  const mx = median(dxs) ?? 0, my = median(dys) ?? 0;
  // The same after removing the median shift of the kept nodes (a drawing that moved as a whole counts as kept).
  const aligned = kept.map((id, i) => Math.hypot(dxs[i] - mx, dys[i] - my));
  // Rank (flow axis) and order (cross axis) flips among kept siblings.
  const groups = new Map();
  for (const id of kept) {
    const a = prev.nodes.get(id), b = next.nodes.get(id);
    if ((a.parent ?? null) !== (b.parent ?? null)) continue;
    const key = a.parent ?? '';
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push([a, b]);
  }
  let rankD = 0, rankC = 0, crossD = 0, crossC = 0;
  const cross = flow === 'x' ? 'y' : 'x';
  for (const g of groups.values()) {
    const [d1, c1] = discordant(g.map(([a, b]) => [a[flow], b[flow]]));
    const [d2, c2] = discordant(g.map(([a, b]) => [a[cross], b[cross]]));
    rankD += d1; rankC += c1; crossD += d2; crossC += c2;
  }
  // Routes: edges present in both drawings.
  let common = 0, commonChg = 0, elig = 0, eligChg = 0, eligChgTol = 0;
  for (const [id, pb] of next.edges) {
    const pa = prev.edges.get(id);
    if (!pa || !pa.length || !pb.length) continue;
    common++;
    const diff = (a, b) => { if (a.length !== b.length) return Infinity; let m = 0; for (let i = 0; i < a.length; i++) m = Math.max(m, Math.abs(a[i] - b[i])); return m; };
    const m = diff(pa, pb);
    if (m > EXACT) commonChg++;
    // eligible: both ends are kept nodes that did not move
    const [s, t] = next.ends?.get(id) ?? [];
    if (s !== undefined && exactIds.has(s) && exactIds.has(t)) {
      elig++;
      if (m > EXACT) eligChg++;
      if (m > TOL) eligChgTol++;
    }
  }
  const n = kept.length;
  return {
    nodesPrev: prev.nodes.size, nodesNext: next.nodes.size, unchanged: n,
    keepExact: n ? exactIds.size / n : null,
    keepTol: n ? disp.filter(d => d <= TOL).length / n : null,
    keepAlignedExact: n ? aligned.filter(d => d <= EXACT).length / n : null,
    keepAlignedTol: n ? aligned.filter(d => d <= TOL).length / n : null,
    medianShift: Math.hypot(mx, my),
    meanDisp: mean(disp), p95Disp: pct(disp, 0.95), maxDisp: disp.length ? Math.max(...disp) : null, meanAligned: mean(aligned),
    rankFlips: rankD, rankPairs: rankC, rankFlipShare: rankC ? rankD / rankC : null,
    orderFlips: crossD, orderPairs: crossC, orderFlipShare: crossC ? crossD / crossC : null,
    commonEdges: common, commonRouteChanged: commonChg,
    eligibleEdges: elig, eligibleChanged: eligChg, eligibleChangedTol: eligChgTol,
  };
}

// Arqlet driver lines (`oracle_chain`) and ELK outputs into the drawing format above.
export function fromChain(view) {
  const nodes = new Map(view.nodes.map(([id, x, y, w, h, parent]) => [id, {x, y, w, h, parent}]));
  const edges = new Map(view.edges.map(e => [e[0], e[1]]));
  const ends = new Map(view.edges.filter(e => e.length > 3).map(e => [e[0], [e[2], e[3]]]));
  return {nodes, edges, ends, flow: view.direction === 'tb' ? 'y' : 'x'};
}
export function fromElk(out, view) {
  const nodes = new Map(out.nodes.map(n => [n.id, {x: n.x, y: n.y, w: n.w, h: n.h, parent: n.parentId ?? null}]));
  const edges = new Map(out.edges.map(e => [e.id, e.points.flatMap(p => [p.x, p.y])]));
  const ends = new Map(view.edges.filter(e => e.target !== null).map(e => [e.id, [e.source, e.target]]));
  return {nodes, edges, ends};
}
