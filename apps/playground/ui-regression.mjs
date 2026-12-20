import {bindNavigation} from '@arqlet/viewer/navigation.js';
import {evaluateSnapshot} from './comparison.js';
import {withAggregatedWeights} from './aggregation.js';
import {routeDetails,routeConflictsOf} from '@arqlet/viewer/routes.js';
import {renderSvg} from '@arqlet/viewer/svg.js';
import {hoverPath,foldedPath} from '@arqlet/viewer/hover-path.js';
import {createStyle,themeFromCss,STYLE_PRESETS} from '@arqlet/viewer/style.js';
import {sceneOf} from '@arqlet/engine-client/engine.js';
import {Selection,describeSelection} from './generated/editor/index.js';
// App-level regression with a minimal DOM and actual WASM. Not a visual browser test.
import {readFileSync} from 'node:fs';
import {runInNewContext} from 'node:vm';
import assert from 'node:assert/strict';
import {createEngine} from '@arqlet/engine-client/wasm-client.js';
import {refinementFits} from './revisions.js';
import {createSession as createLayoutSession,httpRun} from '@arqlet/engine-client/session.js';
import {createViewController} from '@arqlet/engine-client/view-controller.js';
import {GeometryReports} from './geometry.js';
import {describeDetails} from './details-text.js';
import {containmentRows} from '../../packages/containment-tree/model.js';
import {settingsOf,rootSettingsOf} from '../../packages/containment-tree/settings.js';
import {renderContainmentTree,settingsElementOf,layoutFieldsElementOf} from '../../packages/containment-tree/render.js';
const initial=JSON.parse(readFileSync(new URL('./generated/snapshot.json',import.meta.url)));
const graph=JSON.parse(readFileSync(new URL('./generated/graph.json',import.meta.url)));
const exampleIndex=JSON.parse(readFileSync(new URL('./generated/examples/index.json',import.meta.url)));
// The page has no preset selector; a config set is applied through the options JSON (as `configure` takes it).
const lesbarConfigSet=JSON.parse(readFileSync(new URL('../../benchmarks/presets/lesbar.json',import.meta.url))).configSet;
import {GraphStore} from '../../examples/e2e-store/store.mjs';
import {createAdapter} from '../../examples/e2e-store/adapter.mjs';
const engine=await createEngine(readFileSync(new URL('./generated/arqlet.wasm',import.meta.url)));
class Element{
 constructor(){this.children=[];this.value='';this.checked=false;this.disabled=false;this.clientWidth=1200;this.clientHeight=800;this.textContent='';this.dataset={};this.style={};this.tabIndex=0;}
 contains(){return false;}
 closest(){return null;}
 focus(){}
 scrollIntoView(){}
 addEventListener(){}
 removeEventListener(){}
 get classList(){const set=this._classes??=new Set();return {add:c=>set.add(c),remove:c=>set.delete(c),contains:c=>set.has(c),toggle:(c,on)=>{if(on??!set.has(c))set.add(c);else set.delete(c);}};}
 append(...items){this.children.push(...items);}
 replaceChildren(...items){this.children=items;}
 setAttribute(k,v){this[k]=v;}
 click(){if(!this.disabled)this.onclick?.();}
}
const ids=new Map();const get=id=>{if(!ids.has(id))ids.set(id,new Element());return ids.get(id);};
// The opt-in automatic single pass in a deployment mode: it reaches the engine through that mode's lane, a pin (outside single
// pass) falls back with a report instead of failing, and the view is left as it was.
// Hover path (#984): the pointer over a node lights its path from the scene (stage 1, no engine call, every mode); held, the
// engine adds the whole path (stage 2, through the mode's lane). The expected hops come from an independent computation
// (relaxation over the drawn routes, not the viewer's walk). `markHoverPath` is recorded: the DOM here is a stand-in.
const hoverFlow=async mode=>{
 get('hover-path').checked=true;get('hover-depth').value='3';
 const read=source=>runInNewContext(source,context);
 const scene=read('shownScene'),depth=3;
 const node=get('graph').children.find(e=>e.children&&e['data-node-id']&&scene.routes.some(r=>r.source===e['data-node-id']||r.target===e['data-node-id']));
 assert.ok(node,`${mode}: a drawn node with a route`);
 const id=node['data-node-id'];
 const relax=next=>{const hop=new Map([[id,0]]);for(let round=0;round<scene.routes.length+1;round++)for(const r of scene.routes){const [from,to]=next(r);if(hop.has(from)&&hop.get(from)<depth&&!(hop.get(to)<=hop.get(from)+1))hop.set(to,hop.get(from)+1);}return hop;};
 const expected=new Map();for(const m of [relax(r=>[r.source,r.target]),relax(r=>[r.target,r.source])])for(const [n,h] of m)expected.set(n,Math.min(h,expected.get(n)??Infinity));
 const opsBefore=backendOps.length,sessionBefore=sessionOps.length,marksBefore=hoverMarks.length,timersBefore=new Set(timers.keys());
 node.onpointerenter();
 const near=hoverMarks.slice(marksBefore).at(-1);
 assert.ok(near,`${mode}: the hover is drawn at once`);
 assert.deepEqual([...near.path.nodes].map(([n,v])=>[n,v.hop]).sort(),[...expected].sort(),`${mode}: the path is the nodes within ${depth} hops, with their shortest hops`);
 assert.equal(backendOps.length,opsBefore,`${mode}: stage 1 asks no engine`);assert.equal(sessionOps.length,sessionBefore);
 assert.deepEqual(read('viewController.getState().hoverPath.origin'),{nodeId:id});
 // Held: the engine answers (neighbourhood before and after, in this mode's lane); the full path replaces the near one.
 for(const [key,fn] of [...timers])if(!timersBefore.has(key)){timers.delete(key);await fn();}
 await settle();
 const full=hoverMarks.slice(marksBefore).at(-1);
 assert.ok(full!==near&&near.cleared,`${mode}: the held hover replaces the near path`);
 assert.ok(full.path.nodes instanceof Set&&full.path.nodes.has(id),`${mode}: the engine's path holds the node`);
 const engineNodes=read('viewController.getState().fullPath.nodes');
 for(const n of expected.keys())assert.ok(engineNodes.includes(n),`${mode}: the engine's path holds ${n}, which the scene's path holds`);
 node.onpointerleave();
 assert.equal(read('viewController.getState().hover'),null,`${mode}: the pointer left`);
 assert.equal(read('viewController.getState().fullPath'),null);
 assert.ok(hoverMarks.slice(marksBefore).every(m=>m.cleared),`${mode}: everything drawn is taken away again`);
 console.log(`Hover path passed in ${mode} mode: ${expected.size} elements within ${depth} hops, then the engine's path (${engineNodes.length} nodes).`);
};
const autoSinglePass=async mode=>{
 const leaf=latest.graph.nodes.find(n=>!latest.graph.nodes.some(c=>c.parentId===n.id)).id;
 get('options-json').value='{"singlePassAuto": true}';get('apply-options').click();await settle();
 assert.notEqual(latest.options?.singlePassAuto,false,`${mode}: the option reaches the view (on by default, omitted)`);
 assert.notEqual(latest.options?.singlePass,false,`${mode}: single pass runs where it works`);
 get('options-json').value=JSON.stringify({pins:{[leaf]:{x:40,y:60}}});get('apply-options').click();await settle();
 assert.equal(latest.options?.singlePass,false,`${mode}: a pin leaves single pass`);
 assert.ok(latest.layoutDiagnostics.some(d=>d.startsWith('Single pass was not used:')),`${mode}: the fallback is reported`);
 assert.deepEqual(latest.options.pins[leaf],{x:40,y:60},`${mode}: the pin holds`);
 get('options-json').value='{"pins": {}, "singlePassAuto": false}';get('apply-options').click();await settle();
 assert.equal(latest.options?.singlePassAuto,false,`${mode}: the option can be turned off`);
 console.log(`Automatic single pass passed in ${mode} mode.`);
};
get('auto').checked=true;get('name').value='Test node';get('mode').value='split';get('example').value='default';
let storeServing=false;const storeCalls=[];
const store=new GraphStore().load({nodes:graph.nodes.map(({id,kind,label,parentId=null})=>({id,kind,label:label??id,parentId})),edges:graph.edges.map(({id,kind,source,target})=>({id,kind,source,target:target??null}))});
const storeAdapter=createAdapter(store);
const timers=new Map();let tid=0,backendCalls=0,latest=null;const backendOps=[];
const backendSessions=new Map(),sessionOps=[];let sessionKey=0,closedSessions=0;
// The requests that change something (the view controller also reads the scene and the remembered decisions).
const changeOps=()=>backendOps.filter(op=>op!=='scene'&&op!=='intent');
let holdReplies=false;const heldReplies=[];
class Worker{
 postMessage({requestId,request}){const response=engine(request);if(response.ok&&response.snapshot)latest=response.snapshot;const deliver=()=>this.onmessage({data:{requestId,...response}});if(holdReplies)heldReplies.push(deliver);else queueMicrotask(deliver);}
}
// What the page registers on the document (key handlers), so that a test can press keys.
const listeners={};
// The scene view of the large-view mode (ADR 0025, V4) needs a GPU and a real DOM: here a stand-in records what the page asks of it.
const hoverMarks=[];
const sceneViews=[];let sceneNavigation=null;
const fakeSceneView=async(host,scene,options)=>{const v={backend:'webgl2',layer:'far',host,options,scenes:[scene],states:[options.state],destroyed:false,view:{centreX:0,centreY:0,scale:1},
 setScene(next){this.scenes.push(next);},setState(state){this.states.push(state);},fit(){this.fitted=true;},resize(){},setView(view){this.view=view;},pick:()=>v.nextPick,destroy(){this.destroyed=true;}};sceneViews.push(v);return v;};
