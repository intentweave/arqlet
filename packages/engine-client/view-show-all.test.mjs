import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync,existsSync} from 'node:fs';
import {createEngine} from './wasm-client.js';
import {createSession} from './session.js';
import {createViewController} from './view-controller.js';
const wasm=new URL('./arqlet.wasm',import.meta.url);
const engine=existsSync(wasm)?await createEngine(readFileSync(wasm)):null;
const graph={nodes:[{id:'box',kind:'container',label:'box'},...Array.from({length:8},(_,i)=>({id:`c${i}`,kind:'node',label:`c${i}`,parentId:'box'}))],edges:[]};
for(const resident of [false,true])test(`showAll opens one aggregation in one step and respects the child bound (resident=${resident})`,{skip:!engine},async()=>{
 const session=createSession(engine,{resident});const view=createViewController(session);
 try{
  assert.equal((await view.import(graph,{limit:100,options:{levelOfDetail:{depth:0}}})).ok,true);
  assert.equal((await view.showRest('box',2)).ok,true);
  const before=JSON.stringify(view.getState().scene);
  const refused=await view.showAll('rest:box',{maxChildren:5});
  assert.equal(refused.ok,false);assert.match(refused.error,/exceeds maxChildren/);
  assert.equal(JSON.stringify(view.getState().scene),before,'a refusal changes no geometry');
  const steps=view.getState().steps;
  assert.equal((await view.showAll('rest:box',{maxChildren:6})).ok,true);
  assert.equal(view.getState().steps,steps+1,'all children opened in one controller step');
  assert.equal(view.getState().scene.nodes.filter(n=>n.parentId==='box').length,8);
  assert.ok(!view.getState().scene.nodes.some(n=>n.kind==='rest'));
  assert.equal((await view.back()).ok,true);
  const restored={...view.getState().scene};delete restored.layoutVersion;
  const original=JSON.parse(before);delete original.layoutVersion;
  assert.deepEqual(restored,original,'undo restores geometry while advancing the layout version');
 }finally{await session.close();}
});
