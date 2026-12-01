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