const context={createStyle,themeFromCss,STYLE_PRESETS,openSceneView:fakeSceneView,bindSceneNavigation:(host,view,handlers)=>{sceneNavigation=handlers;return()=>{sceneNavigation=null;};},GeometryReports,bindNavigation,routeDetails,routeConflictsOf,evaluateSnapshot,withAggregatedWeights,Selection,describeSelection,containmentRows,settingsOf,rootSettingsOf,renderContainmentTree,settingsElementOf,layoutFieldsElementOf,loadEngine:async()=>engine,sceneOf,renderSvg,hoverPath,foldedPath,markHoverPath:(host,scene,path)=>{const mark={host,scene,path,cleared:false};hoverMarks.push(mark);return()=>{mark.cleared=true;};},document:{addEventListener:(type,fn)=>{(listeners[type]??=[]).push(fn);},getElementById:get,createElement:()=>new Element(),createElementNS:()=>new Element(),activeElement:null,createTextNode:text=>{const e=new Element();e.textContent=text;return e;}},Worker,createEngineWorker:()=>new Worker(),refinementFits,createLayoutSession,httpRun,createViewController,describeDetails,console,AbortController,Blob,URL,queueMicrotask,performance,
 setTimeout:fn=>{timers.set(++tid,fn);return tid;},clearTimeout:id=>timers.delete(id),
 fetch:async(url,options)=>{
   if(url.includes('snapshot.json')){latest=structuredClone(initial);return {ok:true,json:async()=>structuredClone(initial)};}
   if(url.includes('graph.json'))return {ok:true,json:async()=>structuredClone(graph)};
   if(url==='/api/session'){
     // The backend's session API on the WASM engine: the sessions the page opens (the scope session of backend mode).
     const body=JSON.parse(options.body);
     if(body.session==='open'){const key=++sessionKey;backendSessions.set(key,engine.openSession());return {ok:true,json:async()=>({ok:true,session:key})};}
     const open=backendSessions.get(body.session);
     if(body.close){closedSessions++;open?.close?.();backendSessions.delete(body.session);return {ok:true,json:async()=>({ok:true})};}
     sessionOps.push(body.request.op);
     return {ok:true,json:async()=>open.run(body.request)};
   }
   if(url==='/api/store'){
     // The backend's store sidecar (`server.py --store`): the reference adapter over SQLite, as `sidecar.mjs` serves it. Off: 404, as a backend without the flag.
     if(!storeServing)return {ok:false,status:404,json:async()=>({ok:false,error:'No store'})};
     const body=JSON.parse(options.body);storeCalls.push(body.op);
     const answer=body.op==='info'?{ok:true,revision:store.revision(),nodes:graph.nodes.length,edges:graph.edges.length,resolvedEdges:graph.edges.filter(e=>e.target).length}:storeAdapter.answer(body.demands,{revision:body.revision});
     return {ok:answer.ok,status:answer.ok?200:400,json:async()=>answer};
   }
   if(url==='/api/op'){const request=JSON.parse(options.body);backendOps.push(request.op);if(request.op==='refine')backendCalls++;const result=engine(request);if(result.ok&&result.snapshot)latest=result.snapshot;return {ok:result.ok,json:async()=>result};}
   if(url==='./generated/examples/index.json')return {ok:true,json:async()=>structuredClone(exampleIndex)};
   if(url==='./generated/arqlet.wasm')return {ok:true,arrayBuffer:async()=>readFileSync(new URL('./generated/arqlet.wasm',import.meta.url))};
   if(url.startsWith('./generated/examples/'))return {ok:true,json:async()=>JSON.parse(readFileSync(new URL(url.slice(2),import.meta.url),'utf8'))};
   throw Error(`Unexpected fetch ${url}`);
 }};
const code=readFileSync(new URL('./app.js',import.meta.url),'utf8').replace(/^import .*\n/gm,'');
runInNewContext(code,context);
const settle=async()=>{for(let i=0;i<300;i++)await Promise.resolve();};
const flush=async()=>{for(const [id,fn] of [...timers]){timers.delete(id);await fn();}await settle();};
// Like flush, without running the scheduled refinements: only for checks that read options, not a refined layout.
const quiet=async()=>{timers.clear();await settle();};
await settle();assert.equal(timers.size,1,'initial checked auto must schedule refinement');
for(const [id,fn] of [...timers]){timers.delete(id);await fn();}await settle();assert.equal(backendCalls,1);
const container=initial.graph.nodes.find(n=>initial.graph.nodes.some(c=>c.parentId===n.id));
assert.ok(container,'fixture must contain container');
let last=latest;
const toggleOp=(id)=>{const reply=engine({op:'toggle',snapshot:last,nodeId:id,expectedRevision:last.revision,expectedLayoutVersion:last.layoutVersion??0});assert.equal(reply.ok,true,JSON.stringify(reply));last=reply.snapshot;return reply;};
toggleOp(container.id);assert.ok(last.collapsedIds.includes(container.id));assert.ok(last.graph.nodes.length<initial.graph.nodes.length);
toggleOp(container.id);assert.equal(last.graph.nodes.length,initial.graph.nodes.length);
// The layout settings the containment tree sends: the engine applies each one and answers with the snapshot.
const setting=(op,field,nodeId,value)=>{const reply=engine({op,snapshot:last,nodeId,[field]:value,expectedRevision:last.revision,expectedLayoutVersion:last.layoutVersion??0});if(reply.ok)last=reply.snapshot;return reply;};
assert.ok(setting('direction','direction',null,'tb').ok);
assert.equal(last.sourceGraph.defaultDirection,'tb');assert.equal(last.geometryIssues.length,0);
assert.ok(setting('direction','direction',container.id,'lr').ok);assert.equal(last.sourceGraph.containerDirections[container.id],'lr');
assert.ok(setting('direction','direction',container.id,null).ok);assert.equal(last.sourceGraph.containerDirections[container.id],undefined);
// Allowed set: the list reaches the contract and is honoured by the layout.
assert.ok(setting('direction','direction',container.id,['tb','bt']).ok);
assert.deepEqual(last.sourceGraph.containerDirections[container.id],['tb','bt'],'the allowed set reaches the contract');
assert.ok(setting('direction','direction',container.id,'auto').ok);assert.equal(last.sourceGraph.containerDirections[container.id],'auto','free reaches the contract');
// Tree over a container with parallel links is refused with its reason; the previous constraint stays in place.
const refused=setting('strategy','strategy',container.id,'tree');
assert.equal(refused.ok,false);assert.match(refused.error,/refuses/,'a tree over a container with parallel links is refused with its reason');
assert.equal(last.sourceGraph.containerStrategies?.[container.id],undefined,'the refused strategy is not stored');
assert.equal(last.sourceGraph.containerDirections[container.id],'auto','the direction stays unchanged');
assert.ok(setting('direction','direction',null,'auto').ok);assert.equal(last.sourceGraph.defaultDirection,'auto');
// Routing: the view takes a declared style, a container takes its own, and clearing a container entry inherits again.
assert.ok(setting('routing','routing',null,'orthogonal').ok);assert.equal(last.sourceGraph.defaultRouting,'orthogonal','an explicit root orthogonal is kept');
assert.ok(setting('routing','routing',container.id,'orthogonal').ok);assert.equal(last.sourceGraph.containerRouting?.[container.id],'orthogonal','the container takes its own style');
assert.ok(setting('routing','routing',container.id,null).ok);assert.equal(last.sourceGraph.containerRouting?.[container.id],undefined,'clearing a container entry inherits again');

// Structured optimization: a click sends the view through /api/op; an applied result advances the layout version by one
// and keeps the graph revision; the report names the approach.
const layoutBefore=latest.layoutVersion??0,revisionBefore=latest.revision,opsBefore=backendOps.length;
get('structured').click();await settle();
assert.ok(backendOps.slice(opsBefore).includes('structuredRefine'),'structured optimization goes through /api/op in backend mode');
assert.equal(latest.layoutVersion,layoutBefore+1,'an applied result advances the layout version');
assert.equal(latest.revision,revisionBefore,'the graph revision stays');
assert.match(get('structure-summary').textContent,/Chosen:/);
await autoSinglePass('split');
await hoverFlow('split');
console.log('Split mode passed: initial auto, collapse/expand, LR/TB/hybrid and inherited override with real WASM.');

