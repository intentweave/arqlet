// Provisional (ADR 0061, #1154; first profile #1007). Acceptance: the profile `state-machine` gives, for the order lifecycle of the
// viewer's fixtures, the request the hand-written derivation (`stateMachineOptions`, the stored options that the engine's tests
// (crates/runtime/tests/statechart.rs) and the platform parity send through dispatch) gives, and the style of `STYLE_PRESETS.stateMachine`;
// a wrong profile is refused with the path; overrides win; a host's own profile (written here, outside the package) works with no engine change.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, writeFileSync, existsSync} from 'node:fs';
import {PROFILES, PROFILE_VERSION, ProfileError, applyProfile, validateProfile, mergeDeep} from './index.js';
import {stateMachineOptions} from '../viewer/state-machine.js';
import {STYLE_PRESETS, createStyle} from '../viewer/style.js';
import {sceneToText} from '../viewer/text.js';
import {spawnSync} from 'node:child_process';
import {createEngine} from '../engine-client/wasm-client.js';

const read = (path, base = '../viewer/fixtures/') => JSON.parse(readFileSync(new URL(base + path, import.meta.url), 'utf8'));
const {graph, model} = read('state-machine.graph.json'), stored = read('state-machine.options.json'), scene = read('state-machine.scene.json');
const profile = PROFILES['state-machine'];

test('the profile gives the request of the hand-written derivation, the stored options and the preset style', () => {
  const {request, style} = applyProfile(graph, profile, {model});
  assert.deepEqual(request, {op: 'import', graph, limit: graph.nodes.length, options: stateMachineOptions(graph, model)});
  assert.deepEqual(request.options, stored);
  assert.deepEqual(style, STYLE_PRESETS.stateMachine);
  assert.deepEqual(createStyle(style).theme, createStyle(STYLE_PRESETS.stateMachine).theme);
});

test('the same holds top to bottom, and the graph is completed where an extractor wrote no shapes', () => {
  const tb = {...graph, defaultDirection: 'tb'};
  assert.deepEqual(applyProfile(tb, profile, {model}).request.options, stateMachineOptions(tb, model));
  assert.deepEqual(applyProfile(tb, profile, {model}).request.options.nodeSizes.fork1, {width: 48, height: 8});
  const bare = {...graph, nodes: graph.nodes.map(({shape, points, ...n}) => n)};
  assert.deepEqual(applyProfile(bare, profile, {model}).request.graph, graph);
  assert.equal(bare.nodes.some(n => n.shape), false, 'the input is not changed');
  // No region: no lanes; no model: sizes only.
  const small = {nodes: [{id: 'a', kind: 'state', label: 'A'}], edges: []};
  assert.deepEqual(applyProfile(small, profile).request.options, {...stateMachineOptions(small), });
  assert.equal(applyProfile(small, profile).request.options.swimlanes, undefined);
});

test('a wrong profile is refused with a message that names the path', () => {
  const bad = (change, text) => assert.throws(() => validateProfile(mergeDeep(profile, change)), e => e instanceof ProfileError && text.test(e.message), text.source);
  bad({nodeKinds: {state: {colour: 'red'}}}, /profile\.nodeKinds\.state\.colour: unknown key/);
  bad({colour: 1}, /profile\.colour: unknown key/);
  bad({profile: PROFILE_VERSION + 1}, /profile\.profile: version 2 is newer/);
  bad({nodeKinds: {initial: {size: [16]}}}, /profile\.nodeKinds\.initial\.size: a pair/);
  bad({nodeKinds: {initial: {layer: 'middle'}}}, /profile\.nodeKinds\.initial\.layer: one of "first", "last"/);
  bad({edgeKinds: {transition: {label: [{fild: 'x'}]}}}, /edgeKinds\.transition\.label\[0\]\.fild: unknown key/);
  bad({style: {rules: [{selector: 'leaf', style: {}, extra: 1}]}}, /profile\.style\.rules\[0\]\.extra: unknown key/);
  assert.throws(() => validateProfile({name: 'x'}), /profile\.profile: the version field is missing/);
  assert.throws(() => validateProfile({profile: 1}), /profile\.name: the name is missing/);
  assert.throws(() => validateProfile([]), ProfileError);
  assert.throws(() => applyProfile(graph, profile, {overrides: {layout: {nope: 1}}}), /profile\.layout\.nope: unknown key/);
  assert.equal(validateProfile(profile), profile);
});

