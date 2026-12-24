// Provisional (ADR 0061, #1154). Acceptance of the format: the viewer's presets `callGraph`, `ruleDependencies` and `causeEffect`
// as profiles give the very same style sheets (the oracle is STYLE_PRESETS) and the layout options a host derives today; a profile
// holds per node kind shape and compartments, per edge kind head, line, end labels and whether it sets the main direction, the
// layout options, lenses and drill-down levels; what nothing supports is refused with its path, every fault at once; the host wins.
// The engine tests send what `applyProfile` returns through `dispatch` (WASM module or native `layout-command`; skipped without).
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {spawnSync} from 'node:child_process';
import {PROFILES, ProfileError, applyProfile, validateProfile, mergeDeep, LAYOUT_OPTIONS} from './index.js';
import {STYLE_PRESETS, DEFAULT_THEME, createStyle} from '../viewer/style.js';
import {causeEffectOptions} from '../viewer/cause-effect.js';
import {createEngine} from '../engine-client/wasm-client.js';

const text = path => readFileSync(new URL(path, import.meta.url), 'utf8');
const fixture = name => JSON.parse(text(`../viewer/fixtures/${name}.graph.json`));
const causeEffect = fixture('cause-effect'), rules = fixture('rule-dependencies');
const calls = {
  nodes: ['main', 'parse', 'eval', 'print'].map(id => ({id, kind: 'function', label: id, parentId: null})),
  edges: [['main', 'parse'], ['main', 'eval'], ['eval', 'eval'], ['eval', 'print'], ['print', 'main']]
    .map(([source, target], i) => ({id: `c${i}`, kind: 'calls', source, target, weight: i + 1})),
};
const faults = (profile) => {
  try { validateProfile(profile); } catch (e) { assert.ok(e instanceof ProfileError, e.stack); return e; }
  return assert.fail('the profile was accepted');
};
const base = {profile: 1, name: 'x'};

test('the three presets as profiles give the same style sheets as STYLE_PRESETS', () => {
  for (const [name, preset, graph] of [['call-graph', 'callGraph', calls], ['rule-dependencies', 'ruleDependencies', rules], ['cause-effect', 'causeEffect', causeEffect]]) {
    validateProfile(PROFILES[name]);
    const {style} = applyProfile(graph, PROFILES[name]);
    assert.deepEqual(style, STYLE_PRESETS[preset], name);
    const a = createStyle(style), b = createStyle(STYLE_PRESETS[preset]);
    for (const n of graph.nodes) for (const container of [false, true]) assert.deepEqual(a.node({...n, container}), b.node({...n, container}), `${name} node ${n.id}`);
    for (const e of [...graph.edges, {id: 'k', kind: 'constraint'}]) for (const back of [false, true]) assert.deepEqual(a.edge({...e, back}), b.edge({...e, back}), `${name} edge ${e.id}`);
  }
});

test('the three profiles give the options a host derives today', () => {
  assert.equal(applyProfile(calls, PROFILES['call-graph']).request.options.markBackEdges, true);
  const ce = applyProfile(causeEffect, PROFILES['cause-effect']);
  assert.deepEqual(ce.request.options.layerHints, causeEffectOptions(causeEffect).layerHints);
  assert.deepEqual(ce.request.graph, causeEffect);
  const bare = {nodes: causeEffect.nodes.map(({shape, ...n}) => n), edges: causeEffect.edges};
  assert.deepEqual(applyProfile(bare, PROFILES['cause-effect']).request.graph, causeEffect, 'gates become circles, the direction lr');
  const r = applyProfile(rules, PROFILES['rule-dependencies']).request;
  assert.deepEqual([r.graph, Object.values(r.options).every(v => Object.keys(v).length === 0)], [rules, true]);
});

const full = {
  ...base,
  nodeKinds: {type: {text: {minWidth: 80, compartments: [{id: 'fields', foldable: true}, {id: 'methods', foldable: true, folded: true}]}}},
  edgeKinds: {
    inherits: {head: 'hollowTriangle', line: 'solid', setsDirection: true},
    has: {tail: 'diamond', head: 'open', line: '2 3', endLabels: {target: [{field: 'multiplicity'}]}},
  },
  layout: {direction: 'tb', options: {labelRoom: true, separateContainers: true, bundling: 'none'}},
  lenses: {byKind: {grouping: [{by: 'kind'}], filter: {edgeKinds: ['has']}, render: {strategy: 'layered'}}},
  drillDown: [{id: 'packages', levelOfDetail: {depth: 0}}, {id: 'types', levelOfDetail: {depth: 1}}],
  style: {rules: [{selector: 'edge[kind=has]', style: {stroke: '#888888'}}]},
};
const types = {
  nodes: [{id: 'p', kind: 'package', label: 'p', parentId: null}, {id: 'A', kind: 'type', label: 'A', parentId: 'p'}, {id: 'B', kind: 'type', label: 'B', parentId: 'p'}],
  edges: [{id: 'i', kind: 'inherits', source: 'B', target: 'A'}, {id: 'h', kind: 'has', source: 'A', target: 'B'}],
};
const model = {states: {A: {fields: ['x', 'y'], methods: ['f()', 'g()']}}, transitions: {h: {multiplicity: '0..*'}}};
const measure = t => ({width: 6 * t.length + 10, height: 18});

