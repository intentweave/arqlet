// Tests of the native Node module (ADR 0030). They need a build of it: `node packages/node/build.mjs` (or
// `ARQLET_NODE_ADDON=<file>`); without one they are skipped and say so. The WASM comparisons also need
// `target/wasm32-unknown-unknown/release/arqlet_wasm.wasm` (cargo build -p arqlet-wasm --target wasm32-unknown-unknown
// --release).
import test from 'node:test';
import assert from 'node:assert/strict';
import {copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
import {execFileSync, spawnSync} from 'node:child_process';
import {tmpdir} from 'node:os';
import {pathToFileURL} from 'node:url';
import {join, relative} from 'node:path';
import {loadEngine, loadNativeEngine, nativeAvailable, nativeLoadError, platformKey} from './index.js';
import {createEngine} from '../engine-client/wasm-client.js';
import {createSession} from '../engine-client/session.js';
import {syntheticGraph} from '../engine-client/synthetic-graph.mjs';

const root = join(import.meta.dirname, '../..');
const wasmFile = join(root, 'target/wasm32-unknown-unknown/release/arqlet_wasm.wasm');
const native = nativeAvailable();
// In CI (or with ARQLET_REQUIRE_NATIVE) a module that is missing or fails to load is a failure, not a reason to skip.
if (!native && (process.env.CI || process.env.ARQLET_REQUIRE_NATIVE)) throw nativeLoadError();
const skipNative = native ? false : `no native module (${nativeLoadError().message}); build one with node packages/node/build.mjs`;
const skipWasm = skipNative || (existsSync(wasmFile) ? false : 'no WASM build in target/');

// A deterministic graph of `n` nodes in containers of ten, with cycles and parallel edges.
function graph(n, seed = 1) {
  let s = seed;
  const next = () => (s = (s * 1103515245 + 12345) % 2147483648) / 2147483648;
  const groups = Math.ceil(n / 10);
  const nodes = [
    ...Array.from({length: groups}, (_, g) => ({id: `g${g}`, kind: 'group', label: `Group ${g}`})),
    ...Array.from({length: n}, (_, i) => ({id: `n${i}`, kind: 'service', label: `Node ${i}`, parentId: `g${Math.floor(i / 10)}`})),
  ];
  const edges = Array.from({length: Math.round(n * 1.3)}, (_, i) => ({
    id: `e${i}`, kind: 'calls', source: `n${Math.floor(next() * n)}`, target: `n${Math.floor(next() * n)}`,
  }));
  return {nodes, edges};
}

const script = n => [
  {op: 'import', graph: graph(n, n), limit: 400},
  {op: 'direction', direction: 'lr'},
  {op: 'toggle', nodeId: 'g0'},
  {op: 'scene'},
  {op: 'intent'},
];

test('a relative path is resolved before loading', {skip: skipNative}, () => {
  const file = join(import.meta.dirname, `arqlet.${process.platform}-${process.arch}.node`);
  if (!existsSync(file)) return;
  assert.equal(nativeAvailable({path: relative(process.cwd(), file)}), true);
});

test('platform key names the prebuilt package', () => {
  assert.equal(platformKey('darwin', 'arm64'), 'darwin-arm64');
  assert.equal(platformKey('win32', 'x64'), 'win32-x64-msvc');
  assert.match(platformKey('linux', 'x64'), /^linux-x64-(gnu|musl)$/);
});

// The loader of an installed package finds the module in `@arqlet/node-<key>/arqlet.node` (a copy of the loader in an
// empty folder with a fake platform package holding the local build; the packed packages are tested by the release
// workflow's `node-binaries` job).
test('the loader resolves the platform package', {skip: skipNative}, () => {
  const local = process.env.ARQLET_NODE_ADDON || join(import.meta.dirname, `arqlet.${process.platform}-${process.arch}.node`);
  if (!existsSync(local)) return;
  const dir = mkdtempSync(join(tmpdir(), 'arqlet-node-loader-'));
  try {
    const pkg = join(dir, 'node_modules/@arqlet', `node-${platformKey()}`);
    mkdirSync(pkg, {recursive: true});
    writeFileSync(join(pkg, 'package.json'), JSON.stringify({name: `@arqlet/node-${platformKey()}`, version: '0.0.0'}));
    copyFileSync(local, join(pkg, 'arqlet.node'));
    writeFileSync(join(dir, 'package.json'), '{"type":"module"}');
    for (const f of ['index.js', 'engine-version.js']) copyFileSync(join(import.meta.dirname, f), join(dir, f));
    const env = {...process.env};
    delete env.ARQLET_NODE_ADDON;
    const out = execFileSync(process.execPath, ['--input-type=module', '-e',
      "const {loadEngine} = await import('./index.js'); const run = await loadEngine({engine: 'native'}); console.log(run.kind, (await run({op: 'estimate', request: {op: 'scene'}})).ok);"],
    {cwd: dir, env, encoding: 'utf8', timeout: 60000});
    assert.match(out, /^native /);
  } finally {
    rmSync(dir, {recursive: true, force: true});
  }
});

test('an unknown engine choice is refused, a missing module is reported', async () => {
  await assert.rejects(loadEngine({engine: 'gpu'}), /Unknown engine/);
  assert.throws(() => loadNativeEngine({path: join(root, 'no-such-module.node')}), /No native Arqlet module/);
  assert.equal(nativeAvailable({path: join(root, 'no-such-module.node')}), false);
  assert.match(nativeLoadError({path: join(root, 'no-such-module.node')}).message, /No native Arqlet module/);
});

test('dispatch, sessions and columns answer as the WASM engine', {skip: skipWasm}, async () => {
  const run = loadNativeEngine();
  const wasm = await createEngine(readFileSync(wasmFile));
  for (const request of [script(30)[0], {op: 'elkLayout', graph: {id: 'root', children: [{id: 'a', width: 30, height: 20}, {id: 'b', width: 30, height: 20}], edges: [{id: 'e', sources: ['a'], targets: ['b']}]}}]) {
    assert.deepEqual(await run(request), wasm(request));
  }
  const [mine, theirs] = [await run.openSession(), wasm.openSession()];
  for (const request of script(40)) assert.deepEqual(await mine.run(request), theirs.run(request));
  const [a, b] = [await mine.columns(), theirs.columns()];
  assert.deepEqual(Object.keys(a).sort(), Object.keys(b).sort());
  for (const key of Object.keys(b)) {
    if (ArrayBuffer.isView(b[key])) {
      assert.equal(a[key].constructor, b[key].constructor, key);
      assert.deepEqual([...a[key]], [...b[key]], key);
    } else assert.deepEqual(a[key], b[key], key);
  }
  // With the containers' stats (#236): their columns nested into `containerStats`, as by the WASM client.
  const overview = {op: 'overview', graph: graph(200), containerStats: true};
  const [o, p] = [await mine.overview(overview), theirs.overview(overview, {copy: true})];
  const plain = v => (ArrayBuffer.isView(v) ? [...v] : v && typeof v === 'object' && !Array.isArray(v)
    ? Object.fromEntries(Object.entries(v).map(([k, w]) => [k, plain(w)])) : v);
  assert.deepEqual(Object.keys(o.overview).sort(), Object.keys(p.overview).sort());
  assert.ok(ArrayBuffer.isView(o.overview.containerStats.share), 'the stats are typed arrays');
  for (const key of Object.keys(p.overview)) assert.deepEqual(plain(o.overview[key]), plain(p.overview[key]), key);
  await mine.close();
  theirs.close();
});

test('a timer fires while a long layout runs', {skip: skipNative}, async () => {
  const run = loadNativeEngine();
  const request = {op: 'import', graph: graph(1500), limit: 1500};
  let ticks = 0;
  const timer = setInterval(() => ticks++, 2);
  const started = performance.now();
  const answer = await run(request);
  const took = performance.now() - started;
  clearInterval(timer);
  assert.equal(answer.ok, true, answer.error);
  // The layout takes far longer than a tick; the event loop kept running the timer meanwhile.
  assert.ok(took > 20, `layout took ${took} ms`);
  assert.ok(ticks >= 3, `${ticks} ticks in ${took.toFixed(0)} ms`);
});

test('sessions in parallel answer as sessions one after the other', {skip: skipNative}, async () => {
  const run = loadNativeEngine();
  const sizes = [20, 35, 50, 65, 80, 95];
  const serial = [];
  for (const n of sizes) {
    const s = await run.openSession();
    const answers = [];
    for (const request of script(n)) answers.push(await s.text(JSON.stringify(request)));
    serial.push(answers);
    await s.close();
  }
  const parallel = await Promise.all(sizes.map(async n => {
    const s = await run.openSession();
    // All requests of a session sent at once: the session runs them one at a time, in order.
    const answers = await Promise.all(script(n).map(request => s.text(JSON.stringify(request))));
    await s.close();
    return answers;
  }));
  assert.deepEqual(parallel, serial);
  assert.deepEqual(run.sessions().sessions, []);
});

test('a closed session is unknown; the byte limit drops the least recently used idle session', {skip: skipNative}, async () => {
  const one = loadNativeEngine();
  const probe = await one.openSession();
  await probe.run(script(30)[0]);
  const weight = one.sessions().bytes;
  assert.ok(weight > 0);
  assert.deepEqual(await probe.close(), {ok: true});
  assert.deepEqual(await probe.run({op: 'scene'}), {ok: false, error: 'Unknown session'});

  const run = loadNativeEngine({sessionBytes: Math.floor(weight * 1.5)});
  const [a, b] = [await run.openSession(), await run.openSession()];
  await a.run(script(30)[0]);
  const answer = await b.run(script(30)[0]);
  assert.equal(answer.evictedSessions, 1);
  assert.deepEqual(run.sessions().sessions, [b.id]);
  assert.equal(run.sessions().evicted, 1);
  assert.equal((await a.run({op: 'scene'})).error, 'Unknown session');
});

test('memory and release answer the module heap', {skip: skipNative}, async () => {
  const run = loadNativeEngine();
  const s = await run.openSession();
  await s.run(script(30)[0]);
  const memory = await s.run({op: 'memory'});
  assert.equal(memory.ok, true);
  assert.ok(memory.heapBytes > memory.total, JSON.stringify(memory));
  assert.equal(memory.linearMemoryBytes, undefined);
  const released = await s.run({op: 'release', parts: ['columns']});
  assert.equal(released.ok, true);
  assert.ok(released.heapBytes > 0);
});

// ADR 0041, decision 5, addendum: `writes: 'inPlace'` is a per-session opt-in; the answers are those of the default session.
test('openSession({writes}) opts one session into in-place writes and answers the same', {skip: skipNative}, async () => {
  const run = loadNativeEngine();
  const [plain, fast] = [await run.openSession(), await run.openSession({writes: 'inPlace'})];
  const requests = [
    script(30)[0],
    {op: 'patch', scene: false, patch: {nodes: [{id: 'w0', kind: 'service', label: 'W', parentId: 'g0'}]}},
    {op: 'patch', scene: false, patch: {nodes: [{id: 'w1', kind: 'service', label: 'W', parentId: 'g0'}]}},
    {op: 'patch', scene: false, patch: {changeNodes: [{id: 'n3', label: 'renamed'}]}},
    {op: 'neighbourhood', nodeId: 'w1', hops: 1, direction: 'both'},
  ];
  for (const request of requests) assert.deepEqual(await fast.run(request), await plain.run(request), JSON.stringify(request).slice(0, 80));
  await assert.rejects(() => run.openSession({writes: 'sideways'}), /Unknown writes option/);
  assert.deepEqual(await (await run.openSession({writes: 'copy'})).close(), {ok: true});
});

test('trimMemory answers whether the platform can trim, and closing frees the live heap (#488)', {skip: skipNative}, async () => {
  const run = loadNativeEngine();
  assert.equal(typeof run.trimMemory(), 'boolean');
  const probe = await run.openSession();
  const live = async () => (await probe.run({op: 'memory'})).heapBytes;
  const before = await live();
  const source = await run.openSource(graph(400), {lenses: {by: {groups: Object.fromEntries(Array.from({length: 400}, (_, i) => [`n${i}`, [`k${i % 7}`]]))}}});
  const view = await source.openView({lens: 'by', overview: {options: {communities: 0}}});
  const open = await live();
  assert.ok(open > before);
  assert.deepEqual(await view.close(), {ok: true});
  assert.deepEqual(await source.close(), {ok: true});
  run.trimMemory();
  assert.ok(Math.abs((await live()) - before) < 200000, `the live heap returns to ${before}, is ${await live()}`);
  await probe.close();
});

test('createSession runs on it, resident, and recycles to the WASM engine', {skip: skipWasm}, async () => {
  const run = loadNativeEngine();
  const session = createSession(run);
  assert.equal(session.resident, true);
  await session.import(graph(40), {limit: 400});
  const toggled = await session.toggle('g1');
  assert.equal(toggled.ok, true, toggled.error);
  const before = await session.exportSnapshot();
  const wasm = await createEngine(readFileSync(wasmFile));
  const recycled = await session.recycle(wasm);
  assert.equal(recycled.ok, true, recycled.error);
  assert.deepEqual(await session.exportSnapshot(), before);
  assert.deepEqual(run.sessions().sessions, []);
});

test('loadEngine chooses native or WASM', {skip: skipWasm}, async () => {
  const native = await loadEngine({engine: 'native'});
  assert.equal(native.kind, 'native');
  const auto = await loadEngine({engine: 'auto'});
  assert.equal(auto.kind, 'native');
  const wasm = await loadEngine({engine: 'wasm', wasmUrl: new URL(`file://${wasmFile}`)});
  assert.equal(wasm.kind, 'wasm');
  assert.equal(wasm.fallbackReason, undefined);
  const fallback = await loadEngine({engine: 'auto', path: 'no-such-module.node', wasmUrl: new URL(`file://${wasmFile}`)});
  assert.equal(fallback.kind, 'wasm');
  assert.match(fallback.fallbackReason, /No native Arqlet module/);
  const request = script(25)[0];
  assert.deepEqual(await native(request), wasm(request));
});

// #319: export then load round-trips on the native module, also for a resident session whose client holds no snapshot.
async function nativeRoundTrip(n) {
  const run = loadNativeEngine();
  const {graph: big, payload} = syntheticGraph(n);
  const session = createSession(run);
  assert.equal(await session.exportSnapshot(), null, 'no graph yet');
  assert.equal((await session.import(big, {limit: 400, options: {levelOfDetail: {depth: 0}}})).ok, true);
  assert.equal((await session.payload({set: payload})).ok, true);
  const exported = await session.exportSnapshot();
  assert.ok(exported && exported.schemaVersion !== undefined);
  const other = createSession(run);
  const loaded = await other.load(exported, {reset: true});
  assert.equal(loaded.ok, true, loaded.error);
  assert.deepEqual(await other.exportSnapshot(), exported);
  assert.deepEqual(await other.scene(), await session.scene());
  await session.close();
  await other.close();
  assert.deepEqual(run.sessions().sessions, []);
}

test('export and load round-trip on the native module (#319)', {skip: skipNative}, async () => {
  await nativeRoundTrip(2000);
});

test('export and load at 200000 nodes on the native module (#319)', {skip: skipNative || !process.env.ARQLET_LARGE, timeout: 600000}, async () => {
  await nativeRoundTrip(200000);
});

// #319: after the last session.close() nothing of the module keeps the process alive.
test('the process exits after the last session is closed (#319)', {skip: skipNative}, () => {
  // As URLs: on Windows `import()` of an absolute path (`d:\\...`) is refused, only `file://` URLs load.
  const loader = pathToFileURL(join(import.meta.dirname, 'index.js')).href;
  const client = pathToFileURL(join(import.meta.dirname, '../engine-client/session.js')).href;
  const code = `
    const {loadNativeEngine} = await import(${JSON.stringify(loader)});
    const {createSession} = await import(${JSON.stringify(client)});
    const run = loadNativeEngine();
    const session = createSession(run);
    const nodes = Array.from({length: 30}, (_, i) => ({id: 'n' + i, kind: 'k', label: 'n' + i}));
    const edges = nodes.slice(1).map((n, i) => ({id: 'e' + i, kind: 'x', source: nodes[i].id, target: n.id}));
    if (!(await session.import({nodes, edges})).ok) throw Error('import');
    await session.exportSnapshot();
    await session.close();
    console.log('closed');`;
  const result = spawnSync(process.execPath, ['--input-type=module', '-e', code], {encoding: 'utf8', timeout: 30000});
  assert.equal(result.error, undefined, `the process did not exit within the timeout: ${result.error?.message}`);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /closed/);
});

test('engineVersion is the version an exported snapshot carries, native and WASM', {skip: skipNative}, async () => {
  const {engineVersion} = await import('./index.js');
  const {engineVersion: fromClient} = await import('../engine-client/engine-version.js');
  assert.equal(engineVersion, fromClient);
  const session = createSession(await loadEngine({engine: 'native'}), {resident: true});
  try {
    assert.equal((await session.import({nodes: [{id: 'a', kind: 'k', label: 'a'}], edges: []}, {limit: 1})).ok, true);
    assert.equal((await session.exportSnapshot()).engineVersion, engineVersion);
  } finally { await session.close(); }
});
