import {overviewModel, overviewBuffers, labelsOf, viewOf, SHAPE_STRIDE, LINE_STRIDE} from './overview.js';

// Provisional (#295): the overview as a standalone SVG string, no DOM. The drawing is the vertex data of `overviewBuffers` (what the
// GPU draws), written as shapes, lines and triangles in layout units, so the file shows the same discs, structured clusters,
// edges, bundles and bus lines; the texts are those of `labelsOf` at a nominal screen size. Deterministic.
const num = v => String(Math.round(v * 1000) / 1000 || 0);
const hex = v => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, '0');
const colour = (b, k) => `#${hex(b[k])}${hex(b[k + 1])}${hex(b[k + 2])}`;
const opacity = a => (a >= 0.9995 ? '' : ` opacity="${num(a)}"`);
const esc = s => String(s).replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g, '').replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
// Outline index 1..3 of a disc (square, octagon, diamond) inscribed in its circle; 0 is the circle.
const POLYGON = [null, [4, Math.PI / 4], [8, Math.PI / 8], [4, 0]];

function shapes(b, count) {
  let out = '';
  for (let v = 0; v < count; v += 6) {
    const k = v * SHAPE_STRIDE, [cx, cy, hx, hy] = [b[k], b[k + 1], b[k + 2], b[k + 3]], code = b[k + 10];
    const kind = Math.floor(code + 1e-6), shape = Math.round((code - kind) * 10), c = colour(b, k + 6), o = opacity(b[k + 9]);
    const fill = kind === 0 || kind === 2, ink = fill ? `fill="${c}"` : `fill="none" stroke="${c}" stroke-width="${num(Math.max(Math.min(hx, hy) * 0.06, 0.1))}"`;
    if (kind >= 2) {
      const box = `x="${num(cx - hx)}" y="${num(cy - hy)}" width="${num(2 * hx)}" height="${num(2 * hy)}"`;
      out += `<rect ${box} ${ink}${o}/>`;
    } else if (POLYGON[shape]) {
      const [sides, turn] = POLYGON[shape], points = [];
      for (let s = 0; s < sides; s++) {
        const a = turn + (2 * Math.PI * s) / sides - Math.PI / 2;
        points.push(`${num(cx + hx * Math.cos(a))},${num(cy + hy * Math.sin(a))}`);
      }
      out += `<polygon points="${points.join(' ')}" ${ink}${o}/>`;
    } else out += `<ellipse cx="${num(cx)}" cy="${num(cy)}" rx="${num(hx)}" ry="${num(hy)}" ${ink}${o}/>`;
  }
  return out;
}
function lines(b, count, width) {
  let out = '';
  for (let v = 0; v + 1 < count; v += 2) {
    const k = v * LINE_STRIDE, m = k + LINE_STRIDE;
    out += `<line x1="${num(b[k])}" y1="${num(b[k + 1])}" x2="${num(b[m])}" y2="${num(b[m + 1])}" stroke="${colour(b, k + 2)}" stroke-width="${num(width)}"${opacity(b[k + 5])}/>`;
  }
  return out;
}
function triangles(b, count) {
  let out = '';
  for (let v = 0; v + 2 < count; v += 3) {
    const k = v * LINE_STRIDE;
    if (b[k + 5] === 0) continue;
    const pts = [0, 1, 2].map(j => `${num(b[k + j * LINE_STRIDE])},${num(b[k + j * LINE_STRIDE + 1])}`).join(' ');
    out += `<polygon points="${pts}" fill="${colour(b, k + 2)}"${opacity(b[k + 5])}/>`;
  }
  return out;
}

/** Provisional (#295): `overview` (a result or a model) as a standalone SVG string; see `overview-svg.d.ts`. */
export function overviewToSvg(overview, {expanded, collapsed, selected = -1, shapes: outlines, trace, style, structured, edgeIds, labels = true, title, background, size = 1000} = {}) {
  const model = overview.overview ? overview : overviewModel(overview, edgeIds ?? null);
  const o = model.overview, r = o.rootRadius || 1, pad = r * 0.04, side = 2 * (r + pad);
  const b = overviewBuffers(model, expanded ?? new Map(), collapsed ?? new Set(), selected, {shapes: outlines, trace, style, structured});
  const n = b.count, unit = side / size;
  let body = '';
  if (background) body += `<rect x="${num(-r - pad)}" y="${num(-r - pad)}" width="${num(side)}" height="${num(side)}" fill="${esc(background)}"/>`;
  // Hairlines: one nominal pixel wide, as the GPU draws them.
  body += lines(b.edges, n.edges, unit) + triangles(b.buses, n.buses) + shapes(b.discs, n.discs) + shapes(b.back, n.back)
    + lines(b.routes, n.routes, unit * 1.5) + triangles(b.arrows, n.arrows) + shapes(b.front, n.front);
  if (labels) {
    const view = viewOf(model, -1, size, size, 1), world = view.scale;
    for (const l of labelsOf(model, expanded ?? new Map(), view, size, size, {collapsed: collapsed ?? new Set()})) {
      const x = view.centreX + (l.x - size / 2) / world, y = view.centreY + (l.y - size / 2) / world;
      body += `<text x="${num(x)}" y="${num(y)}" font-size="${num(l.size / world)}" font-family="system-ui, sans-serif" text-anchor="middle" dominant-baseline="middle" fill="#8a94a6">${esc(l.text)}</text>`;
    }
  }
  const head = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${num(-r - pad)} ${num(-r - pad)} ${num(side)} ${num(side)}" width="${size}" height="${size}"${title === undefined ? '' : ' role="img"'}>`;
  return `${head}${title === undefined ? '' : `<title>${esc(title)}</title>`}${body}</svg>`;
}