test('kinds, direction, lenses and drill-down levels of a profile reach the request and the style', () => {
  const out = applyProfile(types, full, {model, measure});
  assert.equal(out.request.graph.defaultDirection, 'tb');
  assert.deepEqual(out.request.options.foldedCompartments, {A: ['methods']});
  assert.deepEqual(out.request.options.edgeEndLabels, {h: {target: {text: '0..*', ...measure('0..*')}}});
  assert.equal(out.request.options.levelOfDetail, undefined, 'no level chosen');
  assert.deepEqual(applyProfile(types, full, {level: 'types'}).request.options.levelOfDetail, {depth: 1});
  assert.throws(() => applyProfile(types, full, {level: 'rows'}), /profile\.drillDown: no level "rows" \(packages, types\)/);
  assert.deepEqual(out.lenses, full.lenses);
  assert.deepEqual(out.style.rules, [
    {selector: 'edge[kind=inherits]', style: {arrowHead: 'hollowTriangle', dash: 'solid'}},
    {selector: 'edge[kind=has]', style: {stroke: '#888888', arrowStart: 'diamond', arrowHead: 'open', dash: '2 3'}},
  ]);
});

test('the host wins: overrides over kinds, style, direction, options and levels; nothing shared changes', () => {
  const before = JSON.stringify(full);
  const out = applyProfile(types, {...full, layout: {...full.layout, direction: 'tb'}}, {model, level: 'types', overrides: {
    edgeKinds: {has: {head: 'circle'}, uses: {line: 'dashed'}},
    layout: {direction: 'rl', options: {labelRoom: false, levelOfDetail: {depth: 2}}},
  }});
  const has = createStyle(out.style).edge(types.edges[1]);
  assert.deepEqual([has.arrowHead, has.arrowStart, has.stroke], ['circle', 'diamond', '#888888']);
  assert.equal(createStyle(out.style).edge({id: 'u', kind: 'uses'}).dash, '6 4');
  assert.deepEqual([out.request.options.labelRoom, out.request.options.levelOfDetail.depth], [false, 2]);
  assert.equal(out.request.graph.defaultDirection, 'rl');
  // The host's own style rule is not overwritten by the profile's kind specs.
  const own = applyProfile(types, full, {overrides: {style: {rules: [{selector: 'edge[kind=has]', style: {arrowHead: 'none'}}]}}});
  assert.equal(createStyle(own.style).edge(types.edges[1]).arrowHead, 'none');
  // A graph's own direction stands against the profile's, not against the host's.
  const lr = {...types, defaultDirection: 'lr'};
  assert.equal(applyProfile(lr, full).request.graph.defaultDirection, 'lr');
  assert.equal(applyProfile(lr, full, {direction: 'bt'}).request.graph.defaultDirection, 'bt');
  assert.equal(JSON.stringify(full), before);
});

test('what nothing supports is refused with its path, and every fault is named', () => {
  const error = faults({...base,
    nodeKinds: {a: {icon: 'class', head: ['baseType'], compartments: []}, b: {size: [1, 1], text: {}}, c: {bar: true}, d: {points: [[0, 0]]},
      e: {text: {compartments: [{id: 'm', title: 'M', folded: true}]}}},
    edgeKinds: {uses: {head: 'lollipop', setsDirection: false, line: 'wavy'}},
    layout: {direction: 'down', options: {nodeRow: true, labelRoom: 'yes', bundling: 'some', pins: {}, swimlanes: {kind: []}, levelOfDetail: {level: 1}}},
    lenses: {m: {op: 'liftRow'}, n: {render: {strategy: 'force', colour: 1}, grouping: [{by: 'containment'}]}},
    drillDown: [{id: 'x', rows: false}, 'members'],
    style: {theme: {leafColour: 'red'}, rules: [{selector: 'leaf >', style: {colour: 'red', arrowHead: 'x'}}]},
    constructor: 1, toString: 2,
  });
  const paths = error.faults.map(f => f.path);
  for (const path of ['nodeKinds.a.icon', 'nodeKinds.a.head', 'nodeKinds.a.compartments', 'nodeKinds.b.text', 'nodeKinds.c.bar', 'nodeKinds.d.points',
    'nodeKinds.e.text.compartments[0].title', 'nodeKinds.e.text.compartments[0].folded', 'edgeKinds.uses.head', 'edgeKinds.uses.setsDirection', 'edgeKinds.uses.line',
    'layout.direction', 'layout.options.nodeRow', 'layout.options.labelRoom', 'layout.options.bundling', 'layout.options.pins', 'layout.options.swimlanes.kind',
    'layout.options.levelOfDetail.level', 'lenses.m.op', 'lenses.m.render', 'lenses.n.render.strategy', 'lenses.n.render.colour', 'lenses.n.grouping[0].by',
    'drillDown[0].rows', 'drillDown[0].levelOfDetail', 'drillDown[1]', 'style.theme.leafColour', 'style.rules[0].selector', 'style.rules[0].style.colour',
    'style.rules[0].style.arrowHead', 'constructor', 'toString'])
    assert.ok(paths.includes(`profile.${path}`), `${path} is not among\n${error.message}`);
  assert.equal(error.message.split('\n').length, paths.length);
  assert.match(error.message, /profile\.nodeKinds\.a\.icon: icons are not supported/);
  assert.match(error.message, /profile\.edgeKinds\.uses\.setsDirection: .*not supported/);
  assert.match(faults({...base, nodeKinds: JSON.parse('{"__proto__": {}}')}).message, /profile\.nodeKinds\.__proto__/);
  // A kind named like a property of every object is no kind of the profile.
  const odd = {nodes: [{id: 'a', kind: 'constructor', label: 'a'}], edges: [{id: 'e', kind: 'toString', source: 'a', target: 'a'}]};
  assert.deepEqual(applyProfile(odd, base).request.graph, odd);
});