// Undo and redo run through the view controller (@arqlet/engine-client): a remembered toggle, undone and redone by the
// buttons; the engine restores the decisions.
{
 const box=runInNewContext("snapshot.graph.nodes.find(n=>snapshot.graph.nodes.some(c=>c.parentId===n.id)).id",context);
 const closed=()=>runInNewContext(`snapshot.collapsedIds.includes(${JSON.stringify(box)})`,context);
 const was=closed();
 const r=await runInNewContext(`edit({op:'toggle',nodeId:${JSON.stringify(box)}},{busy:'Toggling …',remember:'Toggle'})`,context);await settle();
 assert.equal(r.ok,true,JSON.stringify(r));assert.equal(closed(),!was,'the toggle applies');
 assert.equal(get('undo').disabled,false,'the toggle is remembered');
 await get('undo').onclick();await settle();
 assert.equal(closed(),was,'undo restores the container');
 assert.equal(get('redo').disabled,false);
 await get('redo').onclick();await settle();
 assert.equal(closed(),!was,'redo applies it again');
 await get('undo').onclick();await settle();
 assert.equal(closed(),was);
 console.log('Undo and redo passed: through the view controller.');
 // Details: a selected node shows the engine's facts (the box that shows it, the groups above it).
 const leaf=runInNewContext(`snapshot.graph.nodes.find(n=>n.parentId===${JSON.stringify(box)}&&!snapshot.graph.nodes.some(c=>c.parentId===n.id))?.id`,context);
 if(leaf){
  await runInNewContext(`viewController.select({nodeId:${JSON.stringify(leaf)}})`,context);await settle();
  assert.match(get('details').textContent,new RegExp(`^Engine: .*in .*${box.replace(/[.*+?^${}()|[\]\\]/g,'\\$&')}`),get('details').textContent);
  await runInNewContext('viewController.select(null)',context);
  assert.equal(get('details').textContent,'');
  console.log('Details passed: the engine names the groups above a selected node.');
 }
 // Search and focus: the engine finds a node inside a collapsed group; a click on the match opens it and selects it.
 if(leaf){
  const label=runInNewContext(`snapshot.graph.nodes.find(n=>n.id===${JSON.stringify(leaf)}).label`,context);
  if(!closed()){const r0=await runInNewContext(`edit({op:'toggle',nodeId:${JSON.stringify(box)}},{busy:'Closing …',remember:'Close'})`,context);await settle();assert.equal(r0.ok,true,JSON.stringify(r0));}
  assert.equal(closed(),true);
  get('search-query').value=label;await get('search').onclick();await settle();
  const results=get('search-results');
  const match=results.children.find(b=>b.textContent.startsWith(label));
  assert.ok(match,`the hidden node is found: ${results.textContent}`);
  await match.onclick();await settle();
  assert.equal(runInNewContext(`snapshot.graph.nodes.some(n=>n.id===${JSON.stringify(leaf)})`,context),true,'focus opens the group');
  assert.equal(runInNewContext('selected',context),leaf,'and selects the node');
  assert.equal(runInNewContext('viewController.getState().backLabel',context),`Show ${leaf}`);
  // A bookmark of this view, opened after undoing the focus, brings it back.
  const {bookmark}=await runInNewContext('viewController.bookmark()',context);
  await get('undo').onclick();await settle();
  assert.equal(runInNewContext(`snapshot.graph.nodes.some(n=>n.id===${JSON.stringify(leaf)})`,context),false);
  const opened=await runInNewContext(`edit({op:'restore'},{via:()=>viewController.openBookmark(${JSON.stringify(bookmark)})})`,context);await settle();
  assert.equal(opened.ok,true,JSON.stringify(opened));
  assert.equal(runInNewContext(`snapshot.graph.nodes.some(n=>n.id===${JSON.stringify(leaf)})`,context),true,'the bookmark restores the view');
  // The compact form, as the view link keeps it: short text, opened by the controller as it is.
  const compact=await runInNewContext('viewController.compactBookmark()',context);
  assert.match(compact.text??'',/^b1\.[A-Za-z0-9_-]+$/,JSON.stringify(compact));
  await get('undo').onclick();await settle();
  assert.equal(runInNewContext(`snapshot.graph.nodes.some(n=>n.id===${JSON.stringify(leaf)})`,context),false);
  const linked=await runInNewContext(`edit({op:'restore'},{via:()=>viewController.openBookmark(${JSON.stringify(compact.text)})})`,context);await settle();
  assert.equal(linked.ok,true,JSON.stringify(linked));
  assert.equal(runInNewContext(`snapshot.graph.nodes.some(n=>n.id===${JSON.stringify(leaf)})`,context),true,'the compact bookmark restores the view');
  console.log('Search, focus and bookmarks passed: a hidden node found, focused, and a kept view opened again.');
  // Query (provisional, the engine's `query`): a node found by id lists its row, "Select all" selects the box that shows
  // it, and a click on the row focuses it.
  get('query-text').value=`MATCH (n) WHERE n.id = ${JSON.stringify(leaf).replace(/"/g,"'")} RETURN n.label, n`;
  await get('query-run').onclick();await settle();
  const answer=get('query-results');
  assert.match(answer.children[0]?.textContent??'',/^1 row: n\.label · n/,answer.children.map(c=>c.textContent).join(' | '));
  const selectAll=answer.children.find(b=>b.textContent.startsWith('Select all'));
  assert.ok(selectAll,`the answer offers to select its boxes: ${answer.children.map(c=>c.textContent).join(' | ')}`);
  await selectAll.onclick();
  const row=answer.children.find(b=>b.textContent.startsWith(label));
  assert.ok(row&&!row.disabled,`the row names the node: ${answer.children.map(c=>c.textContent).join(' | ')}`);
  await row.onclick();await settle();
  assert.equal(runInNewContext('selected',context),leaf,'a click on the row focuses the node');
  // A map in a row is shown by its entries, with the node's label, and the row still focuses the node it holds.
  get('query-text').value=`MATCH (n) WHERE n.id = ${JSON.stringify(leaf).replace(/"/g,"'")} RETURN {who: n, all: [n]} AS m`;
  await get('query-run').onclick();await settle();
  const mapped=get('query-results').children.find(b=>b.textContent.startsWith('{'));
  assert.ok(mapped&&!mapped.disabled,`the map row: ${get('query-results').children.map(c=>c.textContent).join(' | ')}`);
  assert.equal(mapped.textContent,`{all: [${label}], who: ${label}}`);
  get('query-text').value='MATCH (n RETURN n';await get('query-run').onclick();await settle();
  assert.match(get('query-results').textContent,/^Not run: query syntax/,get('query-results').textContent);
  console.log('Query passed: a node found by id, its box selected and focused; a syntax error reported.');
  // Keyboard navigation: from the focused node Shift+Up goes to its container, Shift+Down back to a child.
  const keys=listeners.keydown??[];
  const press=async(key,shiftKey=false)=>{for(const l of keys)await l({key,shiftKey,target:{tagName:'DIV'},preventDefault(){}});await settle();};
  if(keys.length){
   await press('ArrowUp',true);
   assert.equal(runInNewContext('selected',context),box,'Shift+Up selects the container');
   await press('ArrowDown',true);
   assert.equal(runInNewContext(`snapshot.graph.nodes.find(n=>n.id===selected)?.parentId`,context),box,'Shift+Down a child of it');
   console.log('Keyboard navigation passed: container and child by keys.');
   // A look inside: close the container, select it, and Space shows its contents without opening it.
   await press('ArrowUp',true);
   if(!closed()){const rc=await runInNewContext(`edit({op:'toggle',nodeId:${JSON.stringify(box)}},{busy:'Closing …',remember:'Close'})`,context);await settle();assert.equal(rc.ok,true);}
   runInNewContext(`selectNode(${JSON.stringify(box)})`,context);
   assert.equal(get('peek').hidden,false,'the button shows for a closed container');
   await press(' ');
   assert.equal(get('peek-panel').hidden,false,'the look is shown');
   assert.match(get('peek-info').textContent,/^Inside .*children/);
   assert.equal(closed(),true,'and the container stays closed');
   get('peek-close').onclick();
   assert.equal(get('peek-panel').hidden,true);
   console.log('Peek passed: a closed container shown without opening it.');
  }
 }
}

