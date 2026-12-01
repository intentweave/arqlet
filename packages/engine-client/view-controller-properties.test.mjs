import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';
import {createSession} from './session.js';
import {createViewController} from './view-controller.js';
import {createSourceCache} from './source-cache.js';
import {createEngine} from './wasm-client.js';

const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = new URL('../../target/wasm32-unknown-unknown/release/arqlet_wasm.wasm', import.meta.url);
const wasm = existsSync(shipped) ? shipped : built;
const engine = existsSync(wasm) ? await createEngine(readFileSync(wasm)) : null;
const skip = !engine;

const graph = {
  nodes: [
    {id: 'box', kind: 'group', label: 'Box'},
    {id: 'a', kind: 'fn', label: 'Alpha', parentId: 'box'},
    {id: 'b', kind: 'fn', label: 'Beta', parentId: 'box'},
    {id: 'c', kind: 'fn', label: 'Gamma', parentId: 'box'},
    {id: 'out', kind: 'fn', label: 'Outside'},
  ],
  edges: [
    {id: 'ab', kind: 'calls', source: 'a', target: 'b'},
    {id: 'bc', kind: 'calls', source: 'b', target: 'c'},
    {id: 'co', kind: 'calls', source: 'c', target: 'out'},
  ],
};
const data = {a: {owner: 'Ann', status: 'ready'}, b: {owner: 'Bea', status: 'waiting'}, c: {owner: 'Cid', status: 'done'}, out: {owner: 'Dee'}};
const leafIds = scene => scene.nodes.filter(n => !n.container && !n.aggregate && n.kind !== 'rest' && n.kind !== 'attribute' && n.kind !== 'bus').map(n => n.id);

test('inside properties enrich only bounded visible leaves and do not export or relayout the graph', {skip}, async () => {
  const real = createSession(engine, {resident: true});
  let contentOptions, exports = 0;
  const session = new Proxy(real, {get: (target, key) => {
    if (key === 'content') return async options => { assert.ok(Array.isArray(options?.nodeIds), 'every property read is scoped'); if (options.nodeIds.length) contentOptions = options; return target.content(options); };
    if (key === 'exportSnapshot') return async (...args) => { exports++; return target.exportSnapshot(...args); };
    const value = target[key];
    return typeof value === 'function' ? value.bind(target) : value;
  }});
  const view = createViewController(session);
  assert.equal((await view.import(graph)).ok, true);
  assert.equal((await view.payload({set: {nodes: data}})).ok, true);
  const before = view.getState().snapshot.layoutVersion;
  const allVisible = leafIds(view.getState().scene);
  assert.equal((await view.showProperties({keys: ['owner', 'status'], mode: 'inside', maxNodes: 1})).ok, true);
  const state = view.getState();
  assert.equal(state.snapshot.layoutVersion, before);
  assert.ok(state.diff.nodes.changed.includes(contentOptions.nodeIds[0]), 'content-only changes reach incremental renderers');
  assert.equal(exports, 0, 'inside mode does not export a source graph to discover ids');
  assert.deepEqual(contentOptions.keys, ['owner', 'status']);
  assert.equal(contentOptions.nodeIds.length, 1);
  assert.equal(state.properties.shownLines, 2);
  assert.equal(state.properties.omittedNodes, allVisible.length - 1);
  const shown = state.scene.nodes.find(n => n.id === contentOptions.nodeIds[0]);
  assert.deepEqual(shown.propertyLines.map(line => line.key), ['owner', 'status']);
  assert.equal(state.scene.nodes.some(n => n.id === 'box' && n.propertyLines), false, 'containers are not property leaves');
  assert.equal((await view.showProperties(null)).ok, true);
  assert.equal(view.getState().snapshot.layoutVersion, before);
  assert.equal(view.getState().scene.nodes.some(n => n.propertyLines), false);
});

test('all-property caps report the number of omitted lines', {skip}, async () => {
  const view = createViewController(createSession(engine, {resident: true}));
  await view.import(graph);
  await view.payload({set: {nodes: data}});
  const result = await view.showProperties({keys: 'all', mode: 'inside', maxProperties: 1, maxLines: 2});
  assert.equal(result.ok, true);
  assert.equal(view.getState().properties.shownLines, 2);
  assert.equal(view.getState().properties.omittedLines, 5);
});

