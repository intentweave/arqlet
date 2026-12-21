// Usage: node tools/graph-to-svg.mjs GRAPH.json [--out FILE] [--limit N] [--options JSON] [--style PRESET] [--title TEXT]
//   [--background COLOUR]; needs a built layout-command (ARQLET_LAYOUT_COMMAND, else target/release, target/fast or target/debug).
// Provisional (#295): lays out a view of a graph file (an Intentweave export or a bare graph; the first N nodes, default all, with
// the default layout options unless `--options`) and writes it as a standalone SVG with `sceneToSvg` of @arqlet/viewer. Without
// `--out` the SVG goes to stdout. `--style` is a preset of style.js (sketch, metro, ...).
import {readFileSync, writeFileSync, existsSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {sceneToSvg} from '../packages/viewer/svg-export.js';
import {STYLE_PRESETS} from '../packages/viewer/style.js';

const ROOT = new URL('../', import.meta.url).pathname;
const args = process.argv.slice(2);
const option = name => {
  const i = args.indexOf(name);
  return i >= 0 ? args.splice(i, 2)[1] : undefined;
};
const fail = message => { console.error(`graph-to-svg: ${message}`); process.exit(2); };

const out = option('--out'), title = option('--title'), background = option('--background');
const options = JSON.parse(option('--options') ?? '{}'), limitArg = option('--limit'), styleName = option('--style');
if (styleName !== undefined && !(styleName in STYLE_PRESETS)) fail(`unknown --style "${styleName}"; one of ${Object.keys(STYLE_PRESETS).join(', ')}`);
if (limitArg !== undefined && !(Number.isInteger(Number(limitArg)) && Number(limitArg) > 0)) fail('--limit must be a positive integer');
const [file, ...rest] = args;
if (!file || rest.length) fail('usage: graph-to-svg.mjs GRAPH.json [--out FILE] [--limit N] [--options JSON] [--style PRESET] [--title TEXT] [--background COLOUR]');
const command = process.env.ARQLET_LAYOUT_COMMAND ?? ['release', 'fast', 'debug'].map(p => `${ROOT}target/${p}/layout-command`).find(existsSync);
if (!command) fail('no layout-command; build it (cargo build --release -p arqlet-runtime --bins) or set ARQLET_LAYOUT_COMMAND');

function call(request) {
  const result = spawnSync(command, [], {input: JSON.stringify(request), encoding: 'utf8', maxBuffer: 1 << 30});
  if (result.status !== 0) fail(result.stderr);
  const response = JSON.parse(result.stdout);
  if (!response.ok) fail(response.error);
  return response;
}

const raw = JSON.parse(readFileSync(file, 'utf8'));
const graph = raw.graph ?? raw;
const {snapshot} = call({op: 'import', graph, limit: limitArg ? Number(limitArg) : graph.nodes.length, options});
const {scene} = call({op: 'scene', snapshot});
const svg = sceneToSvg(scene, {...(styleName ? {style: STYLE_PRESETS[styleName]} : {}), ...(title !== undefined ? {title} : {}), ...(background ? {background} : {})}) + '\n';
if (out) writeFileSync(out, svg); else process.stdout.write(svg);
