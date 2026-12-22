import {renderSvg} from './svg.js';
import {createStyle} from './style.js';

// Provisional (#295): a scene as a standalone SVG string. No DOM: renderSvg, the one painter, draws into a minimal element tree
// that is written out here, so the file is the drawing the browser shows, in Node, a worker or the browser alike. Interaction
// (selection, hover, controls, trace) is not part of a file; the handlers renderSvg attaches are simply not written.
class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
  removeAttribute(k) { delete this.attrs[k]; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
// Characters XML 1.0 does not allow are dropped.
const CONTROL = /[\u0000-\u0008\u000b\u000c\u000e-\u001f]/g;
const escape = s => String(s).replace(CONTROL, '').replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
function markup(node) {
  const attrs = Object.entries(node.attrs).map(([k, v]) => ` ${k}="${escape(v)}"`).join('');
  let inner = node.textContent ? escape(node.textContent) : '';
  for (const child of node.children) inner += markup(child);
  return inner ? `<${node.tag}${attrs}>${inner}</${node.tag}>` : `<${node.tag}${attrs}/>`;
}

/** Provisional (#295): `scene` (or its columns) as a standalone SVG document string; see `svg-export.d.ts`. */
export function sceneToSvg(scene, options = {}) {
  const {title, background, idPrefix = 'lw-arrow', ...rest} = options;
  // A file has no pointer: handlers (`on...`), which would also add controls, and a trace, a drawing over the scene, are left out.
  const own = Object.fromEntries(Object.entries(rest).filter(([key]) => !key.startsWith('on')));
  const svg = new Element('svg');
  renderSvg(svg, scene, {...own, idPrefix, document, keyed: false, trace: null});
  svg.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
  const front = [];
  if (title !== undefined) {
    svg.setAttribute('role', 'img');
    const label = new Element('title');
    label.textContent = title;
    front.push(label);
  }
  if (background) {
    const [x, y, width, height] = svg.attrs.viewBox.split(' ').map(Number);
    const back = new Element('rect');
    let fill = background;
    if (background === true) {
      // Provisional (#1065): the surface of the sheet's page tokens, a gradient from top to bottom where the sheet has one.
      const page = createStyle(own.style).page;
      if (!page) throw new Error('background: true needs a sheet with page tokens (MONO_LIGHT, themeSheet, ...)');
      fill = page.surface;
      if (page.surfaceGradient) {
        const id = `${idPrefix}-gradient-background`, gradient = new Element('linearGradient'), defs = new Element('defs');
        Object.assign(gradient.attrs, {id, x1: 0, y1: 0, x2: 0, y2: 1});
        for (const [offset, colour] of [[0, page.surfaceGradient.from], [1, page.surfaceGradient.to]]) {
          const stop = new Element('stop');
          Object.assign(stop.attrs, {offset, 'stop-color': colour});
          gradient.append(stop);
        }
        defs.append(gradient);
        front.push(defs);
        fill = `url(#${id})`;
      }
    }
    Object.assign(back.attrs, {x, y, width, height, fill});
    front.push(back);
  }
  svg.children.unshift(...front);
  return markup(svg);
}