// Partial-graph scope (ADR 0043, provisional): open a scope around the selected node, expand it, and check the badge and the open
// ends. The page plays the host and answers the engine's demands with `referenceBlocks` from the graph it holds. In backend mode
// the scope lives in a backend session (`/api/session`); otherwise in the page's own engine.
const scopeFlow=async mode=>{
 const read=source=>runInNewContext(source,context);
 // Polls for the expected state instead of sleeping a fixed number of ticks.
 const until=async(what,test)=>{for(let i=0;i<400;i++){if(test())return;await new Promise(resolve=>setImmediate(resolve));}assert.fail(`${mode}: timed out waiting for ${what}: ${get('status').textContent}`);};
 const onScope=()=>read('snapshot.partial?1:0')===1;
 const anchor=read("(()=>{const edge=(snapshot.sourceGraph??snapshot.graph).edges.find(e=>e.target&&e.source!==e.target&&!e.parallel);return edge.source;})()");
 const sessionBefore=sessionOps.length,closedBefore=closedSessions,openBefore=backendSessions.size;
 assert.equal(onScope(),false,`${mode}: the whole graph is shown first`);
 read(`selectNode(${JSON.stringify(anchor)})`);
 await until('the scope control',()=>!get('scope-open').disabled);
 get('scope-hops').value='0';get('scope-open-ends').checked=true;
 get('scope-open').click();
 await until('the scope',onScope);await until('the scope to settle',()=>read('pending')===null);
 const members=read('snapshot.graph.nodes.length'),ends=read('snapshot.partial.boundary.length');
 assert.ok(members>0&&ends>0,`${mode}: the scope has a boundary`);
 assert.match(get('scope-badge').textContent,new RegExp(`^partial: ${ends} open ends?$`),`${mode}: the badge counts the open ends`);
 assert.ok(!get('scope-badge').hidden,`${mode}: the badge shows`);
 const drawn=read('sceneOf(sceneRun,snapshot).openEnds??[]');
 assert.equal(drawn.reduce((n,e)=>n+e.count,0),read('snapshot.partial.boundary.filter(b=>b.end!=="stub").length'),`${mode}: the scene's open ends stand for the boundary entries that have no stub`);
 // At the level "all" (the control's) the stubs are nodes of the scene, listed in `stubs`, each with the edges of its boundary entries.
 const stubIds=read('sceneOf(sceneRun,snapshot).stubs??[]');
 assert.deepEqual([...stubIds].sort(),read('snapshot.partial.stubs.map(s=>s.id)').sort(),`${mode}: the stubs are nodes of the scene`);
 // Expand the frontier (the boundary is not empty, asserted above), then at a clicked open end (what the viewer's `onOpenEnd` reports).
 assert.equal(get('scope-expand').disabled,false,`${mode}: the frontier can be expanded`);
 get('scope-expand').click();
 await until('the frontier expansion',()=>read('snapshot.partial.expansions?.length??0')===1&&read('pending')===null);
 const grown=read('snapshot.graph.nodes.length');
 assert.ok(grown>members,`${mode}: expanding the frontier adds nodes (${members} -> ${grown})`);
 assert.match(get('scope-badge').textContent,/^(partial: \d+ open ends?|complete)$/);
 // A stub can be an ancestor of the members with no boundary edge, so the stubs follow the record's stubs, not the boundary.
 assert.equal(read('sceneOf(sceneRun,snapshot).stubs?.length??0')>0,read('snapshot.partial.stubs.length')>0,`${mode}: the stubs follow the boundary`);
 const stub=read('sceneOf(sceneRun,snapshot).stubs??[]')[0];
 if(stub){
  const end={end:'stub',farEnds:[stub],farEndCount:1};
  await read(`expandScope(${JSON.stringify(end)})`);
  await until('the expansion at an open end',()=>read('snapshot.partial.expansions?.length??0')===2&&read('pending')===null);
  assert.ok(read('snapshot.graph.nodes.length')>grown,`${mode}: expanding at an open end adds nodes`);
 }
 if(mode==='backend')assert.ok(['openScope','expandScope'].every(op=>sessionOps.slice(sessionBefore).includes(op)),`${mode}: the scope runs in the backend session`);
 else assert.equal(sessionOps.length,sessionBefore,`${mode}: the scope stays in the browser`);
 // The whole graph again; the scope session is closed (it holds a backend slot).
 get('scope-close').click();await flush();
 assert.equal(onScope(),false,`${mode}: the whole graph is back`);
 assert.ok(get('scope-badge').hidden,`${mode}: no badge on the whole graph`);
 if(mode==='backend'){assert.ok(closedSessions>closedBefore,`${mode}: closing the scope closes its backend session`);assert.equal(backendSessions.size,openBefore,`${mode}: no scope session stays open`);};
 // A scope still being computed when the graph changes (a reload) is dropped, not adopted over the new graph.
 read(`selectNode(${JSON.stringify(anchor)})`);
 await until('the scope control',()=>!get('scope-open').disabled);
 get('scope-open').click();
 const reloaded=read('reset()');
 await reloaded;await flush();
 for(let i=0;i<20;i++)await new Promise(resolve=>setImmediate(resolve));
 assert.equal(onScope(),false,`${mode}: a scope answer that came after a reload is not adopted`);
 assert.ok(get('scope-badge').hidden,`${mode}: no badge after the reload`);
 assert.equal(read('scopeSession'),null,`${mode}: the reload closed the scope session`);
 if(mode==='backend')assert.equal(backendSessions.size,openBefore,`${mode}: the reload closes the scope session (no slot leaks)`);
 console.log(`Scope passed in ${mode} mode: ${members} members and ${ends} open ends opened, expanded to ${grown}, whole graph again, stale scope dropped.`);
};

// #837 (ADR 0042, provisional): a backend with a store sidecar serves the blocks of a scope in the split and the backend-only mode. The same scope,
// opened once with the store and once without it (the page answers from the whole graph), must have the same members, boundary and stubs; with the store
// the blocks come through `/api/store` and the engine's `referenceBlocks` is not asked.
const storeScopeFlow=async mode=>{
 const read=source=>runInNewContext(source,context);
 const until=async(what,test)=>{for(let i=0;i<400;i++){if(test())return;await new Promise(resolve=>setImmediate(resolve));}assert.fail(`${mode}: timed out waiting for ${what}`);};
 const anchor=read("(()=>{const edge=(snapshot.sourceGraph??snapshot.graph).edges.find(e=>e.target&&e.source!==e.target&&!e.parallel);return edge.source;})()");
 const open=async serving=>{
  storeServing=serving;storeCalls.length=0;const opsBefore=backendOps.length;
  read(`selectNode(${JSON.stringify(anchor)})`);await until('the scope control',()=>!get('scope-open').disabled);
  get('scope-hops').value='1';get('scope-open-ends').checked=true;get('scope-open').click();
  await until('the scope',()=>read('snapshot.partial?1:0')===1&&read('pending')===null);
  const seen=JSON.parse(read("JSON.stringify({nodes:snapshot.graph.nodes.map(n=>n.id).sort(),edges:snapshot.graph.edges.map(e=>e.id).sort(),boundary:snapshot.partial.boundary.map(b=>JSON.stringify(b)).sort(),stubs:snapshot.partial.stubs.map(s=>s.id).sort()})"));
  const status=get('status').textContent,calls=[...storeCalls],asked=backendOps.slice(opsBefore).includes('referenceBlocks');
  get('scope-close').click();await flush();
  return {seen,status,calls,asked};
 };
 const withStore=await open(true),without=await open(false);
 storeServing=false;
 assert.ok(withStore.calls.includes('info')&&withStore.calls.includes('blocks'),`${mode}: the page asked the store for its blocks`);
 assert.match(withStore.status,/from the store/,`${mode}: the status says where the blocks came from`);
 assert.equal(withStore.asked,false,`${mode}: the engine's referenceBlocks was not used with the store`);
 assert.deepEqual(without.calls,[],`${mode}: a backend without the store is not asked for blocks`);
 assert.doesNotMatch(without.status,/from the store/);
 assert.ok(withStore.seen.nodes.length>0&&withStore.seen.boundary.length>0,`${mode}: the scope has members and a boundary`);
 // The store holds the whole file; the page's graph is the engine's, which excludes unresolved edges and edges with no target. The store's scope may
 // therefore have open ends the page's does not know, and nothing else differs: every other entry is the same.
 const known=new Set(graph.edges.filter(e=>e.target&&graph.nodes.some(n=>n.id===e.target)).map(e=>e.id));
 const extra=withStore.seen.boundary.map(b=>JSON.parse(b)).filter(b=>!known.has(b.edge));
 assert.ok(extra.length>0&&extra.every(b=>b.end==='noTarget'||b.end==='unresolved'),`${mode}: the only extra boundary entries are open ends of edges the page's graph excludes`);
 assert.deepEqual({...withStore.seen,boundary:withStore.seen.boundary.filter(b=>known.has(JSON.parse(b).edge))},without.seen,`${mode}: the scope from the store is the scope from the whole graph`);
 console.log(`Store scope passed in ${mode} mode: ${withStore.seen.nodes.length} members, ${withStore.seen.boundary.length} boundary entries, the same from the store and from the graph.`);
};
await storeScopeFlow('split');

// Browser-only: import, edits and refinement stay in the WASM workers; the backend is never called.
const splitOps=backendOps.length,splitRefines=backendCalls;
get('mode').value='browser';get('mode').onchange();await flush();
assert.equal(latest.revision,0);assert.ok(latest.graph.nodes.length>0);
get('options-json').value='{"routingClearance": 14}';get('apply-options').click();await settle();
assert.equal(latest.options.routingClearance,14,'the browser lane applies the edit');
await flush();assert.equal(backendOps.length,splitOps,'browser mode must not contact the backend');
assert.equal(backendCalls,splitRefines);
// Structured optimization runs in the background WASM worker: the backend is not called, and the result is applied.
const layoutBeforeBrowser=latest.layoutVersion??0,opsBeforeBrowser=backendOps.length;
get('structured').click();await settle();
assert.equal(backendOps.length,opsBeforeBrowser,'browser-only structured optimization never calls the backend');
assert.equal(latest.layoutVersion,layoutBeforeBrowser+1,'the browser result is applied with the layout version advanced');
await autoSinglePass('browser');
await hoverFlow('browser');
console.log('Browser-only mode passed: graph imported in WASM, toggle and background refinement without backend.');
await scopeFlow('browser');