test('overrides win, per key and deeply, and the shipped profile is not changed', () => {
  const before = JSON.stringify(profile);
  const {request, style} = applyProfile(graph, profile, {model, overrides: {
    nodeKinds: {initial: {size: [20, 20]}, state: {text: {minWidth: 100}}},
    layout: {options: {markBackEdges: false, nodeSizes: {rejected: {width: 99, height: 41}}}},
    style: {rules: [{selector: 'leaf', style: {fill: '#000000'}}]},
  }});
  assert.deepEqual(request.options.nodeSizes['order.init'], {width: 20, height: 20});
  assert.equal(request.options.markBackEdges, false);
  assert.deepEqual(request.options.nodeSizes.rejected, {width: 99, height: 41});
  assert.equal(request.options.nodeSizes.pack.width, 100);
  assert.equal(request.options.swimlanes.kinds[0], 'region', 'what is not overridden stays');
  assert.deepEqual(style.rules, [{selector: 'leaf', style: {fill: '#000000'}}], 'arrays are replaced');
  assert.equal(JSON.stringify(profile), before);
  assert.equal(applyProfile(graph, profile, {model, limit: 7}).request.limit, 7);
});

test('golden picture: the scene of the profile\'s request, as text', () => {
  assert.deepEqual(applyProfile(graph, profile, {model}).request.options, stored, 'the scene fixture was laid out with these options');
  const text = sceneToText(scene, {scale: 12}), path = new URL('golden/state-machine.txt', import.meta.url);
  if (process.env.UPDATE_GOLDEN === '1' || !existsSync(path)) writeFileSync(path, text);
  assert.equal(text, readFileSync(path, 'utf8'));
  for (const label of ['Order', 'Processing', 'Capture', 'Draft', 'Ship']) assert.ok(text.includes(label), label);
});

test('a host\'s own profile, written outside the package, needs no engine change (ADR 0061 question 9)', () => {
  // A traffic-light controller as a "mode diagram": its own kinds, one fixed-size pseudo node, a label with a guard, its own style.
  const own = {
    profile: 1, name: 'mode-diagram',
    model: {nodes: 'modes', edges: 'switches'},
    nodeKinds: {mode: {text: {minWidth: 60, minHeight: 30, pad: 10, compartments: [{id: 'on', prefix: 'on / '}]}}, start: {shape: 'circle', size: [12, 12], layer: 'first'}},
    edgeKinds: {switch: {label: [{field: 'when'}, {field: 'guard', before: '[', after: ']'}]}},
    layout: {options: {markBackEdges: true}},
    style: {rules: [{selector: 'leaf[kind=mode]', style: {radius: 'pill'}}]},
  };
  const g = {nodes: [{id: 's', kind: 'start', label: ''}, {id: 'g', kind: 'mode', label: 'Green'}, {id: 'r', kind: 'mode', label: 'Red'}],
    edges: [{id: 'e0', kind: 'switch', source: 's', target: 'g'}, {id: 'e1', kind: 'switch', source: 'g', target: 'r'}, {id: 'e2', kind: 'switch', source: 'r', target: 'g'}]};
  const m = {modes: {g: {on: 'lampGreen'}}, switches: {e1: {when: 'timer', guard: 'night'}, e2: {when: 'timer'}}};
  const {request, style} = applyProfile(g, validateProfile(own), {model: m, measure: t => ({width: t.length, height: 10})});
  assert.deepEqual(request.options, {
    markBackEdges: true, layerHints: {s: 'first'},
    nodeSizes: {s: {width: 12, height: 12}, r: {width: 60, height: 30}},
    nodeRows: {g: [{id: 'title', label: 'Green', width: 60, height: 30}, {id: 'on', label: 'on / lampGreen', width: 14, height: 10}]},
    edgeLabels: {e1: {text: 'timer [night]', width: 13, height: 10}, e2: {text: 'timer', width: 5, height: 10}},
  });
  assert.equal(request.graph.nodes[0].shape, 'circle');
  assert.equal(style.rules[0].selector, 'leaf[kind=mode]');
});

