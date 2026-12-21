// Smoke test of the built demo page (ADR 0047, section 7). Node 24+. Run `sh apps/demo/build.sh` (or `node apps/demo/build.mjs`) first.
// It loads the built folder, runs every tour step's requests through the shipped module, checks each answer and that a second
// run gives identical output, and checks the folder: no cross-origin isolation, notices, links, figures, size budget.
// Provisional.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {existsSync, readFileSync, readdirSync, statSync} from 'node:fs';
import {join, relative} from 'node:path';
import {pathToFileURL} from 'node:url';

const root = join(import.meta.dirname, '..', '..');
const dist = join(import.meta.dirname, 'generated');
if (!existsSync(join(dist, 'meta.json'))) throw Error('apps/demo/generated is missing: run `sh apps/demo/build.sh` first');
const read = (...p) => readFileSync(join(dist, ...p), 'utf8');
const readJson = (...p) => JSON.parse(read(...p));

const meta = readJson('meta.json');
const tour = readJson('tour.json');
const datasets = readJson('datasets.json');
const figures = readJson('figures.json');

// The engine the page ships, loaded as the page loads it (`loadEngine({query: true})` beside its loader).
const {loadEngine} = await import(pathToFileURL(join(dist, 'vendor', 'engine-client', 'engine.js')));
const {runRequests, checkStep, scopeModel} = await import(pathToFileURL(join(dist, 'tour.js')));
const run = await loadEngine({query: true});

// 1. Every step: its requests through the module, its checks, and the same output twice.
assert.ok(tour.steps.length >= 1);
for (const step of tour.steps) {
  const record = datasets.find(d => d.id === step.dataset);
  assert.ok(record, `${step.id}: dataset ${step.dataset} has no record`);
  const bytes = readFileSync(join(dist, 'data', record.file));
  assert.equal(createHash('sha256').update(bytes).digest('hex'), record.sha256, `${step.id}: dataset hash`);
  const graph = JSON.parse(bytes);
  const first = await runRequests(run, step, graph);
  assert.deepEqual(checkStep(step, first), [], `${step.id}: checks`);
  if (step.id === 'edit') {
    // The boxes the edit did not touch keep their place: every box that is not an ancestor of the node the edit hung the new one on.
    const [, before, , after, stale] = first;
    const parent = new Map(graph.nodes.map(n => [n.id, n.parentId]));
    const touched = new Set();
    for (let at = step.requests[2].sourceId; at; at = parent.get(at)) touched.add(at);
    const was = new Map(before.scene.nodes.map(n => [n.id, n]));
    const kept = after.scene.nodes.filter(n => was.has(n.id) && !touched.has(n.id));
    assert.ok(kept.length >= 20, 'the edit step compares too few boxes');
    for (const n of kept) {
      const b = was.get(n.id);
      assert.deepEqual([n.x, n.y, n.width, n.height], [b.x, b.y, b.width, b.height], `${n.id} moved although the edit did not touch it`);
    }
    assert.equal(after.scene.nodes.length, before.scene.nodes.length + 1);
    assert.equal(stale.ok, false);
    assert.match(stale.error, /stale/i, `the stale edit's refusal: ${stale.error}`);
  }
  if (step.id === 'partial') {
    // The picture and the text list come from scopeModel: every edge across the frontier has its member end among the members and its other end among the stubs.
    const m = scopeModel(first[0]);
    assert.ok(m.members.length > 1 && m.stubs.length > 0 && m.across.length > 0);
    for (const b of m.across) {
      assert.ok(m.members.includes(b.member), `${b.id}: member end ${b.member} is not a member`);
      assert.ok(m.stubs.includes(b.other), `${b.id}: other end ${b.other} is not a stub`);
      assert.ok([b.source, b.target].includes(b.member) && [b.source, b.target].includes(b.other), `${b.id}: ends do not match its source and target`);
    }
    for (const e of m.inner) assert.ok(m.members.includes(e.source) && m.members.includes(e.target), `${e.id}: an inner edge leaves the members`);
  }
  const second = await runRequests(run, step, graph);
  assert.equal(JSON.stringify(second), JSON.stringify(first), `${step.id}: the same requests must give identical output`);
  console.log(`step ${step.id}: ${step.requests.length} requests, ${step.checks.length} checks passed, output identical on a second run`);
}