// A change while the structured optimization runs: both replies are held. The edit's reply is released first and its
// view is shown; then the older structured result is released and must not replace the diagram.
holdReplies=true;heldReplies.length=0;
get('structured').click();await settle();
get('options-json').value='{"routingClearance": 12}';get('apply-options').click();await settle();
holdReplies=false;
const structuredReply=heldReplies.shift(),editReply=heldReplies.shift();
editReply();await settle();
const statsAfterEdit=get('stats').textContent;
structuredReply();await settle();
assert.equal(get('stats').textContent,statsAfterEdit,'a structured result based on an older view does not replace the diagram');
assert.doesNotMatch(get('backend').textContent,/^Approach:/,'the stale result is not reported as applied');
console.log('Change during structured optimization passed: the stale result is discarded, the edit stays.');

// Backend-only: every operation, including refinement, is sent to /api/op.
get('mode').value='backend';get('mode').onchange();await flush();
const backendStart=backendOps.length;
get('options-json').value='{"routingClearance": 12}';get('apply-options').click();await settle();
assert.equal(latest.options.routingClearance,12,'the edit reaches the view through the backend lane');
await flush();
// The view controller also reads the scene and the remembered decisions (`scene`, `intent`); the changes are the edit,
// then the refinement.
assert.deepEqual(backendOps.slice(backendStart).filter(op=>op!=='scene'&&op!=='intent').slice(0,2),['configure','refine']);
assert.ok(backendOps.slice(backendStart).includes('refine'),'backend mode must send refinement to /api/op');
await autoSinglePass('backend');
await hoverFlow('backend');
console.log('Backend-only mode passed: edits and refinement run through /api/op.');
await scopeFlow('backend');
await storeScopeFlow('backend');
storeServing=true;await scopeFlow('backend');storeServing=false;

// Examples: any demo graph loads through the mode's import lane; the default graph stays native in split mode.
assert.ok(exampleIndex.some(e=>e.name==='state-tcp'),'state-tcp example must be offered');
get('example').value='state-tcp';get('example').onchange();await flush();
assert.equal(latest.graph.nodes.length,11);assert.equal(changeOps().at(-1),'import','backend mode imports examples at /api/op');
get('mode').value='split';get('mode').onchange();await flush();
const beforeSplitExample=backendOps.length;
get('example').value='state-tcp';get('example').onchange();await flush();
assert.equal(latest.graph.nodes.length,11);assert.equal(backendOps.length,beforeSplitExample,'split mode imports examples in the worker');
get('example').value='default';get('example').onchange();await flush();
assert.equal(latest.graph.nodes.length,initial.graph.nodes.length,'default example returns to the native snapshot');
// Level of detail "auto" (the default of the page): an import of more than 1000 nodes starts with every container collapsed;
// a smaller one does not, and an explicit choice wins.
if(exampleIndex.some(e=>e.name==='layerweave-code'&&e.nodes>1000)){
  get('initial-collapse').value='auto';
  get('example').value='org-chart';get('example').onchange();await quiet();
  assert.equal(latest.options?.levelOfDetail,undefined,'auto leaves a small import open');
  get('example').value='layerweave-code';get('example').onchange();await quiet();
  assert.equal(latest.options?.levelOfDetail?.depth,0,'auto collapses every container of a big import');
  get('initial-collapse').value='1';get('initial-collapse').onchange();await quiet();
  assert.equal(latest.options?.levelOfDetail?.depth,1,'an explicit depth wins over auto');
  get('initial-collapse').value='';get('example').value='default';get('example').onchange();await flush();
  console.log('Level of detail auto passed: all containers collapsed above 1000 nodes, an explicit depth wins.');
}
console.log(`Example selection passed: ${exampleIndex.length} demo graphs offered; import via the mode's lane.`);

// Live mode: an import animates from scratch. It keeps the stress placement (no forces, force-directed behaviour on), then
// switches the forces on, and settles call by call until the engine reports convergence; the converged drawing is valid,
// and the live mode schedules no refinement that would lay the drawing out anew.
if(exampleIndex.some(e=>e.name==='petri-net-shapes')){
  get('mode').value='split';get('mode').onchange();await flush();
  const refinesBefore=backendCalls;
  get('live').checked=true;
  get('example').value='petri-net-shapes';get('example').onchange();
  let rounds=0;
  for(;rounds<400&&!(latest?.editReport?.settle?.converged);rounds++)await flush();
  assert.equal(latest?.editReport?.settle?.converged,true,'the live settling converges');
  assert.equal(latest.options.forceDirected,true,'live mode turns force-directed behaviour on');
  assert.equal(latest.options.organicForces,undefined,'the forces are on again (the default, omitted)');
  assert.deepEqual(latest.geometryIssues,[],'the converged drawing is valid');
  assert.ok((latest.editReport.settle.round??0)>0,'it took several settle calls');
  assert.equal(backendCalls,refinesBefore,'no refinement in live mode');
  const settledIn=latest.editReport.settle.round+1;
  get('live').checked=false;
  get('example').value='default';get('example').onchange();await flush();
  console.log(`Live mode passed: the import animated from the stress and converged in ${settledIn} settle calls, no refinement.`);
}else console.log('Live mode skipped: the petri-net-shapes example is not built.');

