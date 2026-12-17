import {createEngine} from './wasm-client.js';
// The host passes the WASM URL in the worker's query string (see createEngineWorker).
const wasmUrl=new URL(self.location.href).searchParams.get('wasm');
// The request being run. Publications are forwarded while its call is still executing; the final reply follows it.
let running=null;
// The browser's HTTP cache applies: an unchanged engine is not downloaded again for every worker, if the server sends
// validators or a cache lifetime for the module (docs/integration-guide.md). With the content type `application/wasm` the
// browser compiles while it downloads (and may cache the compiled code); otherwise the bytes are compiled from a buffer.
const started=performance.now();
const engine=fetch(wasmUrl).then(async r=>{
 if(!r.ok)throw Error(`Engine not available: ${wasmUrl}`);
 const streaming=typeof WebAssembly.compileStreaming==='function'&&(r.headers?.get('content-type')??'').split(';')[0].trim().toLowerCase()==='application/wasm';
 return {streaming,module:streaming?await WebAssembly.compileStreaming(r):await r.arrayBuffer()};
}).then(async({streaming,module})=>{
 const run=await createEngine(module,{onPublish:text=>{
  if(running===null) return;
  // emittedAt and bytes let the page split the latency into computation, transfer and display.
  self.postMessage({requestId:running,publication:JSON.parse(text).publication,emittedAt:Date.now(),bytes:text.length});
 }});
 // The engine's own start (download and compile), before any answer: a host tells it from the time of its first import.
 self.postMessage({ready:true,startMs:performance.now()-started,streaming});
 return run;
});
// Provisional (ADR 0019, step 3): sessions kept in this worker, by handle. `{requestId, session: 'open'}` answers
// `{session: id}`; `{requestId, session: id, request}` runs a request in it; `{requestId, session: id, close: true}` ends it.
const sessions=new Map();
let nextSession=0;
// Provisional (ADR 0033 step 2, #366): sources and their views kept in this worker, by handle (the module's own).
// `{requestId, source: 'open', graph}` answers the source's info with `source: id`; `{requestId, source: id, request}` writes
// to it; `{requestId, source: id, read: request}` reads the whole graph (`query`, `neighbourhood`, `details`, `find`, #402); `{requestId, source: id, openView: {limit, options}}` opens a view (`view: id` in the answer);
// `{requestId, view: id, request}` runs a request in it; `{requestId, view: id, close: true}` and
// `{requestId, source: id, close: true}` end them.
const sources=new Map(),views=new Map();
let nextSource=0,nextView=0;
self.onmessage=async({data})=>{
 try{
  const run=await engine;
  if(data.source!==undefined||data.view!==undefined){
   if(!run.openSource)throw Error('This engine has no sources');
   if(data.source==='open'){
    const source=run.openSource(data.graph,{...(data.id===undefined?{}:{id:data.id}),...(data.sharedStaging===false?{sharedStaging:false}:{}),...(data.lenses?{lenses:data.lenses}:{}),...(data.lensSet?{lensSet:data.lensSet}:{}),...(data.record?{record:data.record}:{})});const id=++nextSource;sources.set(id,source);
    // The lens views of a source opened from a `lensSet` (#430) get handles of this worker.
    const restored=source.views.map(view=>{const viewId=++nextView;views.set(viewId,view);return {...view.opened,view:viewId};});
    self.postMessage({requestId:data.requestId,...source.info,...(restored.length?{views:restored}:{}),ok:true,source:id});return;
   }
   if(data.view!==undefined){
    const view=views.get(data.view);
    if(!view)throw Error('Unknown view');
    if(data.close){view.close();views.delete(data.view);self.postMessage({requestId:data.requestId,ok:true});return;}
    running=data.requestId;const result=view.run(data.request);running=null;
    self.postMessage({requestId:data.requestId,...result});return;
   }
   const source=sources.get(data.source);
   if(!source)throw Error('Unknown source');
   if(data.close){source.close();sources.delete(data.source);for(const [id,v] of views)if(v.sourceId===source.id)views.delete(id);self.postMessage({requestId:data.requestId,ok:true});return;}
   if(data.openView){
    const view=source.openView(data.openView);
    if(view.ok===false){self.postMessage({requestId:data.requestId,...view});return;}
    const id=++nextView;views.set(id,view);
    self.postMessage({requestId:data.requestId,...view.opened,ok:true,view:id});return;
   }
   if(data.cache){const result=source.cache(data.cache);self.postMessage({requestId:data.requestId,...result});return;}
   if(data.read){running=data.requestId;const result=source.read(data.read);running=null;self.postMessage({requestId:data.requestId,...result});return;}
   running=data.requestId;const result=source.write(data.request);running=null;
   self.postMessage({requestId:data.requestId,...result});return;
  }
  if(data.session==='open'){
   if(!run.openSession)throw Error('This engine has no sessions');
   const id=++nextSession;sessions.set(id,run.openSession());
   self.postMessage({requestId:data.requestId,ok:true,session:id});return;
  }
  if(data.session!==undefined){
   const session=sessions.get(data.session);
   if(!session)throw Error('Unknown session');
   if(data.close){session.close();sessions.delete(data.session);self.postMessage({requestId:data.requestId,ok:true});return;}
   if(data.columns){
    // The page cannot view this module's memory: copy each column once and hand the copies over (transferred, not cloned).
    if(!session.columns)throw Error('This engine has no columns');
    const result=session.columns();const transfer=[];
    for(const [k,v] of Object.entries(result))if(ArrayBuffer.isView(v)){result[k]=v.slice();transfer.push(result[k].buffer);}
    self.postMessage({requestId:data.requestId,ok:true,columns:result},transfer);return;
   }
   if(data.overview){
    // As for the scene's columns: the numbers of the overview are copied once and transferred.
    if(!session.overview)throw Error('This engine has no columnar overview');
    const result=session.overview(data.request,{copy:true});const transfer=[];
    if(result.ok)for(const v of [...Object.values(result.overview),...Object.values(result.overview.containerStats??{})])if(ArrayBuffer.isView(v))transfer.push(v.buffer);
    self.postMessage({requestId:data.requestId,...result},transfer);return;
   }
   running=data.requestId;const result=session.run(data.request);running=null;
   self.postMessage({requestId:data.requestId,...result});return;
  }
  running=data.requestId;const result=run(data.request);running=null;self.postMessage({requestId:data.requestId,...result});
 }
 catch(e){running=null;self.postMessage({requestId:data.requestId,ok:false,error:e.message});}
};
