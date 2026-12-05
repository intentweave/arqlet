import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync,existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';
const wasm=new URL('./arqlet.wasm',import.meta.url);
const engine=existsSync(wasm)?await createEngine(readFileSync(wasm)):null;
test('scoped session content reads only visible ids and chosen keys; the resync export stays whole',{skip:!engine},async()=>{
 const s=createSession(engine,{resident:true});
 try{
  await s.import({nodes:[{id:'a',kind:'service',label:'Alpha'},{id:'b',kind:'service',label:'Beta'}],edges:[]});
  await s.payload({set:{nodes:{a:{owner:'Ada',status:'ok'},b:{owner:'Bob',large:'x'.repeat(10000)}}}});
  const whole=await s.content();
  const part=await s.content({nodeIds:['a'],keys:['owner']});
  assert.deepEqual(part.nodes,{a:{owner:'Ada'}});assert.deepEqual(part.edges,{});
  assert.equal(part.contentRevision,whole.contentRevision);assert.ok(JSON.stringify(part).length<200);
  assert.deepEqual(await s.content(),whole);
  assert.deepEqual((await s.content({nodeIds:['a']})).nodes,{a:{owner:'Ada',status:'ok'}});
  await s.payload({loaded:{}});
  const demand=await s.content({nodeIds:['a'],keys:['missing']});
  assert.equal(demand.ok,false);assert.deepEqual(demand.demand.columns,[{on:'nodes',key:'missing',ids:['a']}]);
  await s.payload({loaded:{columns:demand.demand.columns}});
  assert.deepEqual((await s.content({nodeIds:['a'],keys:['missing']})).nodes,{a:{}});
  const row=await s.content({nodeIds:['a']});assert.deepEqual(row.demand.rows.nodes,['a']);
 }finally{await s.close();}
});
test('the columnar set (#342) gives the object form\'s content, in a session and through change',{skip:!engine},async()=>{
 const {columnarSet}=await import('./session.js');
 const rows={a:{owner:'Ada',n:1},b:{owner:'Bob'},c:{n:null}};
 const col=columnarSet(rows);
 assert.deepEqual(col,{ids:['a','b','c'],columns:{owner:['Ada','Bob',null],n:[1,null,null]}});
 const graph={nodes:[{id:'a',kind:'service',label:'A'},{id:'b',kind:'service',label:'B'},{id:'c',kind:'service',label:'C'}],edges:[]};
 const [o,c]=[createSession(engine,{resident:true}),createSession(engine,{resident:true})];
 try{
  await o.import(graph);await c.import(graph);
  const withoutNull={a:rows.a,b:rows.b};
  const want=await o.payload({set:{nodes:withoutNull}});
  const got=await c.payload({set:{nodes:col}});
  assert.deepEqual(got,want);
  assert.deepEqual(await c.content(),await o.content());
  const bad=await c.payload({set:{nodes:{ids:['a'],columns:{owner:['x','y']}}}});
  assert.equal(bad.ok,false);assert.match(bad.error,/2 values for 1 ids/);
  const more=await c.change({payload:{set:{nodes:columnarSet({b:{extra:true}})}}});
  assert.equal(more.ok,true);
  assert.equal((await c.content()).nodes.b.extra,true);
 }finally{await o.close();await c.close();}
});