test('the lists of the validator are those of the viewer and of the engine contract', () => {
  validateProfile({...base, style: {theme: {...DEFAULT_THEME}}});
  const declared = text('../viewer/style.d.ts');
  for (const name of ['NodeStyle', 'EdgeStyle']) {
    const body = declared.slice(declared.indexOf(`interface ${name}`), declared.indexOf('}\n', declared.indexOf(`interface ${name}`))).replace(/\/\*\*?[\s\S]*?\*\//g, '');
    for (const [, key] of body.matchAll(/(\w+)\?:/g)) {
      const error = (() => { try { validateProfile({...base, style: {rules: [{selector: '*', style: {[key]: null}}]}}); } catch (e) { return e.message; } })();
      assert.doesNotMatch(error, /unknown key/, `${name}.${key}`);
    }
  }
  const contract = dir => text(`../contracts/src/generated/${dir}.ts`).replace(/\/\*[\s\S]*?\*\//g, '');
  const options = contract('LayoutOptions'), union = name => [...contract(name).matchAll(/"(\w+)"/g)].map(m => m[1]);
  for (const [key, type] of Object.entries(LAYOUT_OPTIONS)) {
    const declaredType = new RegExp(`[{,]\\s*${key}\\??: ([^,]+),`).exec(options)?.[1].replace(/ \| null/, '');
    assert.ok(declaredType, `${key} is not a layout option of the engine`);
    if (type === 'boolean' || type === 'number') assert.equal(declaredType.replace('bigint', 'number'), type, key);
    else if (Array.isArray(type) && declaredType !== 'boolean | "auto"') assert.deepEqual(type, union(declaredType), key);
  }
});

const wasmPath = process.env.LW_WASM ?? new URL('../../apps/playground/generated/arqlet.wasm', import.meta.url).pathname;
const native = process.env.ARQLET_LAYOUT_COMMAND ?? new URL('../../target/fast/layout-command', import.meta.url).pathname;
const engine = async () => existsSync(wasmPath) ? (await createEngine(readFileSync(wasmPath))).run : existsSync(native) ? r => JSON.parse(spawnSync(native, {input: JSON.stringify(r), maxBuffer: 1 << 28}).stdout.toString()) : null;

test('the engine takes what applyProfile returns: every shipped profile, folds, end labels, levels and lenses', async t => {
  const run = await engine();
  if (!run) return t.skip('run apps/playground/build.sh or cargo build --profile fast -p arqlet-runtime --bin layout-command first');
  const ok = async request => { const out = await run(request); assert.equal(out.ok, true, out.error); return out; };
  for (const [name, graph] of [['call-graph', calls], ['rule-dependencies', rules], ['cause-effect', causeEffect]]) {
    const {snapshot} = await ok(applyProfile(graph, PROFILES[name]).request);
    assert.equal(snapshot.graph.edges.length, graph.edges.length, name);
  }
  const out = applyProfile(types, full, {model, measure});
  const {snapshot} = await ok(out.request);
  const {scene} = await ok({op: 'scene', snapshot});
  assert.deepEqual(scene.nodes.find(n => n.id === 'A').rows.map(r => r.id), ['title', 'fields', 'fields.2', 'compartment:methods']);
  assert.ok(JSON.stringify(scene).includes('0..*'), 'the end label is placed');
  const packages = await ok(applyProfile(types, full, {level: 'packages'}).request);
  assert.deepEqual((await ok({op: 'scene', snapshot: packages.snapshot})).scene.nodes.map(n => n.id), ['p']);
  await ok({op: 'lens', graph: out.request.graph, lens: out.lenses.byKind});
});