// Provisional (#1150): the compartments `entry`, `do` and `exit` are foldable. The engine of the test is the WASM module (`LW_WASM`, or the
// playground's build) or else the native `layout-command` (`ARQLET_LAYOUT_COMMAND`, or `target/fast`); without either the test is skipped.
const wasmPath = process.env.LW_WASM ?? new URL('../../apps/playground/generated/arqlet.wasm', import.meta.url).pathname;
const native = process.env.ARQLET_LAYOUT_COMMAND ?? new URL('../../target/fast/layout-command', import.meta.url).pathname;
const engine = async () => existsSync(wasmPath) ? (await createEngine(readFileSync(wasmPath))).run : existsSync(native) ? r => JSON.parse(spawnSync(native, {input: JSON.stringify(r), maxBuffer: 1 << 28}).stdout.toString()) : null;

test('the profile\'s rows name their compartment, and a list of actions gives a row each', () => {
  const rows = stored.nodeRows;
  assert.ok(Object.values(rows).flat().filter(r => r.id !== 'title').every(r => r.compartment === r.id), 'entry, do and exit carry compartment');
  assert.ok(Object.values(rows).flat().filter(r => r.id === 'title').every(r => r.compartment === undefined), 'a title is no compartment');
  const m = {states: {...model.states, processing: {entry: ['startBatch', 'openLedger'], exit: 'closeBatch'}}};
  const got = applyProfile(graph, profile, {model: m}).request.options;
  assert.deepEqual(got.nodeRows.processing.map(r => [r.id, r.compartment]), [['entry', 'entry'], ['entry.2', 'entry'], ['exit', 'exit']]);
  assert.deepEqual(got, stateMachineOptions(graph, m));
  const plain = {...profile, nodeKinds: {...profile.nodeKinds, state: {text: {...profile.nodeKinds.state.text, compartments: profile.nodeKinds.state.text.compartments.map(({foldable, ...c}) => c)}}}};
  assert.equal(JSON.stringify(applyProfile(graph, plain, {model}).request.options.nodeRows).includes('compartment'), false, 'without foldable no row names one');
  assert.throws(() => validateProfile(mergeDeep(profile, {nodeKinds: {state: {text: {compartments: [{id: 'x', foldable: 'yes'}]}}}})), /foldable: a boolean is expected/);
});

test('folding the entry of Processing through the engine makes the box smaller, and unfolding restores it', async t => {
  const run = await engine();
  if (!run) return t.skip('run apps/playground/build.sh or cargo build --profile fast -p arqlet-runtime --bin layout-command first');
  const m = {states: {...model.states, processing: {entry: ['startBatch', 'openLedger', 'logStart'], exit: 'closeBatch'}}};
  const {request} = applyProfile(graph, profile, {model: m});
  const imported = await run(request);
  assert.equal(imported.ok, true, imported.error);
  const box = async snapshot => (await run({op: 'scene', snapshot})).scene.nodes.find(n => n.id === 'processing');
  const open = await box(imported.snapshot);
  assert.deepEqual(open.rows.map(r => r.id), ['entry', 'entry.2', 'entry.3', 'exit']);
  const at = snapshot => ({snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion});
  const folded = await run({op: 'measure', ...at(imported.snapshot), foldCompartments: {processing: {entry: true}}});
  assert.equal(folded.ok, true, folded.error);
  const small = await box(folded.snapshot);
  assert.deepEqual(small.rows.map(r => [r.id, r.label, r.folded]), [['compartment:entry', 'entry (3)', true], ['exit', 'exit / closeBatch', undefined]]);
  assert.ok(small.bounds.height < open.bounds.height, `the box gets smaller (${open.bounds.height} to ${small.bounds.height})`);
  const stale = await run({op: 'measure', ...at(folded.snapshot), expectedRevision: folded.snapshot.revision + 1, foldCompartments: {processing: {entry: false}}});
  assert.equal(stale.ok, false, 'a stale revision is refused, nothing applied');
  const back = await run({op: 'measure', ...at(folded.snapshot), foldCompartments: {processing: {entry: false}}});
  assert.equal(back.ok, true, back.error);
  const again = await box(back.snapshot);
  assert.deepEqual(again.rows.map(r => r.id), open.rows.map(r => r.id));
  assert.equal(again.bounds.height, open.bounds.height);
});
