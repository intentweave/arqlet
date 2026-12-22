// The hero image of the demo page (ADR 0047, 9.10): the shared object (`arqlet-object`, apps/demo/data/arqlet-object.json) laid out by
// the engine in its layered style and painted by @arqlet/viewer's `renderSvg` into static SVG markup, once per sheet of the first section
// (`signal` on the light tone, `volt` on the dark one); the page shows the one that matches the tone. Called by build.mjs with the built
// engine; also runnable alone:
//   node apps/demo/hero.mjs OUT.svg
// Why layered and not the metro style: the metro style (`octilinear`, `octilinearRefine`, buses as lines) draws buses, and the object has
// none, only groups nested two levels deep; the metro drawing of the Wikidata extract (earlier hero) needed its lines. Everything on the
// picture is the engine's output; nothing is drawn by hand. Provisional.
import {readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

class Element {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.textContent = ''; }
  append(...items) { this.children.push(...items); }
  replaceChildren() { this.children = []; }
  setAttribute(k, v) { this.attrs[k] = v; }
}
const document = {createElementNS: (_, tag) => new Element(tag)};
const escape = s => String(s).replace(/&/g, '&amp;').replace(/"/g, '&quot;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
const markup = node => {
  if (!(node instanceof Element)) return '';
  const attrs = Object.entries(node.attrs).map(([k, v]) => ` ${k}="${escape(v)}"`).join('');
  const inner = (node.textContent ? escape(node.textContent) : '') + node.children.map(markup).join('');
  return inner ? `<${node.tag}${attrs}>${inner}</${node.tag}>` : `<${node.tag}${attrs}/>`;
};
// Two drawings sit in one page: every id (arrowheads, glow, the title) gets the sheet's name, so that no `url(#id)` points at the other drawing.
const scoped = (text, name) => {
  const ids = [...new Set([...text.matchAll(/(?<![\w-])id="([^"]+)"/g)].map(m => m[1]))];
  return ids.reduce((s, id) => s.replaceAll(` id="${id}"`, ` id="${id}-${name}"`).replaceAll(`url(#${id})`, `url(#${id}-${name})`).replaceAll(` aria-labelledby="${id}"`, ` aria-labelledby="${id}-${name}"`), text);
};

// The port and track options of #1072, uncrossTracks and keepPortsOffCorners (#1094): on this object they spread bunched ports and parallel runs
// apart and keep ports off corners without adding crossings or bends. sideNodesByPeers (#1099, provisional) puts the ports of a group in its
// first rank: on this object crossings 131 to 89, bends 223 to 305 (the owner accepts more bends where crossings fall). Not defaults; the
// import sections use the same options, so the drawing does not change between them.
const HERO_OPTIONS = {alignPorts: true, orderPortsByApproach: true, spreadPorts: true, separateTracks: true, uncrossTracks: true, keepPortsOffCorners: true, sideNodesByPeers: true};

/**
 * The SVG markup of the hero image in each of `sheets` (`{name: sheet}`), from the graph and the engine function `run` (as `loadEngine`
 * returns it). One import and one scene: the drawings differ in colour only. Returns `{markup, nodes, routes}`.
 */
export async function heroSvg({root, graph, run, label, sheets}) {
  const {renderSvg} = await import(pathToFileURL(join(root, 'packages', 'viewer', 'svg.js')));
  const imported = await run({op: 'import', graph, limit: 100, options: HERO_OPTIONS});
  if (!imported.ok) throw Error(`hero: import failed: ${imported.error}`);
  const {scene} = await run({op: 'scene', snapshot: imported.snapshot});
  const drawings = Object.entries(sheets).map(([name, style]) => {
    const svg = new Element('svg');
    renderSvg(svg, scene, {document, style});
    svg.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
    svg.setAttribute('role', 'img');
    svg.setAttribute('aria-labelledby', 'hero-title');
    svg.setAttribute('class', 'hero-svg');
    svg.setAttribute('data-sheet', name);
    const title = new Element('title');
    title.setAttribute('id', 'hero-title');
    title.textContent = label;
    svg.children.unshift(title);
    delete svg.attrs.width; delete svg.attrs.height;
    // The picture is a figure with a text alternative, not a control: its boxes are no tab stops (the beat buttons and the sections come next).
    const text = markup(svg).replace(/lw-arrow-\d+/g, 'lw-arrow').replace(/ tabindex="0"/g, '').replace(/ role="button"/g, '');
    return scoped(text, name);
  });
  return {markup: drawings.join('\n'), nodes: scene.nodes.length, routes: scene.routes.length};
}

if (process.argv[1] === import.meta.filename) {
  const root = join(import.meta.dirname, '..', '..');
  const {loadEngine} = await import(pathToFileURL(join(root, 'apps', 'demo', 'generated', 'vendor', 'engine-client', 'engine.js')));
  const {CANDIDATE_SHEETS} = await import(pathToFileURL(join(root, 'packages', 'viewer', 'style.js')));
  const graph = JSON.parse(readFileSync(join(root, 'apps', 'demo', 'data', 'arqlet-object.json'), 'utf8'));
  const out = await heroSvg({root, graph, run: await loadEngine({query: true}), label: 'Hero', sheets: {signal: CANDIDATE_SHEETS.signal, volt: CANDIDATE_SHEETS.volt}});
  writeFileSync(process.argv[2] ?? 'hero.svg', out.markup);
  console.log(`${out.nodes} nodes, ${out.routes} routes`);
}
