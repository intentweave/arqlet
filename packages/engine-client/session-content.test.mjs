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
 assert.deepEqual(JSON.parse(JSON.stringify(col)),{ids:['a','b','c'],columns:{owner:['Ada','Bob',null],n:[1,null,null]}});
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
test('columnarSet (#342) keeps __proto__ a column and refuses rows and numbers the object form would not give alike',async()=>{
 const {columnarSet}=await import('./session.js');
 const col=columnarSet(JSON.parse('{"a":{"__proto__":7,"k":1},"b":{"k":2}}'));
 assert.equal(Object.prototype[0],undefined);
 assert.deepEqual(Object.keys(col.columns),['__proto__','k']);
 assert.deepEqual(JSON.parse(JSON.stringify(col)),JSON.parse('{"ids":["a","b"],"columns":{"__proto__":[7,null],"k":[1,2]}}'));
 assert.throws(()=>columnarSet({a:'xy'}),/must map keys to values/);
 assert.throws(()=>columnarSet({a:[1,2]}),/must map keys to values/);
 assert.throws(()=>columnarSet({a:{n:NaN}}),/not a finite number/);
 assert.throws(()=>columnarSet({a:{n:Infinity}}),/not a finite number/);
});
