// Provisional (#985): a scene as text on a character grid, for a terminal, a log, an issue or an LLM. No DOM, no dependency.
// Boxes are frames with their label, containers are frames with their title in the top border, routes are lines that turn at
// corners and cross as ┼, arrowheads stand in the last free cell before the target, bus bars are ═ or ║. Deterministic.
import {checkScene} from './scene.js';

const N = 1, E = 2, S = 4, W = 8;
const LINES = [' ', '│', '─', '└', '│', '│', '┌', '├', '─', '┘', '─', '┴', '┐', '┤', '┬', '┼'];
const ROUND = {3: '╰', 6: '╭', 9: '╯', 12: '╮'};
const UNICODE = {h: '─', v: '│', tl: '┌', tr: '┐', bl: '└', br: '┘', rtl: '╭', rtr: '╮', rbl: '╰', rbr: '╯', bh: '═', bv: '║', ell: '…',
  arrow: {r: '▶', l: '◀', u: '▲', d: '▼'}};
const ASCII = {h: '-', v: '|', tl: '+', tr: '+', bl: '+', br: '+', rtl: '+', rtr: '+', rbl: '+', rbr: '+', bh: '=', bv: '#', ell: '~',
  arrow: {r: '>', l: '<', u: '^', d: 'v'}};

// The smallest gap between two parallel route lines: the track spacing the layout used.
function trackGap(scene) {
  const xs = new Set(), ys = new Set();
  for (const r of scene.routes) for (let i = 1; i < r.points.length; i++) {
    const a = r.points[i - 1], b = r.points[i];
    if (a.x === b.x && a.y !== b.y) xs.add(a.x); else if (a.y === b.y && a.x !== b.x) ys.add(a.y);
  }
  let gap = Infinity;
  for (const set of [xs, ys]) { const v = [...set].sort((p, q) => p - q); for (let i = 1; i < v.length; i++) gap = Math.min(gap, v[i] - v[i - 1]); }
  return gap;
}

function defaultScale(scene) {
  let s = trackGap(scene);
  s = Number.isFinite(s) ? Math.min(8, Math.max(4, Math.round(s))) : 8;
  while (scene.bounds.width / s > 400) s *= 2;
  return s;
}

/** Text of `s` at most `n` cells wide, cut with the ellipsis when longer. */
function clip(s, n, ell) {
  const c = [...s];
  if (c.length <= n) return c.join('');
  return n <= 0 ? '' : c.slice(0, n - ell.length).join('') + ell;
}

/**
 * @param {import('@arqlet/contracts').Scene} scene
 * @param {{ascii?: boolean, rounded?: boolean, scale?: number, aspect?: number}} [options]
 * @returns {string}
 */
