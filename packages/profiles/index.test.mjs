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