test('grow measures visible properties in one batch and off restores the original geometry', {skip}, async () => {
  const session = createSession(engine, {resident: true});
  const view = createViewController(session, {
    measureText: lines => ({width: 1000 + Math.max(...lines.map(line => line.length)), height: lines.length * 16}),
  });
  assert.equal((await view.import(graph, {options: {levelOfDetail: {depth: 1}}})).ok, true);
  await view.payload({set: {nodes: data}});
  await view.open('box');
  const organic = await view.apply({op: 'strategy', nodeId: 'box', strategy: 'organic'});
  assert.equal(organic.ok, true, JSON.stringify(organic));
  const start = view.getState();
  const originalScene = start.scene;
  const originalOptions = (await session.exportSnapshot()).options;
  const before = start.snapshot.layoutVersion;
  assert.equal((await view.showProperties({keys: ['owner', 'status'], mode: 'grow'})).ok, true);
  assert.equal(view.getState().snapshot.layoutVersion, before + 1, 'one measure batch for the toggle');
  assert.ok(view.getState().scene.nodes.find(n => n.id === 'a').bounds.width > originalScene.nodes.find(n => n.id === 'a').bounds.width);
  const grown = view.getState().snapshot.layoutVersion;
  assert.equal((await view.showProperties(null)).ok, true);
  assert.equal(view.getState().snapshot.layoutVersion, grown + 1, 'one restoration batch for off');
  assert.deepEqual(view.getState().scene.nodes.map(n => [n.id, n.bounds]), originalScene.nodes.map(n => [n.id, n.bounds]));
  assert.deepEqual(view.getState().scene.routes.map(r => [r.id, r.points]), originalScene.routes.map(r => [r.id, r.points]));
  const restored = (await session.exportSnapshot()).options;
  assert.deepEqual(restored.nodeSizes, originalOptions.nodeSizes);
  assert.deepEqual(restored.nodeRows, originalOptions.nodeRows);
});

test('rows mode preserves authored rows, adds a title row for rowless nodes, and restores sizes and rows', {skip}, async () => {
  const authored = [{id: 'name', label: 'Name', width: 80, height: 20}];
  const session = createSession(engine, {resident: true});
  const view = createViewController(session, {
    measureText: lines => ({width: lines[0].length * 8, height: 16}),
  });
  assert.equal((await view.import(graph, {options: {
    levelOfDetail: {depth: 1}, nodeSizes: {a: {width: 91, height: 52}}, nodeRows: {a: authored}, geometryRevisions: {a: 5},
  }})).ok, true);
  await view.payload({set: {nodes: data}});
  await view.open('box');
  const rawBefore = await view.getState();
  const initialOptions = (await session.exportSnapshot()).options;
  const version = rawBefore.snapshot.layoutVersion;
  assert.equal((await view.showProperties({keys: ['owner'], mode: 'rows'})).ok, true);
  assert.equal(view.getState().snapshot.layoutVersion, version + 1);
  const rowsA = view.getState().scene.nodes.find(n => n.id === 'a').rows;
  assert.equal(rowsA[0].id, authored[0].id);
  assert.equal(rowsA[0].label, authored[0].label);
  assert.ok(rowsA.some(row => row.id.startsWith('arqlet:property:owner')));
  const rowsB = view.getState().scene.nodes.find(n => n.id === 'b').rows;
  assert.equal(rowsB[0].id, 'arqlet:property:title');
  assert.equal(rowsB[0].label, 'Beta');
  const rowsVersion = view.getState().snapshot.layoutVersion;
  assert.equal((await view.showProperties(null)).ok, true);
  assert.equal(view.getState().snapshot.layoutVersion, rowsVersion + 1);
  const finalRows = view.getState().scene.nodes.find(n => n.id === 'a').rows;
  assert.deepEqual(finalRows.map(row => ({id: row.id, label: row.label})), authored.map(({id, label}) => ({id, label})));
  const restoredOptions = (await session.exportSnapshot()).options;
  assert.deepEqual(restoredOptions.nodeSizes, initialOptions.nodeSizes);
  assert.deepEqual(restoredOptions.nodeRows, initialOptions.nodeRows);
});

