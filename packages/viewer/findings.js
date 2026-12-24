// Provisional (#1008): a findings overlay. A host (a rule analysis, a decision-table check, a statechart check) names problems by
// the ids of the elements they concern; the overlay lays them over a drawing as style and markers and knows no semantics of its
// own. Nothing moves: the scene's nodes and routes are the very same objects (only `labels` gains the markers), so the layout
// stays byte-identical, and the style is an ordinary style sheet, which `renderSvg` and the GPU layers read alike.
import {createStyle} from './style.js';

/** The looks of the kinds a host names. Colours are CSS colours; `dash` is a stroke-dasharray. A kind not here is drawn as `looks[kind]` of the options, or not at all. */
export const FINDING_LOOKS = Object.freeze({
  // Red, thick, with the finding's text at every named route.
  conflict: Object.freeze({stroke: '#e5484d', strokeWidth: 3, width: 3, opacity: 1}),
  // Grey: the element is muted (an attribute that nothing reads).
  unchecked: Object.freeze({fill: '#5f6b7a', stroke: '#8a95a5', text: '#d5dbe3'}),
  // Dashed amber: the edges of a cycle, its back arrow included.
  cycle: Object.freeze({stroke: '#e0a030', strokeWidth: 2.5, width: 2.5, dash: '7 4', opacity: 1}),
});

// The later look wins where an element has several findings: conflict over cycle over unchecked.
const ORDER = ['unchecked', 'cycle', 'conflict'];
const LABELLED = ['conflict'];
const LABEL_HEIGHT = 18, CHAR_WIDTH = 6.6, LABEL_PADDING = 10;

const meets = (a, b) => a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height;

// The point half way along a polyline.
function middle(points) {
  let total = 0;
  for (let i = 1; i < points.length; i++) total += Math.hypot(points[i].x - points[i - 1].x, points[i].y - points[i - 1].y);
  let rest = total / 2;
  for (let i = 1; i < points.length; i++) {
    const [a, b] = [points[i - 1], points[i]], len = Math.hypot(b.x - a.x, b.y - a.y);
    if (rest <= len && len > 0) return {x: a.x + (b.x - a.x) * rest / len, y: a.y + (b.y - a.y) * rest / len};
    rest -= len;
  }
  return points[0];
}

/**
 * Lays `findings` (`{kind, elements: [id, …], text?}`; elements are node ids and route ids) over a scene. Returns
 * `{scene, style, marked, unknown}`: `scene` is `scene` with the markers added to `labels` (the finding's `text` at the middle of
 * each named route, moved down by its height until it meets no other label, for the kinds in `options.labelKinds`, by default `conflict`), `style` is `options.base` (a sheet, default
 * none) with one rule per named element appended (so it is for `renderSvg`, `sceneBuffers` and the other renderers alike),
 * `marked` the ids of the nodes and routes marked, `unknown` the named ids that are in no node, route or bundle's `members` (hidden
 * or collapsed elements are not in the scene). An id of an edge inside a bundle marks the bundle's route. Throws on an id the
 * selectors of style.js cannot name (a space or a bracket).
 */
export function findingsOverlay(scene, findings, options = {}) {
  const looks = {...FINDING_LOOKS, ...(options.looks ?? {})}, labelKinds = options.labelKinds ?? LABELLED;
  const nodes = new Set(scene.nodes.map(n => n.id)), routes = new Map(scene.routes.map(r => [r.id, r]));
  const inBundle = new Map();
  for (const r of scene.routes) for (const m of r.members ?? []) if (!inBundle.has(m)) inBundle.set(m, r.id);
  const known = id => (nodes.has(id) || routes.has(id) ? id : inBundle.get(id));
  const wanted = new Map(), labels = [], marked = new Set(), unknown = new Set();
  const rank = kind => { const i = ORDER.indexOf(kind); return i < 0 ? ORDER.length : i; };
  // The findings in the order of their looks (stable), so that the rules' order decides.
  const list = [...findings].map((f, i) => [f, i]).sort(([a, i], [b, j]) => rank(a.kind) - rank(b.kind) || i - j);
  for (const [f] of list) {
    const look = looks[f.kind];
    for (const named of f.elements ?? []) {
      const id = known(named);
      if (id === undefined) { unknown.add(named); continue; }
      if (/[\s[\]]/.test(id)) throw Error(`findingsOverlay: the id "${id}" cannot be a selector`);
      if (look) { wanted.set(`${f.kind}\u0000${id}`, {id, look}); marked.add(id); }
      const route = routes.get(id);
      if (look && route && labelKinds.includes(f.kind) && f.text && !labels.some(l => l.id === `finding:${id}`)) {
        const at = middle(route.points), width = Math.round(String(f.text).length * CHAR_WIDTH + LABEL_PADDING);
        const bounds = {x: Math.round(at.x - width / 2), y: Math.round(at.y - LABEL_HEIGHT / 2), width, height: LABEL_HEIGHT};
        // One height down at a time until the label meets no other label (the scene's own included).
        while ([...(scene.labels ?? []), ...labels].some(l => meets(l.bounds, bounds))) bounds.y += LABEL_HEIGHT;
        labels.push({id: `finding:${id}`, kind: 'edge', text: String(f.text), bounds});
      }
    }
  }
  const base = options.base ?? {};
  const style = {...base, rules: [...(base.rules ?? []), ...[...wanted.values()].map(({id, look}) => ({selector: `#${id}`, style: look}))]};
  return {scene: labels.length ? {...scene, labels: [...(scene.labels ?? []), ...labels]} : scene, style, marked, unknown: [...unknown]};
}

/** The resolved style of an overlay (`createStyle` of its sheet), for a host that wants one value. */
export const overlayStyle = overlay => createStyle(overlay.style);