// Memberships across the hierarchy (ADR 0022, first slice): the checkbox is disabled for a graph that declares none, and
// on the membership example it draws a hull per group of every dimension without moving the drawing.
get('mode').value='split';get('mode').onchange();await flush();
get('example').value='default';get('example').onchange();await flush();
assert.equal(get('membership-hulls').disabled,true,'a graph without memberships has nothing to show');
if(exampleIndex.some(e=>e.name==='memberships')){
  get('example').value='memberships';get('example').onchange();await flush();
  assert.equal(get('membership-hulls').disabled,false,'the example declares three dimensions');
  assert.equal(get('membership-hulls').checked,false,'the overlay is off by default');
  const plain=sceneOf(engine,latest);
  assert.equal((plain.membershipHulls??[]).length,0,'nothing is drawn until the option is set');
  const boxesBefore=JSON.stringify(plain.nodes.map(n=>n.bounds));
  const routesBefore=JSON.stringify(plain.routes.map(r=>r.points));

  get('membership-hulls').checked=true;get('membership-hulls').onchange();await flush();
  assert.deepEqual((latest.options.groupingPriority??[]).map(c=>c.by),['parent','zone','team','layer'],'the containment first, every dimension held softly after it');
  const drawn=sceneOf(engine,latest);
  // Every group of the three dimensions is drawn, whole or in pieces (ADR 0022 §3, M2b), and no piece swallows a node
  // that is not a member: the groups cut across the deployments, so several of them are split.
  const groupsOf=s=>[...new Set([...s.membershipHulls,...(s.membershipMarks??[])].map(h=>`${h.dimension}/${h.group}`))].sort();
  const coverOf=s=>{const m={};for(const h of s.membershipHulls)for(const b of h.boxes)(m[`${h.dimension}/${h.group}`]??=new Set()).add(b);for(const k of (s.membershipMarks??[]))(m[`${k.dimension}/${k.group}`]??=new Set()).add(k.node);return JSON.stringify(Object.keys(m).sort().map(k=>[k,[...m[k]].sort()]));};
  assert.equal(groupsOf(drawn).length,9,'three dimensions of three groups each');
  assert.ok(drawn.membershipHulls.every(h=>h.intruders.length===0),'no piece encloses a foreign node');
  assert.ok(drawn.membershipHulls.length>9,'groups across deployments are drawn in pieces');
  assert.equal(drawn.membershipReport.length,4,'one entry per criterion');
  assert.equal(drawn.membershipReport[0].mode,'owner');
  assert.ok(drawn.membershipReport.slice(1).every(r=>r.mode==='soft'&&r.applied&&r.drawn===3),'every dimension is applied and complete');
  assert.equal(JSON.stringify(drawn.nodes.map(n=>n.bounds)),boxesBefore,'a hull may not move a node');
  assert.equal(JSON.stringify(drawn.routes.map(r=>r.points)),routesBefore,'a hull is invisible to the router');
  // The default shape is the rectangle: four corners, axis-parallel edges.
  const axisParallel=h=>h.points.length===4&&h.points.every((p,i)=>{const q=h.points[(i+1)%4];return p.x===q.x||p.y===q.y;});
  assert.equal(get('membership-hull').value,'rectangle');
  assert.ok(drawn.membershipHulls.every(axisParallel),'rectangles by default');

  // The polygon: the same groups, nothing moved, and a polygon never reaches outside its group's rectangle.
  get('membership-hull').value='polygon';get('membership-hull').onchange();await flush();
  assert.equal(latest.options.membershipHull,'polygon');
  const polygons=sceneOf(engine,latest);
  assert.deepEqual(groupsOf(polygons),groupsOf(drawn),'the same groups');
  assert.equal(coverOf(polygons),coverOf(drawn),'each group drawn with the same boxes, whatever its pieces');
  assert.ok(polygons.membershipHulls.every(h=>h.intruders.length===0),'no polygon piece encloses a foreign node');
  assert.equal(JSON.stringify(polygons.nodes.map(n=>n.bounds)),boxesBefore,'the shape moves no node');
  assert.equal(JSON.stringify(polygons.routes.map(r=>r.points)),routesBefore,'the shape changes no route');
  get('membership-hull').value='rectangle';get('membership-hull').onchange();await flush();
  assert.equal(latest.options.membershipHull,undefined,'the default is omitted again');

  get('membership-hulls').checked=false;get('membership-hulls').onchange();await flush();
  assert.equal((sceneOf(engine,latest).membershipHulls??[]).length,0,'unticking removes them again');
  assert.equal(latest.options?.groupingPriority,undefined,'the parent hierarchy alone is the default, omitted');

  // M1: another structure first. The team becomes the containers; the containment comes second, drawn as hulls.
  assert.deepEqual([...get('grouping-first').children].map(c=>c.value),['parent','zone','team','layer']);
  get('grouping-first').value='team';get('grouping-first').onchange();await flush();
  assert.deepEqual(latest.options.groupingPriority.map(c=>c.by),['team','parent']);
  const byTeam=latest.graph.nodes;
  assert.equal(byTeam.find(n=>n.id==='gateway').parentId,'membership:team/platform','the gateway sits in its team');
  assert.ok(byTeam.some(n=>n.id==='membership:team/payments'));
  assert.ok(!byTeam.some(n=>n.id==='front'),'a deployment the teams emptied is not a box of this view');
  const teamScene=sceneOf(engine,latest);
  assert.deepEqual(teamScene.membershipReport.map(r=>[r.dimension,r.mode]),[['team','owner'],['parent','soft']]);
  assert.ok(teamScene.membershipHulls.length>0&&teamScene.membershipHulls.every(h=>h.dimension==='parent'),'the deployments as hulls');
  assert.equal(get('grouping-first').value,'team','the control shows the view it asked for');
  get('grouping-first').value='parent';get('grouping-first').onchange();await flush();
  assert.equal(latest.graph.nodes.find(n=>n.id==='gateway').parentId,'front','back to the containment');
  assert.equal(latest.options?.groupingPriority,undefined);

  // As lanes (ADR 0022 M4): the first structure as bands; the scene draws one band per group of the dimension shown.
  get('grouping-first').value='team';get('grouping-first').onchange();await flush();
  assert.equal(get('grouping-lanes').disabled,false);
  get('grouping-lanes').checked=true;get('grouping-lanes').onchange();await flush();
  assert.equal(latest.options.groupingPriority[0].as,'lanes');
  assert.ok(!latest.graph.nodes.some(n=>n.id.startsWith('membership:')),'a lane is no container');
  const banded=sceneOf(engine,latest);
  assert.ok(banded.membershipLanes?.length>1,'the bands are drawn');
  // Phases (M4b): a second dimension along the flow makes a grid with the lanes.
  assert.equal(get('grouping-phases').disabled,false);
  get('grouping-phases').value='zone';get('grouping-phases').onchange();await flush();
  assert.deepEqual(latest.options.groupingPriority.slice(0,2),[{by:'team',as:'lanes'},{by:'zone',as:'lanes'}]);
  const grid=sceneOf(engine,latest);
  assert.ok(grid.membershipLanes.some(l=>l.phase)&&grid.membershipLanes.some(l=>!l.phase),'lanes and phases are drawn');
  assert.equal(get('grouping-phases').value,'zone','the control shows the view it asked for');
  get('grouping-phases').value='';get('grouping-phases').onchange();await flush();
  get('grouping-lanes').checked=false;get('grouping-lanes').onchange();await flush();
  assert.equal(latest.options.groupingPriority[0].as,undefined);
  get('grouping-first').value='parent';get('grouping-first').onchange();await flush();
  assert.equal(get('grouping-lanes').disabled,true,'the containment is no lane');
  // Lanes inside every container (M4d): the same control behind the containment.
  get('grouping-phases').value='zone';get('grouping-phases').onchange();await flush();
  assert.deepEqual(latest.options.groupingPriority.slice(0,2),[{by:'parent'},{by:'zone',as:'lanes'}]);
  assert.ok(sceneOf(engine,latest).membershipLanes.some(l=>l.area),'bands inside the containers');
  get('grouping-phases').value='';get('grouping-phases').onchange();await flush();
  assert.equal(latest.options?.groupingPriority,undefined,'back to the default');

  // Hold groups together (ADR 0022 M3b): an option like any other, carried by the snapshot and shown again.
  get('membership-hold').checked=true;get('membership-hold').onchange();await flush();
  assert.equal(latest.options.holdMemberships,true);
  assert.equal(get('membership-hold').checked,true,'the control shows the option');
  get('membership-hold').checked=false;get('membership-hold').onchange();await flush();
  assert.equal(latest.options?.holdMemberships,undefined,'off is omitted');

  // Only some groups (ADR 0022 §2, consider; a multiple select): held softly they are the only hulls; first, the only
  // boxes of their dimension.
  const payments=JSON.stringify(['team','payments']);
  const pick=(...values)=>{for(const o of get('grouping-consider').children)o.selected=values.includes(o.value);get('grouping-consider').onchange();};
  const picked=()=>[...get('grouping-consider').children].filter(o=>o.selected).map(o=>o.value);
  assert.ok([...get('grouping-consider').children].some(c=>c.value===payments),'every group of every dimension is offered');
  pick(payments);await flush();
  assert.deepEqual(latest.options.groupingPriority,[{by:'parent'},{by:'team',consider:['payments']}],'the team joins softly, considering one group');
  const one=sceneOf(engine,latest);
  assert.deepEqual([...new Set([...one.membershipHulls,...(one.membershipMarks??[])].map(h=>h.group))],['payments'],'one group drawn');
  get('grouping-first').value='team';get('grouping-first').onchange();await flush();
  assert.deepEqual(latest.options.groupingPriority,[{by:'team',consider:['payments']},{by:'parent'}]);
  assert.equal(latest.graph.nodes.find(n=>n.id==='orders').parentId,'membership:team/payments','the considered group is a box');
  assert.equal(latest.graph.nodes.find(n=>n.id==='gateway').parentId,'front','a node of a group not considered stays where it was');
  assert.ok(!latest.graph.nodes.some(n=>n.id==='membership:team/platform'),'no box for a group not considered');
  assert.deepEqual(picked(),[payments],'the control shows the view it asked for');
  // Several groups of two dimensions: each dimension considers its own.
  const dims=latest.sourceGraph?.memberships?.dimensions??latest.graph.memberships.dimensions;
  const other=dims.find(d=>d.id!=='team'),second=JSON.stringify([other.id,other.groups[0].id]),platform=JSON.stringify(['team','platform']);
  pick(payments,platform,second);await flush();
  assert.deepEqual(latest.options.groupingPriority,[{by:'team',consider:['platform','payments']},{by:'parent'},{by:other.id,consider:[other.groups[0].id]}],'two groups of the team in their declared order, one of another dimension');
  assert.ok(latest.graph.nodes.some(n=>n.id==='membership:team/platform'),'both considered groups are boxes');
  assert.deepEqual(picked().sort(),[payments,platform,second].sort(),'all three stay selected');
  pick('');await flush();
  assert.deepEqual(picked(),[''],'All groups');
  get('grouping-first').value='parent';get('grouping-first').onchange();await flush();
  assert.equal(latest.options?.groupingPriority,undefined,'back to the default');
  get('example').value='default';get('example').onchange();await flush();
  console.log(`Membership hulls passed: 9 groups over 3 dimensions in ${drawn.membershipHulls.length} clean pieces (rectangle) and ${polygons.membershipHulls.length} (polygon), boxes and routes unchanged.`);
}else console.log('Membership hulls skipped: the memberships example is not built.');

// Options: a config set (through the options JSON) and bundling go through `configure`; the page reflects them from the snapshot.
get('mode').value='split';get('mode').onchange();await flush();
// Config sets: applying one names the snapshot with its configId; a custom change clears the name. (The page has no preset
// selector since #394; the direction step of a preset is not part of this path.)
get('options-json').value=JSON.stringify({configSet:lesbarConfigSet});get('apply-options').click();await flush();
assert.equal(latest.options.configId,'lesbar@1');assert.equal(get('refine').disabled,false);
get('bundle').value='complete';get('bundle').onchange();await flush();
assert.equal(latest.options.bundling,'complete');assert.equal(latest.options.configId,undefined,'a custom change is not a config set');
get('options-json').value=JSON.stringify({configSet:lesbarConfigSet});get('apply-options').click();await flush();
assert.equal(latest.options.configId,'lesbar@1');
console.log('Config sets passed: a configSet applies through the options JSON; custom changes clear its name.');