function demandSource({gated = false} = {}) {
  const loads = [], waiting = [];
  const source = {
    loads,
    release() { while (waiting.length) waiting.shift()(); },
    latestRevision: async () => 1,
    loadRevision: async () => ({revision: 1, graph}),
    loadProperties: async (_id, _revision, ids) => {
      loads.push([...ids.nodes, ...ids.edges]);
      if (gated) await new Promise(resolve => waiting.push(resolve));
      return {nodes: Object.fromEntries(ids.nodes.filter(id => data[id]).map(id => [id, data[id]])), edges: {}};
    },
  };
  return source;
}
const tick = () => new Promise(resolve => setTimeout(resolve, 5));

test('demand mode loads only selected keys for at most maxNodes visible leaves; all loads their rows', {skip}, async () => {
  const source = demandSource();
  const cache = createSourceCache({source, engine});
  const session = await cache.use('props', value => value);
  const demands = [];
  const view = createViewController(session, {resolveDemand: demand => { demands.push(demand); return cache.resolve('props', demand); }});
  assert.equal((await view.import(graph)).ok, true);
  await view.payload({loaded: {}});
  const visible = leafIds(view.getState().scene);
  assert.equal((await view.showProperties({keys: ['owner'], mode: 'inside', maxNodes: 1})).ok, true);
  assert.ok(demands.length > 0);
  assert.ok(demands.every(demand => demand.columns.every(column => column.key === 'owner')));
  assert.ok(demands.every(demand => demand.columns.every(column => column.ids.length <= 1)));
  assert.equal(source.loads.flat().length, 1);
  assert.ok(visible.includes(source.loads.flat()[0]));
  assert.equal(view.getState().properties.omittedNodes, visible.length - 1);

  demands.length = 0;
  await view.showProperties({keys: 'all', mode: 'inside', maxNodes: 1});
  assert.ok(demands.some(demand => demand.rows.nodes.length === 1 && demand.columns.length === 0));
  await cache.close();
});

test('a late property response from a previous import is discarded', {skip}, async () => {
  const session = createSession(engine, {resident: true});
  const content = session.content.bind(session);
  let release, hold = false;
  const delayed = new Proxy(session, {get: (target, key) => {
    if (key === 'content') return options => hold ? new Promise(resolve => { release = () => resolve({ok: true, contentRevision: 7, sequence: 0,
      nodes: Object.fromEntries(options.nodeIds.map(id => [id, {owner: 'stale'}])), edges: {}}); }) : content(options);
    const value = target[key];
    return typeof value === 'function' ? value.bind(target) : value;
  }});
  const view = createViewController(delayed);
  assert.equal((await view.import(graph)).ok, true);
  hold = true;
  const pending = view.showProperties({keys: ['owner'], mode: 'inside'});
  while (!release) await tick();
  hold = false;
  assert.equal((await view.import({...graph, nodes: graph.nodes.map(node => node.id === 'a' ? {...node, label: 'New Alpha'} : node)})).ok, true);
  release();
  const result = await pending;
  assert.ok(!result.ok || result.stale || result.cancelled, JSON.stringify(result));
  assert.equal(view.getState().scene.nodes.some(node => node.propertyLines?.some(line => line.text.includes('stale'))), false);
  assert.equal(view.getState().properties, null);
});

test('turning properties off while host text measurement is pending drops the stale size batch', {skip}, async () => {
  const session = createSession(engine, {resident: true});
  let entered, finish;
  const measuring = new Promise(resolve => { entered = resolve; });
  const gate = new Promise(resolve => { finish = resolve; });
  const view = createViewController(session, {measureText: async lines => {
    entered();
    await gate;
    return {width: 1200, height: lines.length * 16};
  }});
  assert.equal((await view.import(graph, {options: {levelOfDetail: {depth: 1}}})).ok, true);
  await view.payload({set: {nodes: data}});
  await view.open('box');
  const baseline = view.getState().snapshot.layoutVersion;
  const showing = view.showProperties({keys: ['owner'], mode: 'grow'});
  await measuring;
  const hiding = view.showProperties(null);
  finish();
  const [shown, hidden] = await Promise.all([showing, hiding]);
  assert.ok(!shown.ok || shown.stale || shown.cancelled, JSON.stringify(shown));
  assert.equal(hidden.ok, true, JSON.stringify(hidden));
  assert.equal(view.getState().snapshot.layoutVersion, baseline, 'the cancelled measure did not relayout');
  assert.equal(view.getState().properties, null);
  assert.equal(view.getState().scene.nodes.some(node => node.propertyLines), false);
  const restored = (await session.exportSnapshot()).options;
  assert.deepEqual(restored.nodeSizes, {});
});

