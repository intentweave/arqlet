#!/usr/bin/env node
// Assembles the static folder of the demo page (apps/demo/generated, git-ignored) from the sources of apps/demo, the packages it
// uses and the WASM module that `build.sh` built. Node 24+. Provisional (ADR 0047).
import {createHash} from 'node:crypto';
import {execFileSync} from 'node:child_process';
import {cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';
import {gzipSync} from 'node:zlib';

const root = join(import.meta.dirname, '..', '..');
const demo = join(root, 'apps', 'demo');
const out = join(demo, 'generated');
const wasmSource = join(root, 'target', 'wasm32-unknown-unknown', 'wasm-size', 'arqlet_wasm.wasm');
if (!existsSync(wasmSource)) throw Error(`${wasmSource} is missing: run apps/demo/build.sh`);

rmSync(out, {recursive: true, force: true});
mkdirSync(join(out, 'data'), {recursive: true});

// The page's own files.
for (const file of ['index.html', 'notices.html', 'demo.js', 'demo.css', 'theme.js', 'tour.js', 'tour.json', 'datasets.json', 'figures.json',
  // the try-it page (#986)
  'tryit.html', 'tryit.js', 'tryit.css', 'flowchart.js', 'live.js', 'share.js', 'examples.js',
  // the explorer (#706, taken over in #1058)
  'engine-host.js', 'scroll.js', 'glide.js', 'round.js', 'look.js', 'story.js', 'diagrams.js', 'galaxy.js', 'force.js', 'force-math.js', 'views.js', 'explorer.js', 'explorer-model.js', 'explorer-style.js', 'explorer.json']) cpSync(join(demo, file), join(out, file));

// Datasets: each is made by its generator (deterministic) and must match the recorded SHA-256 and counts.
const scratch = join(root, 'target', `tmp-demo-build-${process.pid}`);
mkdirSync(scratch, {recursive: true});
const datasets = JSON.parse(readFileSync(join(demo, 'datasets.json'), 'utf8'));
const demoSet = datasets.find(d => d.generator?.includes('--demo-out'));
if (demoSet) execFileSync('python3', [...demoSet.generator.slice(0, 1), '--demo-out', scratch, '--no-manifest'], {cwd: root, stdio: 'ignore'});
for (const d of datasets) {
  // A committed extract of public data (the explorer's) is read as it is; the others are made by their generators.
  const made = d.committed ? join(root, d.committed) : join(scratch, d.generated ?? d.file);
  if (!d.committed && !d.generator.includes('--demo-out')) {
    execFileSync('python3', d.generator.map(a => a === '{file}' ? made : a), {cwd: root, stdio: 'ignore'});
  }
  const bytes = readFileSync(made);
  const sha = createHash('sha256').update(bytes).digest('hex');
  if (sha !== d.sha256) throw Error(`dataset ${d.id}: SHA-256 is ${sha}, the record says ${d.sha256}`);
  const graph = JSON.parse(bytes);
  if (d.sidecar) {
    if (Object.keys(graph.born).length !== d.entries.born || Object.keys(graph.died).length !== d.entries.died) throw Error(`dataset ${d.id}: counts differ from the record`);
    writeFileSync(join(out, 'data', d.file), bytes);
    continue;
  }
  // A file of several graphs (`graphs`, as diagram-types): the record counts them together.
  const parts = graph.graphs ? Object.values(graph.graphs) : [graph];
  if (parts.reduce((n, g) => n + g.nodes.length, 0) !== d.nodes || parts.reduce((n, g) => n + g.edges.length, 0) !== d.edges) throw Error(`dataset ${d.id}: counts differ from the record`);
  writeFileSync(join(out, 'data', d.file), bytes);
}
rmSync(scratch, {recursive: true, force: true});

// The packages the page imports, as their .js files (no tests). The engine module goes beside its loader, where
// `loadEngine({query: true})` looks for it. The page uses relative imports, so it needs no import map.
const vendor = (pkg) => {
  const from = join(root, 'packages', pkg);
  const to = join(out, 'vendor', pkg);
  mkdirSync(to, {recursive: true});
  for (const f of readdirSync(from)) if (f.endsWith('.js') && !f.includes('.test.')) cpSync(join(from, f), join(to, f));
  return to;
};
vendor('viewer');
const engineDir = vendor('engine-client');
cpSync(wasmSource, join(engineDir, 'arqlet-engine-query.wasm'));

// The hero image: the shared object (arqlet-object), laid out by the engine module just copied and drawn by the viewer into static SVG,
// once per sheet of the first section (signal on the light tone, volt on the dark one), which goes into index.html in place of its
// placeholder. The page's CSS shows the drawing of the tone.
const {loadEngine} = await import(pathToFileURL(join(engineDir, 'engine.js')));
const {heroSvg} = await import(pathToFileURL(join(demo, 'hero.mjs')));
const {CANDIDATE_SHEETS} = await import(pathToFileURL(join(out, 'vendor', 'viewer', 'style.js')));
const hero = await heroSvg({root, graph: JSON.parse(readFileSync(join(out, 'data', 'arqlet-object.json'), 'utf8')), run: await loadEngine({query: true}),
  sheets: {signal: CANDIDATE_SHEETS.signal, volt: CANDIDATE_SHEETS.volt},
  label: 'A software system invented for this page: six groups of services, modules, stores and queues, nested two levels deep, with cycles, laid out by Arqlet'});
const indexFile = join(out, 'index.html');
const indexHtml = readFileSync(indexFile, 'utf8');
if (!indexHtml.includes('<!--hero-->')) throw Error('index.html has no <!--hero--> placeholder');
writeFileSync(indexFile, indexHtml.replace('<!--hero-->', hero.markup));

// The notices of the crates linked into the module (MIT and Apache-2.0 ask for them with every distribution).
const notices = execFileSync('node', [join(root, 'tools', 'third-party-notices.mjs'), '--package', 'arqlet-wasm',
  '--target', 'wasm32-unknown-unknown', '--features', 'query'], {cwd: root, encoding: 'utf8', maxBuffer: 1 << 28});
writeFileSync(join(out, 'THIRD_PARTY_NOTICES.md'), notices);
cpSync(join(root, 'LICENSE-MIT'), join(out, 'LICENSE-MIT'));
cpSync(join(root, 'LICENSE-APACHE'), join(out, 'LICENSE-APACHE'));

// The engine version is the workspace's (the page is pinned to one release); the module's size is what the page states.
const version = /^version = "([^"]+)"/m.exec(readFileSync(join(root, 'Cargo.toml'), 'utf8'))?.[1];
if (!version) throw Error('no workspace version in Cargo.toml');
const wasm = readFileSync(wasmSource);
writeFileSync(join(out, 'meta.json'), JSON.stringify({engineVersion: version, module: 'arqlet-engine-query.wasm', profile: 'wasm-size',
  rawBytes: wasm.length, gzipBytes: gzipSync(wasm, {level: 9}).length}, null, 1) + '\n');
console.log(`demo ${version}: ${out} (module ${wasm.length} bytes)`);