export function sceneToText(scene, options = {}) {
  checkScene(scene);
  const G = options.ascii ? ASCII : UNICODE;
  const rounded = !!options.rounded;
  const sx = options.scale ?? defaultScale(scene);
  const sy = sx * (options.aspect ?? 1.5);
  if (!(sx > 0) || !(sy > 0)) throw new RangeError('sceneToText: scale and aspect must be positive');
  const busLines = scene.busLines ?? [];
  const busIds = new Set(busLines.map((b) => b.id));
  // Extent: the bounds and everything beyond them (a route outside the bounds still has cells).
  let x0 = scene.bounds.x, y0 = scene.bounds.y, x1 = x0 + scene.bounds.width, y1 = y0 + scene.bounds.height;
  const grow = (x, y) => { x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y); };
  for (const r of scene.routes) for (const p of r.points) grow(p.x, p.y);
  for (const b of busLines) for (const t of b.taps) for (const p of t.points) grow(p.x, p.y);
  const col = (x) => Math.round((x - x0) / sx), row = (y) => Math.round((y - y0) / sy);
  const W_ = col(x1) + 2, H_ = row(y1) + 2;
  const idx = (c, r) => r * W_ + c;
  const inside = (c, r) => c >= 0 && r >= 0 && c < W_ && r < H_;
  const base = new Array(W_ * H_).fill(' '), blocked = new Uint8Array(W_ * H_), text = new Uint8Array(W_ * H_);
  const mask = new Uint8Array(W_ * H_), arrows = new Map();
  const put = (c, r, ch, isText) => { if (inside(c, r)) { base[idx(c, r)] = ch; if (isText) text[idx(c, r)] = 1; } };
  const cellsOf = (b) => {
    const c0 = col(b.x), r0 = row(b.y);
    return {c0, r0, c1: Math.max(c0 + 2, col(b.x + b.width) - 1), r1: Math.max(r0 + 2, row(b.y + b.height) - 1)};
  };
  const corner = (a, b) => (rounded ? G['r' + a + b] : G[a + b]);
  const frame = ({c0, r0, c1, r1}, title, block) => {
    for (let c = c0 + 1; c < c1; c++) { put(c, r0, G.h); put(c, r1, G.h); }
    for (let r = r0 + 1; r < r1; r++) { put(c0, r, G.v); put(c1, r, G.v); }
    put(c0, r0, corner('t', 'l')); put(c1, r0, corner('t', 'r')); put(c0, r1, corner('b', 'l')); put(c1, r1, corner('b', 'r'));
    if (block) for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) if (inside(c, r)) blocked[idx(c, r)] = 1;
    return title;
  };
  const nodes = scene.nodes.filter((n) => !busIds.has(n.id));
  const label = (n) => (n.label === '' || n.label == null ? n.id : n.label);
  const isFrame = (n) => n.container && !n.collapsed;
  // Containers first, the larger outside the smaller (stable by id), then boxes on top.
  const frames = nodes.filter(isFrame).sort((a, b) => b.bounds.width * b.bounds.height - a.bounds.width * a.bounds.height || (a.id < b.id ? -1 : 1));
  for (const n of frames) {
    const k = cellsOf(n.bounds);
    frame(k, null, false);
    const room = k.c1 - k.c0 - 3;
    if (room > 0) [...` ${clip(label(n), room - 2, G.ell)} `].forEach((ch, i) => put(k.c0 + 2 + i, k.r0, ch, true));
  }
  for (const n of nodes.filter((n) => !isFrame(n))) {
    const k = cellsOf(n.bounds);
    for (let r = k.r0; r <= k.r1; r++) for (let c = k.c0; c <= k.c1; c++) put(c, r, ' ');
    frame(k, null, true);
    const room = k.c1 - k.c0 - 1, t = clip(label(n), room - 2 > 0 ? room - 2 : 0, G.ell);
    const rr = Math.floor((k.r0 + k.r1) / 2), start = k.c0 + 1 + Math.floor((room - [...t].length) / 2);
    [...t].forEach((ch, i) => put(start + i, rr, ch));
  }
  for (const b of busLines) {
    const flat = b.bounds.width >= b.bounds.height;
    const c0 = col(b.bounds.x), r0 = row(b.bounds.y);
    const c1 = flat ? Math.max(c0, col(b.bounds.x + b.bounds.width) - 1) : c0;
    const r1 = flat ? r0 : Math.max(r0, row(b.bounds.y + b.bounds.height) - 1);
    const cc = flat ? c0 : col(b.bounds.x + b.bounds.width / 2), rr = flat ? row(b.bounds.y + b.bounds.height / 2) : r0;
    for (let r = flat ? rr : r0; r <= (flat ? rr : r1); r++) for (let c = flat ? c0 : cc; c <= (flat ? c1 : cc); c++) {
      put(c, r, flat ? G.bh : G.bv, true);
      if (inside(c, r)) blocked[idx(c, r)] = 1;
    }
    // The name inside a flat bar, after two bar characters.
    const room = c1 - c0 - 3, t = flat && room > 0 ? ` ${clip(b.label || '', room - 2, G.ell)} ` : '';
    if (b.label) [...t].forEach((ch, i) => put(c0 + 2 + i, rr, ch, true));
  }

  // Routes: the cells of the polyline (steps of one cell), skipping what is blocked; an arrow in the last free cell.
  // The cells of a leaf box by id, so a route's end segment can be kept off the box's border rows (a port near a corner would
  // otherwise run along the frame).
  const boxCells = new Map(nodes.filter((n) => !isFrame(n)).map((n) => [n.id, cellsOf(n.bounds)]));
  const inward = (v, lo, hi) => (hi - lo < 2 ? v : Math.min(hi - 1, Math.max(lo + 1, v)));
  // The cells of the points; the end segments at `from` and `to` (boxes) move inside the box's rows or columns.
  const cellsOfPoints = (pts, from, to) => {
    const cells = pts.map((p) => [col(p.x), row(p.y)]);
    const keep = (end, step, k) => {
      if (!k || cells.length < 2) return;
      const [a, b] = [cells[end], cells[end + step]];
      const horizontal = a[1] === b[1], axis = horizontal ? 1 : 0;
      const v = horizontal ? inward(a[1], k.r0, k.r1) : inward(a[0], k.c0, k.c1);
      if (v === a[axis]) return;
      // Every point of the end segment moves with it; the next segment stretches to meet it.
      for (let i = end; i >= 0 && i < cells.length && cells[i][axis] === a[axis]; i += step) { cells[i] = [...cells[i]]; cells[i][axis] = v; }
    };
    keep(cells.length - 1, -1, boxCells.get(to));
    keep(0, 1, boxCells.get(from));
    return cells;
  };
  const cellPath = (cells) => {
    const out = [];
    const push = (c, r) => { const l = out[out.length - 1]; if (!l || l[0] !== c || l[1] !== r) out.push([c, r]); };
    let cur = null;
    for (const [c, r] of cells) {
      if (!cur) { push(c, r); cur = [c, r]; continue; }
      while (cur[0] !== c) { cur = [cur[0] + Math.sign(c - cur[0]), cur[1]]; push(...cur); }
      while (cur[1] !== r) { cur = [cur[0], cur[1] + Math.sign(r - cur[1])]; push(...cur); }
    }
    return out;
  };
  const DIR = {'1,0': [E, W, 'r'], '-1,0': [W, E, 'l'], '0,1': [S, N, 'd'], '0,-1': [N, S, 'u']};
  const draw = (pts, arrowAtStart, arrowAtEnd, from, to) => {
    const path = cellPath(cellsOfPoints(pts, from, to)), free = ([c, r]) => inside(c, r) && !blocked[idx(c, r)];
    for (let i = 1; i < path.length; i++) {
      const [a, b] = [path[i - 1], path[i]], d = DIR[`${b[0] - a[0]},${b[1] - a[1]}`];
      if (free(a)) mask[idx(...a)] |= d[0];
      if (free(b)) mask[idx(...b)] |= d[1];
    }
    // The arrow stands in the last free cell from the route's end (`step` 1) or start (-1), pointing the way the route enters the box.
    const arrow = (i, step) => {
      let j = i;
      while (j >= 0 && j < path.length && !free(path[j])) j -= step;
      if (j < 0 || j >= path.length) return;
      const into = path[j + step], along = path[j - step];
      const d = into ? DIR[`${into[0] - path[j][0]},${into[1] - path[j][1]}`] : along ? DIR[`${path[j][0] - along[0]},${path[j][1] - along[1]}`] : null;
      if (d) arrows.set(idx(...path[j]), G.arrow[d[2]]);
    };
    if (arrowAtEnd) arrow(path.length - 1, 1);
    if (arrowAtStart) arrow(0, -1);
  };
  for (const r of scene.routes) draw(r.points, (r.backWeight ?? 0) > 0, true, r.source, r.target);
  for (const b of busLines) for (const t of b.taps) draw(t.points, false, true);

  const glyph = (m) => (options.ascii ? (m === 1 || m === 4 || m === 5 ? '|' : m === 2 || m === 8 || m === 10 ? '-' : '+') : (rounded && ROUND[m]) || LINES[m]);
  const lines = [];
  for (let r = 0; r < H_; r++) {
    let s = '';
    for (let c = 0; c < W_; c++) {
      const i = idx(c, r);
      s += arrows.get(i) ?? (text[i] || !mask[i] ? base[i] : glyph(mask[i]));
    }
    lines.push(s.replace(/\s+$/, ''));
  }
  while (lines.length && lines[0] === '') lines.shift();
  while (lines.length && lines[lines.length - 1] === '') lines.pop();
  return lines.join('\n') + '\n';
}