test('off preserves newer unrelated sizes and measurement revision high-water marks', {skip}, async () => {
  const session=createSession(engine,{resident:true});
  const view=createViewController(session,{measureText:()=>({width:400})});
  try {
    await view.import(graph); await view.payload({set:{nodes:data}});
    await view.showProperties({keys:['owner'],mode:'grow',maxNodes:1});
    const grown=(await session.exportSnapshot()).options;
    await view.apply({op:'measure',sizes:{c:{width:520,height:90}}},'Resize c');
    assert.equal((await view.showProperties(null)).ok,true);
    const final=(await session.exportSnapshot()).options;
    assert.deepEqual(final.nodeSizes.c,{height:90,width:520});
    for(const [id,revision] of Object.entries(grown.geometryRevisions))assert.ok(final.geometryRevisions[id]>=revision);
  } finally {await session.close();}
});

test('content changed during text measurement cannot publish or measure stale property values', {skip}, async () => {
  let release,started;const waiting=new Promise(resolve=>started=resolve);
  const session=createSession(engine,{resident:true});
  const view=createViewController(session,{measureText:async()=>{started();await new Promise(resolve=>release=resolve);return {width:900};}});
  try {
    await view.import(graph);await view.payload({set:{nodes:data}});
    const version=session.snapshot.layoutVersion;
    const pending=view.showProperties({keys:['owner'],mode:'grow',maxNodes:1});
    await waiting;await session.payload({set:{nodes:{a:{owner:'new owner'}}}});release();
    assert.equal((await pending).stale,true);
    assert.equal(session.snapshot.layoutVersion,version);
    assert.ok(!view.getState().scene.nodes.some(node=>node.propertyLines));
  }finally{release?.();await session.close();}
});

test('switching rows and grow each uses one geometry step', {skip}, async () => {
  const session=createSession(engine,{resident:true});const view=createViewController(session,{measureText:()=>({width:700})});
  try{
    await view.import(graph);await view.payload({set:{nodes:data}});
    for(const mode of ['rows','grow','rows','inside']){
      const before=session.snapshot.layoutVersion;
      assert.equal((await view.showProperties({keys:['owner'],mode})).ok,true);
      assert.equal(session.snapshot.layoutVersion,before+1,mode);
    }
  }finally{await session.close();}
});

test('visible properties follow expansion, collapse, content changes and graph patches', {skip}, async () => {
  const session=createSession(engine,{resident:true});const view=createViewController(session);
  const until=async predicate=>{for(let n=0;n<100;n++){if(predicate())return;await new Promise(r=>setTimeout(r,5));}assert.fail('property refresh did not settle');};
  try{
    await view.import(graph,{options:{levelOfDetail:{depth:0}}});await view.payload({set:{nodes:data}});
    await view.showProperties({keys:['owner'],mode:'inside'});
    assert.deepEqual(view.getState().scene.nodes.filter(n=>n.propertyLines).map(n=>n.id),['out']);
    await view.showAll('box');
    await until(()=>view.getState().scene.nodes.find(n=>n.id==='a')?.propertyLines?.[0].text==='owner: Ann');
    await view.payload({set:{nodes:{a:{owner:'Updated'}}}});
    await until(()=>view.getState().scene.nodes.find(n=>n.id==='a')?.propertyLines?.[0].text==='owner: Updated');
    await view.apply({op:'patch',patch:{removeNodes:['a']}});
    await until(()=>view.getState().scene.nodes.some(n=>n.id==='b'&&n.propertyLines));
    assert.ok(!view.getState().scene.nodes.some(n=>n.id==='a'));
    await view.close('box');
    await until(()=>view.getState().scene.nodes.find(n=>n.id==='out')?.propertyLines?.length);
    assert.deepEqual(view.getState().scene.nodes.filter(n=>n.propertyLines).map(n=>n.id),['out']);
  }finally{await session.close();}
});

test('grow respects circle and square contours and restores their exact earlier bounds', {skip}, async () => {
  for(const shape of ['circle','square']){
    const session=createSession(engine,{resident:true});const view=createViewController(session,{measureText:()=>({width:320})});
    try{
      await view.import({nodes:[{id:'a',kind:'service',label:'A',shape}],edges:[]});await view.payload({set:{nodes:{a:{owner:'team'}}}});
      const before=view.getState().scene.nodes[0].bounds;
      assert.equal((await view.showProperties({keys:['owner'],mode:'grow'})).ok,true);
      const grown=view.getState().scene.nodes[0].bounds;assert.equal(grown.width,grown.height);
      assert.equal((await view.showProperties(null)).ok,true);
      assert.deepEqual(view.getState().scene.nodes[0].bounds,before);
    }finally{await session.close();}
  }
});