// Detail settings mirror the profile. These checks read the options, the source and the form, not a refined layout,
// so their scheduled refinements are dropped rather than run: a profile refinement takes about 50 s on the demo view.
// The refinement itself is covered by the sections above and below.
// One detail change makes the profile custom and leaves every other value alone.
assert.equal(get('routing-engine').value,'channel','the lesbar profile shows its routing engine');
assert.equal(get('free-placement').checked,true,'the lesbar profile uses free placement');
assert.equal(Number(get('track-spacing').value),6,'the profile value is shown in the detail field');
get('routing-clearance').value='24';get('routing-clearance').onchange();await quiet();
assert.equal(latest.options.routingClearance,24);
assert.equal(latest.options.configId,undefined,'a detail change makes the profile custom');
assert.equal(get('routing-engine').value,'channel','the other details stay as they were');
assert.equal(get('free-placement').checked,true,'the other details stay as they were');
assert.equal(Number(get('track-spacing').value),6,'the other details stay as they were');
// An unchanged value sends nothing, so it does not clear the profile.
get('options-json').value=JSON.stringify({configSet:lesbarConfigSet});get('apply-options').click();await quiet();
const before=latest.revision;
get('routing-clearance').value='0';get('routing-clearance').onchange();await quiet();
assert.equal(latest.options.configId,'lesbar@1','an unchanged value keeps the profile');
assert.equal(latest.revision,before,'an unchanged value creates no revision');
assert.ok(get('layout-stats').children.length>=10,'the layout statistics table is filled from the engine metrics');
// Pins: pinning the selected leaf stores its position and makes the profile custom; unpinning removes it.
const leafId=initial.graph.nodes.find(n=>!initial.graph.nodes.some(c=>c.parentId===n.id)).id;
runInNewContext(`selected=${JSON.stringify(leafId)}`,context);runInNewContext('draw()',context);
get('pin-node').click();await quiet();
assert.ok(latest.options.pins[leafId],'the pin is stored in the snapshot options');
get('unpin-node').click();await quiet();
assert.equal(latest.options.pins?.[leafId],undefined,'unpinning removes the pin');
// Canvas controls: a container's pin control fixes its position in its parent's frame, and pressing it again releases
// it; its toggle control collapses it through the engine.
{
  const pinControl=()=>get('graph').children.find(e=>e['data-pin-id']===container.id);
  const press=()=>pinControl().onclick({stopPropagation(){}});
  assert.ok(pinControl(),'a container has a pin control on the canvas');
  press();await quiet();
  assert.deepEqual(latest.options.pins[container.id],{x:latest.boxes[container.id].x,y:latest.boxes[container.id].y},'the container is pinned where it is');
  assert.equal(pinControl().class,'lw-control lw-pin lw-pinned','the control shows the pin');
  press();await quiet();
  assert.equal(latest.options.pins?.[container.id],undefined,'a second press unpins the container');
  const toggle=get('graph').children.find(e=>e['data-toggle-id']===container.id);
  toggle.onclick({stopPropagation(){}});await quiet();
  assert.ok(latest.collapsedIds.includes(container.id),'the toggle control collapses the container');
  const expand=get('graph').children.find(e=>e.children?.some?.(c=>c['data-toggle-id']===container.id))?.children.find(c=>c['data-toggle-id']===container.id);
  assert.ok(expand,'the collapsed container has an expand control');
  expand.onclick({stopPropagation(){}});await quiet();
  assert.ok(!latest.collapsedIds.includes(container.id),'the expand control opens it again');
}
// Whole-view layout form: auto, an allowed set (sent once two are ticked), and clearing the routing declaration.
{
  // The view's settings sit under the View row of the containment tree: the panel after that row holds the layout section.
  const form=()=>{const list=get('containment-tree').children[0];const detail=list.children.find(li=>li.role==='none');return detail.children[0].children.find(c=>c.children?.some?.(x=>x.textContent==='direction '));};
  // Select the View row: its settings are the whole view's (a selected node or container would show its own).
  get('containment-tree').children[0].children.find(li=>li.dataset?.id==='__view__').onclick();
  const field=name=>{const items=form().children;const at=items.findIndex(e=>e.textContent===`${name} `);return {select:items[at].children[0],allowed:items[at+2]};};
  let f=field('direction');f.select.value='auto';f.select.onchange();await quiet();
  assert.equal(latest.sourceGraph.defaultDirection,'auto','auto reaches the view direction');
  f=field('direction');f.select.value='allowed';f.select.onchange();await quiet();
  assert.equal(latest.sourceGraph.defaultDirection,'auto','choosing an allowed set sends nothing until two are ticked');
  const ticks=f.allowed.children.filter(e=>e.className==='tick').map(t=>t.children[0]);
  ticks[0].checked=true;ticks[0].onchange();await quiet();
  assert.equal(latest.sourceGraph.defaultDirection,'auto','one tick is not sent');
  ticks[2].checked=true;ticks[2].onchange();await quiet();
  assert.deepEqual(latest.sourceGraph.defaultDirection,['lr','tb'],'two ticks send the allowed set');
  assert.equal(field('direction').select.value,'allowed','the form shows the accepted allowed set');
  f=field('strategy');f.select.value='auto';f.select.onchange();await quiet();
  assert.equal(latest.sourceGraph.defaultStrategy,'auto','auto reaches the view strategy');
  f=field('routing');f.select.value='auto';f.select.onchange();await quiet();
  assert.equal(latest.sourceGraph.defaultRouting,'auto','auto reaches the view routing');
  f=field('routing');f.select.value='default';f.select.onchange();await quiet();
  assert.equal(latest.sourceGraph.defaultRouting,undefined,'"not declared" clears the view routing');
  f=field('direction');f.select.value='lr';f.select.onchange();await quiet();
  f=field('strategy');f.select.value='none';f.select.onchange();await quiet();
  assert.equal(latest.sourceGraph.defaultDirection,'lr');
}
// Placement flags and optional numbers reach the engine; an empty number clears the option.
{
  get('component-packing').checked=true;get('component-packing').onchange();await quiet();
  assert.equal(latest.options.componentPacking,true,'component packing reaches the engine');
  get('vpsc-overlap-removal').checked=true;get('vpsc-overlap-removal').onchange();await quiet();
  assert.equal(latest.options.vpscOverlapRemoval,true,'constraint-based overlap removal reaches the engine');
  get('vpsc-overlap-removal').checked=false;get('vpsc-overlap-removal').onchange();await quiet();
  get('directed-repair').checked=true;get('directed-repair').onchange();await quiet();
  assert.equal(latest.options.directedRepair,true,'directed organic repair reaches the engine');
  get('directed-repair').checked=false;get('directed-repair').onchange();await quiet();
  get('node-edge-repulsion').checked=true;get('node-edge-repulsion').onchange();await quiet();
  assert.equal(latest.options.nodeEdgeRepulsion,true,'node-edge repulsion reaches the engine');
  get('node-edge-repulsion').checked=false;get('node-edge-repulsion').onchange();await quiet();
  get('sparse-stress').checked=true;get('sparse-stress').onchange();await quiet();
  assert.equal(latest.options.sparseStress,true,'sparse organic stress reaches the engine');
  get('sparse-stress').checked=false;get('sparse-stress').onchange();await quiet();
  get('scalable-stress').checked=true;get('scalable-stress').onchange();await quiet();
  assert.equal(latest.options.scalableStress,true,'scalable organic placement reaches the engine');
  get('scalable-stress').checked=false;get('scalable-stress').onchange();await quiet();
  get('organic-iterations').value='500';get('organic-iterations').onchange();await quiet();
  assert.equal(latest.options.organicIterations,500);
  get('organic-iterations').value='';get('organic-iterations').onchange();await quiet();
  assert.equal(latest.options.organicIterations,undefined,'an empty field clears the option');
  get('component-packing').checked=false;get('component-packing').onchange();await quiet();
}
// Objectives: a tick appends an objective; an arrow moves an active one.
get('obj-endToEnd').checked=true;get('obj-endToEnd').onchange();await quiet();
assert.equal(latest.options.objectives.at(-1),'endToEnd','a ticked objective is appended');
get('up-endToEnd').onclick();await quiet();
assert.equal(latest.options.objectives.at(-2),'endToEnd','the arrow moves it one place up');
console.log('Detail settings passed: they mirror the profile; one change switches to custom and keeps the rest.');

// A reset may reuse numeric revisions. Old edits must not replace the new view
// or release a newer edit's pending lock.
get('auto').checked=false;get('mode').value='split';await get('reset').onclick();await settle();
holdReplies=true;
runInNewContext("selected=snapshot.graph.nodes.find(n=>!snapshot.graph.nodes.some(c=>c.parentId===n.id)).id",context);
get('add').onclick();await settle();
await get('reset').onclick();await settle();
const resetRevision=runInNewContext('snapshot.revision',context);
runInNewContext("selected=snapshot.graph.nodes.find(n=>!snapshot.graph.nodes.some(c=>c.parentId===n.id)).id",context);
get('add').onclick();await settle();
assert.equal(heldReplies.length,2);
heldReplies.shift()();await settle();
assert.equal(runInNewContext('snapshot.revision',context),resetRevision);
assert.ok(runInNewContext('pending',context),'old response must not release current edit');
heldReplies.shift()();await settle();holdReplies=false;
assert.equal(runInNewContext('snapshot.revision',context),resetRevision+1);
console.log('Reset race passed: stale edits discarded and newer pending edit retained.');