// 2. No cross-origin isolation and no SharedArrayBuffer (CLAUDE.md; ADR 0019).
const files = dir => readdirSync(dir).flatMap(f => statSync(join(dir, f)).isDirectory() ? files(join(dir, f)) : [join(dir, f)]);
const own = files(dist).filter(f => /\.(js|html|css|json)$/.test(f));
for (const file of own) {
  const text = readFileSync(file, 'utf8');
  assert.ok(!/SharedArrayBuffer|crossOriginIsolated|Cross-Origin-(Opener|Embedder)-Policy/.test(text), `${relative(dist, file)} needs cross-origin isolation`);
}
assert.ok(!existsSync(join(dist, '_headers')));

// 3. Third-party notices ship with the module; the licences too; the module's size is within its budget.
for (const f of ['THIRD_PARTY_NOTICES.md', 'LICENSE-MIT', 'LICENSE-APACHE']) assert.ok(existsSync(join(dist, f)), `${f} is missing`);
const wasmFile = join(dist, 'vendor', 'engine-client', 'arqlet-engine-query.wasm');
assert.equal(statSync(wasmFile).size, meta.rawBytes);
assert.ok(meta.rawBytes <= figures.budgetBytes, `the module is ${meta.rawBytes} bytes, over the budget of ${figures.budgetBytes}`);
console.log(`module: ${meta.rawBytes} bytes raw, ${meta.gzipBytes} gzip (budget ${figures.budgetBytes}), engine ${meta.engineVersion}`);

// 4. Links: every document a step names, and every link into docs/ or benchmarks/results/ in the page, exists in the repository.
const repoLink = /(?:blob\/main\/|\.\.\/)((?:docs|benchmarks\/results)\/[^"'#)\s]+)/g;
const named = new Set([...tour.steps.map(s => s.doc)]);
for (const f of ['index.html', 'notices.html', 'demo.js']) for (const m of read(f).matchAll(repoLink)) named.add(m[1]);
for (const doc of named) assert.ok(existsSync(join(root, doc)), `a link names ${doc}, which does not exist`);
for (const id of ['index.html', 'notices.html']) {
  for (const m of read(id).matchAll(/(?:href|src)="(?!https?:|data:|#|mailto:)([^"]+)"/g)) {
    assert.ok(existsSync(join(dist, m[1].split('#')[0])), `${id}: the link ${m[1]} does not resolve`);
  }
}

// 5. Figures: a number with a unit in the page's text must be on the allowlist (rule 7).
const text = [read('index.html'), read('notices.html'), ...tour.steps.flatMap(s => [s.title, s.caption, s.limits])].join('\n').replace(/<[^>]+>/g, ' ');
const unit = /\b\d[\d.,]*\s?(?:ms|s|MB|KB|kB|GB|nodes|edges)\b/g;
const allowed = new Set(figures.allow.map(a => a.text));
for (const m of text.matchAll(unit)) assert.ok(allowed.has(m[0].trim()), `a figure in the page text is not on the allowlist: "${m[0]}"`);

// 6. The try-it page (#986): its files are built, it makes no figure and no claim of speed, its links resolve, and every example is laid
// out by the shipped module in every strategy, twice with the same drawing.
{
  for (const f of ['tryit.html', 'tryit.js', 'tryit.css', 'flowchart.js', 'live.js', 'share.js', 'examples.js']) assert.ok(existsSync(join(dist, f)), `${f} is missing from the built folder`);
  const page = read('tryit.html');
  assert.ok(!page.match(unit), 'the try-it page states a figure with a unit');
  assert.ok(!/\b(fast|faster|fastest|instant|instantly|scales?|real-time|milliseconds?)\b/i.test(page.replace(/<[^>]+>/g, ' ')), 'the try-it page makes a claim of speed');
  for (const m of page.matchAll(/(?:href|src)="(?!https?:|data:|#|mailto:)([^"]+)"/g)) assert.ok(existsSync(join(dist, m[1].split('#')[0])), `tryit.html: the link ${m[1]} does not resolve`);
  const {parseFlowchart} = await import(pathToFileURL(join(dist, 'flowchart.js')));
  const {createLiveView} = await import(pathToFileURL(join(dist, 'live.js')));
  const {EXAMPLES} = await import(pathToFileURL(join(dist, 'examples.js')));
  for (const example of EXAMPLES) for (const strategy of ['layered', 'organic', 'octilinear']) {
    const input = parseFlowchart(example.text);
    const a = await createLiveView(run).update(input, {strategy});
    const b = await createLiveView(run).update(input, {strategy});
    assert.equal(a.ok, true, `${example.id} as ${strategy}: ${a.error}`);
    assert.equal(JSON.stringify(a.scene), JSON.stringify(b.scene), `${example.id} as ${strategy}: the same text must give the same drawing`);
  }
  console.log(`try-it page: ${EXAMPLES.length} examples in 3 strategies, identical on a second run`);
}

console.log('demo smoke test passed');