test('a settle overtaking a pending inside request restores the geometry actually on screen', {skip}, async () => {
  for (const mode of ['grow', 'rows']) {
    const real = createSession(engine, {resident: true});
    let hold = false, release, entered;
    const waiting = new Promise(resolve => { entered = resolve; });
    const session = new Proxy(real, {get(target, key) {
      if (key === 'content') return async options => {
        if (hold && options.nodeIds.length) {
          hold = false;
          entered();
          await new Promise(resolve => { release = resolve; });
        }
        return target.content(options);
      };
      const value = target[key];
      return typeof value === 'function' ? value.bind(target) : value;
    }});
    const view = createViewController(session, {measureText: () => ({width: 700})});
    try {
      await view.import(graph);
      await view.payload({set: {nodes: data}});
      const original = (await real.exportSnapshot()).options ?? {};
      const originalBounds = view.getState().scene.nodes.map(n => [n.id, n.bounds.width, n.bounds.height]);
      assert.equal((await view.showProperties({keys: ['owner'], mode})).ok, true);
      hold = true;
      const pending = view.showProperties({keys: ['owner'], mode: 'inside'});
      await waiting;
      await view.payload({set: {nodes: {out: {owner: 'Updated'}}}});
      for (let n = 0; n < 100; n++) {
        if (JSON.stringify(view.getState().scene.nodes.map(n => [n.id, n.bounds.width, n.bounds.height]))
          === JSON.stringify(originalBounds)) break;
        await tick();
      }
      release();
      assert.equal((await pending).stale, true);
      const exported = await real.exportSnapshot(); assert.ok(exported.graph);
      const restored = exported.options ?? {};
      assert.deepEqual(restored.nodeSizes ?? {}, original.nodeSizes ?? {}, mode);
      assert.deepEqual(restored.nodeRows ?? {}, original.nodeRows ?? {}, mode);
      assert.equal(view.getState().properties.mode, 'inside');
      assert.equal((await view.showProperties(null)).ok, true);
      const off = (await real.exportSnapshot()).options ?? {};
      assert.deepEqual(off.nodeSizes ?? {}, original.nodeSizes ?? {});
      assert.deepEqual(off.nodeRows ?? {}, original.nodeRows ?? {});
    } finally { release?.(); await real.close(); }
  }
});

test('engine-expanded square bounds do not become an authored size during a grow refresh', {skip}, async () => {
  const session = createSession(engine, {resident: true});
  const view = createViewController(session, {measureText: () => ({width: 320, height: 16})});
  try {
    await view.import({nodes: [{id: 'a', kind: 'service', label: 'A'}], edges: []});
    await view.payload({set: {nodes: {a: {owner: 'team'}}}});
    const original = (await session.exportSnapshot()).options ?? {};
    await view.showProperties({keys: ['owner'], mode: 'grow'});
    const measured = (await session.exportSnapshot()).options.nodeSizes.a;
    assert.notEqual(measured.width, measured.height);
    const grownVersion = session.snapshot.layoutVersion;
    await view.apply({op: 'shape', nodeId: 'a', shape: 'square'});
    for (let n = 0; n < 100; n++) {
      if (view.getState().snapshot.layoutVersion >= grownVersion + 2 && !view.getState().busy) break;
      await tick();
    }
    assert.equal(view.getState().scene.nodes[0].bounds.width, view.getState().scene.nodes[0].bounds.height);
    assert.equal((await view.showProperties(null)).ok, true);
    const exported = await session.exportSnapshot(); assert.ok(exported.graph);
    const restored = exported.options ?? {};
    assert.deepEqual(restored.nodeSizes ?? {}, original.nodeSizes ?? {});
    assert.equal(view.getState().scene.nodes[0].shape, 'square', 'the host shape edit survives');
    const bounds = view.getState().scene.nodes[0].bounds;
    assert.ok(bounds.width < measured.width, 'the grown size was not captured as the base');
  } finally { await session.close(); }
});