get('bundle').value='complete';get('bundle').onchange();await settle();
// Visible routes only: the transparent hit lines carry the class route-hit.
const rendered=get('graph').children.filter(e=>e.points!==undefined&&e.class!=='route-hit').length;
assert.equal(rendered,runInNewContext('snapshot.routes.filter(r=>!r.bundle_of).length',context));
get('edge-labels').checked=true;get('edge-labels').onchange();await settle();
assert.ok(runInNewContext('Object.keys(snapshot.options.edgeLabels).length>0',context));
console.log('Renderer bundle count and label configuration passed.');

const beforePorts=runInNewContext('JSON.stringify(snapshot.routes)',context);
get('show-ports').checked=false;get('show-ports').onchange();await settle();
assert.equal(runInNewContext('snapshot.options.appearance.showPorts',context),false);
assert.equal(runInNewContext('JSON.stringify(snapshot.routes)',context),beforePorts);
assert.equal(get('graph').children.filter(e=>e.cx!==undefined).length,0);
console.log('Port visibility changes appearance without moving routes.');

// Route selection: a click on a route's hit line names it in the details line; a second click clears it.
{
  const hit=get('graph').children.find(e=>e.class==='route-hit');
  assert.ok(hit,'routes have hit lines');
  hit.onclick();await settle();
  assert.match(get('route-info').textContent,/→/,'the details line names source and target');
  assert.ok(get('graph').children.some(e=>e.points!==undefined&&e.class!=='route-hit'&&e['stroke-opacity']===1),'the selected route is drawn fully opaque');
  hit.onclick();await settle();
  assert.match(get('route-info').textContent,/to highlight it/,'a second click clears the selection');
  console.log('Route selection passed: click names the route, a second click clears it.');
}

// Deselecting: a click on the empty background and Escape clear every selection (node, several nodes, route) and the dimming
// that goes with it; a click on a route, a node or a button does not reach the background handler.
{
  const state=()=>JSON.parse(runInNewContext('JSON.stringify({selected,selectedRoute,nodes:selection.nodes.length,route:selection.route??null})',context));
  const dimmed=()=>get('graph').children.filter(e=>e.points!==undefined&&e.class!=='route-hit'&&e['stroke-opacity']===0.2).length;
  const leaves=runInNewContext('snapshot.graph.nodes.filter(n=>!snapshot.graph.nodes.some(c=>c.parentId===n.id)).map(n=>n.id)',context);
  const background=()=>get('graph').onclick({target:get('graph')});
  const escape=()=>listeners.keydown.forEach(h=>h({key:'Escape',target:{tagName:'DIV'},preventDefault(){}}));
  for(const how of ['click','Escape']){
    const clear=how==='click'?background:escape;
    runInNewContext(`selectNode(${JSON.stringify(leaves[0])})`,context);await settle();
    assert.equal(state().selected,leaves[0],'a node is selected');
    clear();await settle();
    assert.deepEqual(state(),{selected:null,selectedRoute:null,nodes:0,route:null},`${how} clears a single selection`);
    runInNewContext(`selectNode(${JSON.stringify(leaves[0])});selectNode(${JSON.stringify(leaves[1])},true)`,context);await settle();
    assert.equal(state().nodes,2,'two nodes are selected');
    clear();await settle();
    assert.deepEqual(state(),{selected:null,selectedRoute:null,nodes:0,route:null},`${how} clears a multi-selection`);
    get('graph').children.find(e=>e.class==='route-hit').onclick();await settle();
    assert.ok(state().selectedRoute&&dimmed()>0,'a selected route dims the others');
    clear();await settle();
    assert.deepEqual(state(),{selected:null,selectedRoute:null,nodes:0,route:null},`${how} clears the route`);
    assert.equal(dimmed(),0,`${how} leaves nothing dimmed`);
    assert.match(get('route-info').textContent,/to highlight it/,`${how} resets the details line`);
    assert.equal(get('add').disabled,true,`${how} leaves no node to add to`);
  }
  // A click that is not on the background (an element inside the drawing) must not clear.
  runInNewContext(`selectNode(${JSON.stringify(leaves[0])})`,context);await settle();
  get('graph').onclick({target:get('graph').children[0]??{}});await settle();
  assert.equal(state().selected,leaves[0],'a click on an element of the drawing keeps the selection');
  background();await settle();
  console.log('Deselect passed: background click and Escape clear node, multi and route selections and the dimming.');
}

// A conflict partner is a button in the details line; clicking a route partner selects that route.
{
  let clicked=null;
  for(const hit of get('graph').children.filter(e=>e.class==='route-hit')){
    hit.onclick();await settle();
    // A route partner (not a node partner): its id is a route id of the snapshot.
    const routeIds=new Set(runInNewContext('snapshot.routes.map(r=>r.id)',context));
    const partner=get('route-info').children.find(e=>e.onclick&&routeIds.has(e.textContent.replace(/,\s*$/,'')));
    if(partner){partner.onclick();await settle();clicked=partner.textContent;break;}
    hit.onclick();await settle();
  }
  if(clicked!==null){
    const partnerId=clicked.replace(/,\s*$/,'');
    assert.ok(get('route-info').textContent.startsWith('Edge '+partnerId),'the partner route is now selected');
    console.log('Conflict partner passed: clicking a partner selects that route.');
  }else console.log('Conflict partner skipped: the default view has no route with a conflict partner.');
}

// Port placement is an option: optimized moves ports, routes follow, and the selector reflects the snapshot.
{
  get('port-placement').value='optimized';get('port-placement').onchange();await settle();
  assert.equal(runInNewContext('snapshot.options.portPlacement',context),'optimized');
  assert.equal(get('port-placement').value,'optimized');
  console.log('Port placement passed: the option reaches the engine and the selector follows the snapshot.');
}

// Large-view mode (ADR 0025, V4): the button switches the canvas to the scene view and back; selection from the far
// layer's picking and from the near layer's handlers reaches the page, and every redraw reaches the scene view.
{
  assert.equal(runInNewContext('farWanted({nodes:Array(1000),routes:Array(400)})',context),false,'small views stay in the plain view');
  assert.equal(runInNewContext('farWanted({nodes:Array(1000),routes:Array(500)})',context),true,'from 1500 elements the large-view mode is on by itself');
  get('far-view').click();await settle();
  const view=sceneViews.at(-1);
  assert.ok(view&&!view.destroyed,'the scene view is opened');
  assert.equal(get('graph').hidden,true);assert.equal(get('scene-view').hidden,false);
  assert.equal(get('far-view')['aria-pressed'],'true');
  assert.match(get('layer-info').textContent,/WebGL 2 · far/);
  const node=runInNewContext('snapshot.graph.nodes.find(n=>!snapshot.graph.nodes.some(c=>c.parentId===n.id)).id',context);
  view.nextPick={kind:'node',id:node};sceneNavigation.onClick(10,10);await settle();
  assert.equal(view.states.at(-1).selected,node,'a pick in the far layer selects the node');
  assert.ok(view.scenes.length>=2,'the redraw reaches the scene view');
  view.nextPick=null;sceneNavigation.onClick(10,10);await settle();
  assert.equal(view.states.at(-1).selected,null,'a click on the far background clears the selection');
  view.nextPick={kind:'node',id:node};sceneNavigation.onClick(10,10);await settle();
  const route=runInNewContext('sceneOf(sceneRun,snapshot).routes[0].id',context);
  view.options.svg.onSelectRoute(route);await settle();
  assert.equal(view.states.at(-1).selectedRoute,route,'a route chosen in the near layer is selected');
  get('fit').click();assert.ok(view.fitted,'Fit acts on the scene view');
  get('far-view').click();await settle();
  assert.ok(view.destroyed,'switching back closes the scene view');
  assert.equal(get('graph').hidden,false);assert.equal(get('scene-view').hidden,true);
  assert.ok(get('graph').children.length>0,'the plain view draws again');
  assert.equal(runInNewContext('farWanted({nodes:Array(1000),routes:Array(500)})',context),false,'the user\'s choice wins over the size');
  runInNewContext('farChoice=null',context);
  console.log('Large-view mode passed: the switch, selection from both layers, redraws and Fit reach the scene view.');
}

// Appearance: a style preset reaches the SVG view's routes, and the scene view gets the same style.
{
  const strokes=()=>get('graph').children.filter(e=>e.points!==undefined&&e['data-route-id']&&e.class!=='route-hit').map(e=>e.stroke);
  const before=strokes();
  // A route selected by an earlier check keeps the active colour; the others take the theme's route colour.
  const colours=list=>new Set(list);
  assert.ok(colours(before).has('#73bba7'),'default route colour');
  get('style-preset').value='light';get('style-preset').onchange();await settle();
  assert.ok(colours(strokes()).has('#4f8f7e')&&!colours(strokes()).has('#73bba7'),'the light theme recolours the routes');
  assert.ok(get('canvas').classList.contains('light'));
  get('far-view').click();await settle();
  const view=sceneViews.at(-1);
  assert.equal(view.states.at(-1).style.theme.route,'#4f8f7e','the scene view draws with the same style');
  get('far-view').click();await settle();
  get('style-preset').value='default';get('style-preset').onchange();await settle();
  assert.deepEqual(colours(strokes()),colours(before),'back to the default');
  runInNewContext('farChoice=null',context);
  console.log('Appearance passed: a style preset reaches the SVG view and the scene view.');
}
