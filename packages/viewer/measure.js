// Provisional (#772): the viewer measures label text, so a host need not. The engine stays pure: it takes sizes (`edgeLabels`,
// `portLabels`, `nodeText`: `{text, width, height}`) and never measures. A measurer is canvas text metrics or SVG `getBBox` in a
// browser, and a deterministic width table where there is neither (Node, a worker without a canvas), so the same text gets the
// same size on every machine that uses the table.

// Advance widths in 1/1000 em of the standard Helvetica metrics for U+0020..U+007E, in that order.
const TABLE = [
  278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278,
  556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
  1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778,
  667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
  333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556,
  556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/** The height of one line of label text, in scene units; the viewer draws the lines of a label this far apart. */
export const LINE_HEIGHT = 15;
/** The room around the text inside a label's box: the viewer draws text this far from the left edge. */
export const LABEL_PAD_X = 4;
export const LABEL_PAD_Y = 4;

function tableWidth(text, fontSize) {
  let units = 0;
  for (const ch of text) {
    const c = ch.codePointAt(0);
    // Control characters (a stray `\r`, a tab) take no room.
    if (c < 32 || (c >= 127 && c < 160)) continue;
    // Wide (CJK, fullwidth) characters take a full em; other characters outside ASCII take a typical letter's width.
    units += c >= 32 && c <= 126 ? TABLE[c - 32] : c >= 0x2e80 ? 1000 : 556;
  }
  return (units * fontSize) / 1000;
}

/**
 * A measurer: `{kind, width(text, fontSize)}` with the width of one line in scene units. `kind` is `'canvas'`, `'svg'` or
 * `'table'`. In a browser it uses a 2D canvas context, else an SVG text element's `getBBox` (the `document` it needs is
 * `options.document`, default `globalThis.document`), else the table. `font` is the CSS font family; `kind` forces a kind.
 */
export function createMeasurer(options = {}) {
  const {font = 'sans-serif', kind} = options;
  const document = options.document ?? globalThis.document;
  if (kind !== 'table' && kind !== 'svg' && document?.createElement) {
    let context = null;
    try { context = document.createElement('canvas')?.getContext?.('2d') ?? null; } catch { context = null; }
    if (context && typeof context.measureText === 'function') {
      return {kind: 'canvas', width: (text, fontSize) => { context.font = `${fontSize}px ${font}`; return context.measureText(text).width; }};
    }
  }
  if (kind !== 'table' && document?.createElementNS && document.body?.append) {
    const NS = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(NS, 'svg');
    svg.setAttribute('style', 'position:absolute;visibility:hidden;width:0;height:0');
    const node = document.createElementNS(NS, 'text');
    svg.append(node);
    document.body.append(svg);
    if (typeof node.getBBox === 'function') {
      return {kind: 'svg', width: (text, fontSize) => {
        node.setAttribute('font-size', fontSize); node.setAttribute('font-family', font);
        node.textContent = text; return node.getBBox().width;
      }};
    }
    svg.remove?.();
  }
  return {kind: 'table', width: tableWidth};
}

/**
 * The size of a text of one or more lines (`\n` between them) as the engine takes it: `{text, width, height}`. The width is the
 * longest line plus the room on both sides, rounded up to a whole unit; the height is `LINE_HEIGHT` per line plus the room above
 * and below. `options`: `fontSize` (default 12, the size the viewer draws labels in), `anchor` (edge labels: ask for an anchor).
 */
export function measureText(text, measurer, options = {}) {
  const fontSize = options.fontSize ?? 12;
  const lines = String(text).split('\n');
  const widest = Math.max(...lines.map(line => measurer.width(line, fontSize)));
  const spec = {text: String(text), width: Math.ceil(widest) + 2 * LABEL_PAD_X, height: lines.length * LINE_HEIGHT + 2 * LABEL_PAD_Y};
  if (options.anchor) spec.anchor = true;
  return spec;
}

/**
 * The options of a host's text: `{edges: {edgeId: text}, ports: {portId: text}, nodes: {nodeId: text}}` (each part optional) to
 * `{edgeLabels, portLabels, nodeText}`, the maps `import` and `configure` take (an empty part is left out). Edge labels ask for
 * an anchor on their route. `measurer` is `createMeasurer()` by default.
 */
export function measureLabels({edges = {}, ports = {}, nodes = {}} = {}, measurer = createMeasurer(), options = {}) {
  const make = (texts, extra) => Object.fromEntries(Object.entries(texts).map(([id, text]) => [id, measureText(text, measurer, {...options, ...extra})]));
  const out = {};
  if (Object.keys(edges).length) out.edgeLabels = make(edges, {anchor: true});
  if (Object.keys(ports).length) out.portLabels = make(ports, {});
  if (Object.keys(nodes).length) out.nodeText = make(nodes, {});
  return out;
}
