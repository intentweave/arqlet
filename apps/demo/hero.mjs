// The hero image of the demo page (ADR 0047): a knowledge-graph extract (apps/demo/data/wikidata-physicists.json, Wikidata, CC0)
// laid out by the engine in the metro style (strategy `octilinear` with `octilinearRefine`, buses as lines) and painted by
// @arqlet/viewer's `renderSvg` into static SVG markup. Called by build.mjs with the built engine; also runnable alone:
//   node apps/demo/hero.mjs OUT.svg
// The colours are CSS variables (`var(--hero-...)`, defined in demo.css for both themes), so the SVG is inlined into index.html
// and follows the page's theme. Everything on it is the engine's output; nothing is drawn by hand. Provisional.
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

// The metro preset of the viewer, with its theme colours taken from CSS variables.
const sheet = metro => ({
  ...metro,
  palette: [1, 2, 3, 4, 5, 6].map(i => `var(--hero-line-${i})`),
  theme: {...metro.theme, frameFill: 'none', frameStroke: 'var(--hero-muted)', title: 'var(--hero-muted)', leafFill: 'var(--hero-station)',
    leafStroke: 'var(--hero-ink)', text: 'var(--hero-ink)', route: 'var(--hero-muted)', arrow: 'var(--hero-muted)', labelFill: 'var(--hero-station)',
    labelText: 'var(--hero-ink)', junctionFill: 'var(--hero-station)', junctionStroke: 'var(--hero-ink)'},
  rules: metro.rules.map(r => ({...r, style: Object.fromEntries(Object.entries(r.style).map(([k, v]) => [k,
    v === '#ffffff' ? 'var(--hero-station)' : v === '#1b1b1b' ? 'var(--hero-ink)' : v]))})),
});

/** The SVG markup of the hero image, from the graph file and the engine function `run` (as `loadEngine` returns it). */
export async function heroSvg({root, graphFile, run, label}) {
  const {renderSvg} = await import(pathToFileURL(join(root, 'packages', 'viewer', 'svg.js')));
  const {STYLE_PRESETS} = await import(pathToFileURL(join(root, 'packages', 'viewer', 'style.js')));
  const whole = JSON.parse(readFileSync(graphFile, 'utf8'));
  // The extract holds eight relations; the map draws the doctoral-advisor lines (the buses) among the people who have one.
  const edges = whole.edges.filter(e => e.kind === 'doctoral advisor');
  const linked = new Set(edges.flatMap(e => [e.source, e.target]));
  const graph = {...whole, nodes: whole.nodes.filter(n => linked.has(n.id)), edges};
  const imported = await run({op: 'import', graph, limit: graph.nodes.length, options: {busStyle: 'lines', octilinearRefine: true}});
  if (!imported.ok) throw Error(`hero: import failed: ${imported.error}`);
  const {scene} = await run({op: 'scene', snapshot: imported.snapshot});
  const svg = new Element('svg');
  renderSvg(svg, scene, {document, style: sheet(STYLE_PRESETS.metro)});
  svg.setAttribute('xmlns', 'http://www.w3.org/2000/svg');
  svg.setAttribute('role', 'img');
  svg.setAttribute('aria-labelledby', 'hero-title');
  svg.setAttribute('class', 'hero-svg');
  const title = new Element('title');
  title.setAttribute('id', 'hero-title');
  title.textContent = label;
  svg.children.unshift(title);
  delete svg.attrs.width; delete svg.attrs.height;
  // The picture is a figure with a text alternative, not a control: its 200 stations are no tab stops (the beat buttons and the sections come next).
  return {markup: markup(svg).replace(/lw-arrow-\d+/g, 'lw-arrow').replace(/ tabindex="0"/g, '').replace(/ role="button"/g, ''), nodes: scene.nodes.length, routes: scene.routes.length};
}

if (process.argv[1] === import.meta.filename) {
  const root = join(import.meta.dirname, '..', '..');
  const {loadEngine} = await import(pathToFileURL(join(root, 'apps', 'demo', 'generated', 'vendor', 'engine-client', 'engine.js')));
  const run = await loadEngine({query: true});
  const out = await heroSvg({root, graphFile: join(root, 'apps', 'demo', 'data', 'wikidata-physicists.json'), run, label: 'Hero'});
  writeFileSync(process.argv[2] ?? 'hero.svg', out.markup);
  console.log(`${out.nodes} nodes, ${out.routes} routes`);
}
