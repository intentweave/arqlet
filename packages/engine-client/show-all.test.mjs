import {test} from 'node:test';
import assert from 'node:assert/strict';
import {showAllRequest} from './show-all.js';

const parent={id:'box',aggregate:true,container:false,collapsed:true,childCount:8,hiddenCount:8};
const scene=(...nodes)=>({nodes});
test('show all uses one engine reveal request for the exact number of hidden direct children',()=>{
 assert.deepEqual(showAllRequest(scene(parent),'box'),{op:'reveal',more:{container:'box',count:8}});
 assert.equal(showAllRequest(scene({...parent,container:true,collapsed:false,hiddenCount:0}),'box'),null);
});
test('synthetic rests address their container, communities keep their own engine id',()=>{
 const rest={...parent,id:'rest:box',kind:'rest',aggregate:false,parentId:'box',hiddenCount:3};
 assert.deepEqual(showAllRequest(scene(rest),'rest:box'),{op:'reveal',more:{container:'box',count:3}});
 assert.deepEqual(showAllRequest(scene({...parent,id:'community:box:1',kind:'community'}),'community:box:1'),{op:'reveal',more:{container:'community:box:1',count:8}});
});
test('the direct-child bound refuses before any request and is never silently truncated',()=>{
 assert.throws(()=>showAllRequest(scene(parent),'box',{maxChildren:7}),/exceeds maxChildren/);
 assert.deepEqual(showAllRequest(scene(parent),'box',{maxChildren:8}).more.count,8);
 for(const maxChildren of [0,-1,1.5,Infinity,NaN])assert.throws(()=>showAllRequest(scene(parent),'box',{maxChildren}),/positive safe integer/);
});
test('only a visible aggregation with a known count can be expanded',()=>{
 assert.throws(()=>showAllRequest(scene(parent),'unknown'),/Unknown visible aggregation/);
 assert.throws(()=>showAllRequest(scene({id:'a'}),'a'),/Not an aggregation/);
 assert.throws(()=>showAllRequest(scene({...parent,hiddenCount:NaN}),'box'),/Unknown hidden child count/);
});
