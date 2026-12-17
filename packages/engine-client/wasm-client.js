// `onPublish(message)` receives each progressive publication as JSON while the call that produced it is still running.
// The module always imports `lw_publish` and `lw_now`; without a callback the messages are dropped.
export async function createEngine(bytes,{onPublish}={}) {
  const decoder=new TextDecoder();
  let api;
  const imports={env:{
    // The clock for phase timings (`timings: true` on a request); the layout itself never reads it.
    lw_now:()=>performance.now(),
    lw_publish:(ptr,len)=>{
      if(!onPublish) return;
      // Copy out of linear memory now: the module releases the buffer when this returns.
      onPublish(decoder.decode(new Uint8Array(api.memory.buffer,ptr,len)));
    },
  }};
  // The bytes of the module, or a module the host compiled already (then it is not compiled again).
  const result=await WebAssembly.instantiate(bytes,imports);
  const instance=result instanceof WebAssembly.Instance?result:result.instance;
  api=instance.exports;
  // Copies a request into the module, runs `call` on it, and reads the answer (both buffers freed afterwards).
  const exchange=(input,call)=>{
    const encoded=new TextEncoder().encode(JSON.stringify(input));
    const ptr=api.lw_alloc(encoded.length);
    let out=0,len=0;
    try {
      new Uint8Array(api.memory.buffer,ptr,encoded.length).set(encoded);
      const result=call(ptr,encoded.length);
      out=Number(result & 0xffffffffn);len=Number(result >> 32n);
      return JSON.parse(decoder.decode(new Uint8Array(api.memory.buffer,out,len)));
    } finally {api.lw_free(ptr,encoded.length);if(out)api.lw_free(out,len);}
  };
  const run=input=>exchange(input,(ptr,len)=>api.lw_run(ptr,len));
  // Provisional (ADR 0019, step 3): a session whose snapshot stays in the module; requests leave the snapshot out.
  if(api.lw_session_open){
    run.openSession=()=>{
      const id=api.lw_session_open();
      const run=input=>exchange(input,(ptr,len)=>api.lw_session_run(id,ptr,len));
      // Provisional (ADR 0019, step 4): the scene as columns. The numbers are typed-array views into the module's memory,
      // not copies: valid until the next request to this session (a change drops them) or until the memory grows, so a
      // host that keeps them copies them (`slice()`). The id tables are copies.
      const views={f32:Float32Array,u32:Uint32Array,i32:Int32Array,f64:Float64Array};
      // `listed`: name, type and length of each column as the engine described them; `read(index)` its address and bytes.
      const viewsOf=(listed,read,copy)=>{
        const result={};
        listed.forEach((c,index)=>{
          const answer=read(index);
          const ptr=Number(answer & 0xffffffffn),bytes=Number(answer >> 32n);
          const view=new views[c.type](api.memory.buffer,ptr,bytes/views[c.type].BYTES_PER_ELEMENT);
          result[c.name]=copy?view.slice():view;
        });
        return result;
      };
      const columns=()=>{
        const meta=run({op:'columns'});
        if(!meta.ok) throw Error(meta.error);
        const {ok,columns:listed,...result}=meta;
        return {...result,...viewsOf(listed,index=>api.lw_session_column(id,index),false)};
      };
      // Provisional: an `overview` request whose numbers come back as typed arrays instead of JSON arrays (`parent`, `x`,
      // `y`, `r`, `kind`, `edges`, `links`, with `edgeData` `edgeKind` and `edgeWeight`, and with `containerStats` its
      // arrays; a continuation with `positionsOnly` only `x`, `y` and `r`), in an answer shaped
      // like the JSON one. `copy` (default false) copies them out of the module's memory, for a host that keeps them past
      // its next request; views are valid only until then.
      const overview=(request,{copy=false}={})=>{
        const answer=run({...request,columns:true});
        if(!answer.ok) return answer;
        const {columns:listed,...rest}=answer.overview;
        const result={...rest};
        // A column named `object.field` (`containerStats.share`) goes into that object, beside its JSON fields.
        for(const [name,view] of Object.entries(viewsOf(listed,index=>api.lw_session_overview_column(id,index),copy))){
          const dot=name.indexOf('.');
          if(dot<0){result[name]=view;continue;}
          const key=name.slice(0,dot);
          result[key]={...result[key],[name.slice(dot+1)]:view};
        }
        return {...answer,overview:result};
      };
      // Provisional (ADR 0046, stage 1): `run` with bytes beside the request and beside the answer, as one frame each way (a u32
      // length of the JSON, the JSON, zero padding to 8, the bytes). `{op:'export',format:'binary'}` answers the snapshot file in
      // `bytes`; `{op:'load',bytes:true}` reads one from the `bytes` argument. Returns `{answer, bytes?}`; `bytes` is a copy.
      const runFramed=(input,bytes)=>{
        const json=new TextEncoder().encode(JSON.stringify(input));
        const at=Math.ceil((4+json.length)/8)*8,total=at+(bytes?bytes.length:0);
        const ptr=api.lw_alloc(total);
        let out=0,len=0;
        try {
          const view=new Uint8Array(api.memory.buffer,ptr,total);
          new DataView(api.memory.buffer,ptr,4).setUint32(0,json.length,true);
          view.set(json,4);
          if(bytes) view.set(bytes,at);
          const result=api.lw_session_run_framed(id,ptr,total);
          out=Number(result & 0xffffffffn);len=Number(result >> 32n);
          const frame=new Uint8Array(api.memory.buffer,out,len);
          const jsonLength=new DataView(api.memory.buffer,out,4).getUint32(0,true);
          const answer=JSON.parse(decoder.decode(frame.subarray(4,4+jsonLength)));
          const from=Math.ceil((4+jsonLength)/8)*8;
          return len>from?{answer,bytes:frame.slice(from)}:{answer};
        } finally {api.lw_free(ptr,total);if(out)api.lw_free(out,len);}
      };
      return {run,close:()=>api.lw_session_close(id),...(api.lw_session_run_framed?{runFramed}:{}),...(api.lw_session_column?{columns}:{}),...(api.lw_session_overview_column?{overview}:{})};
    };
  }
  // Provisional (ADR 0033 step 2, #366): one source and its views in this module. The source holds the graph, its read
  // structures and the content once; each view holds only its own drawing. Synchronous, on the calling thread.
  if(api.lw_source_open){
    // Provisional (#905): `record` (the bytes of a binary snapshot record, with `graph` null) opens the source on the record's source graph.
    const openFromRecord=(input,given)=>{
      const bytes=given instanceof Uint8Array?given:given instanceof ArrayBuffer?new Uint8Array(given):null;
      if(!bytes) throw Error("openSource `record` must be a Uint8Array or an ArrayBuffer");
      if(!api.lw_source_open_framed) throw Error('This engine cannot open a source from a record');
      const json=new TextEncoder().encode(JSON.stringify({...input,bytes:true}));
      const at=Math.ceil((4+json.length)/8)*8,total=at+bytes.length;
      const ptr=api.lw_alloc(total);
      let out=0,len=0;
      try {
        const view=new Uint8Array(api.memory.buffer,ptr,total);
        new DataView(api.memory.buffer,ptr,4).setUint32(0,json.length,true);
        view.set(json,4);
        view.set(bytes,at);
        const result=api.lw_source_open_framed(ptr,total);
        out=Number(result & 0xffffffffn);len=Number(result >> 32n);
        return JSON.parse(decoder.decode(new Uint8Array(api.memory.buffer,out,len)));
      } finally {api.lw_free(ptr,total);if(out)api.lw_free(out,len);}
    };
    run.openSource=(graph,{id:sourceId,sharedStaging,lenses,lensSet,record}={})=>{
      const request={...(graph===undefined||graph===null?{}:{graph}),...(sourceId===undefined?{}:{id:sourceId}),...(sharedStaging===false?{sharedStaging}:{}),...(lenses?{lenses}:{}),...(lensSet?{lensSet}:{})};
      const opened=record?openFromRecord(request,record):exchange(request,(ptr,len)=>api.lw_source_open(ptr,len));
      if(!opened.ok) throw Error(opened.error);
      const {source:id,views:restored,...info}=opened;
      const makeView=(viewId,state)=>{
        const viewRun=request=>exchange(request,(ptr,len)=>api.lw_view_run(viewId,ptr,len));
        return {
          id:viewId,sourceId:id,opened:state,
          run:viewRun,
          descriptor:(record={})=>viewRun({op:'descriptor',...record}),
          // Provisional (#430): a lens view's overview and snapshot.
          overview:(request={})=>viewRun({op:'overview',...request}),
          exportLens:({full}={})=>viewRun({op:'exportLens',...(full?{full:true}:{})}),
          // Provisional (#376): find, details (in the lens's terms) and query (answered by the source) on a lens view.
          find:(request)=>viewRun({op:'find',...request}),
          details:(request)=>viewRun({op:'details',...request}),
          query:(request)=>viewRun({op:'query',...request}),
          close:()=>Boolean(api.lw_view_close(viewId)),
        };
      };
      return {
        id,info,
        // The lens views of a source opened from a `lensSet` (provisional, #430), in the set's order.
        views:(restored??[]).map(({view,...state})=>makeView(view,state)),
        write:request=>exchange(request,(ptr,len)=>api.lw_source_run(id,ptr,len)),
        read:request=>exchange(request,(ptr,len)=>api.lw_source_read(id,ptr,len)),
        // Provisional (#430): registers lenses (`{name: definition | null}`), and the snapshot of all lens views of the source.
        setLenses:lensesToSet=>exchange({op:'lenses',lenses:lensesToSet},(ptr,len)=>api.lw_source_run(id,ptr,len)),
        exportLenses:({full,derived}={})=>exchange({op:'exportLenses',...(full?{full:true}:{}),...(derived?{derived}:{})},(ptr,len)=>api.lw_source_run(id,ptr,len)),
        // Provisional (#910): the overview places the source's record held, as `start` takes them (see `lensPlaces` in the typings).
        lensPlaces:({lens}={})=>exchange({op:'lensPlaces',...(lens?{lens}:{})},(ptr,len)=>api.lw_source_run(id,ptr,len)),
        openView:({limit,options,scene,layout,descriptor,viewKey,lens,lensDef,selection,catchUp,layoutOn,overview,snapshot,carryFrom}={})=>{
          const answer=exchange({...(limit===undefined?{}:{limit}),...(options?{options}:{}),...(scene===false?{scene:false}:{}),...(layout?{layout}:{}),
            ...(descriptor?{descriptor}:{}),...(viewKey?{viewKey}:{}),...(lens?{lens}:{}),...(lensDef?{lensDef}:{}),...(selection?{selection}:{}),...(catchUp?{catchUp}:{}),...(layoutOn?{layoutOn}:{}),
            ...(overview?{overview}:{}),...(snapshot?{snapshot}:{}),...(carryFrom===undefined?{}:{carryFrom})},(ptr,len)=>api.lw_view_open(id,ptr,len));
          if(!answer.ok){
            if(answer.unknown==='view'||answer.stale) return answer;
            throw Error(answer.error);
          }
          const {view:viewId,...state}=answer;
          return makeView(viewId,state);
        },
        // Provisional (ADR 0033 step 4, #368): one request on the view cache of this source; `now` is the host's time (ms).
        cache:request=>exchange({now:Date.now(),...request},(ptr,len)=>api.lw_cache_run(id,ptr,len)),
        close:()=>Boolean(api.lw_source_close(id)),
      };
    };
    // Provisional (#488): WebAssembly never gives linear memory back, and there is no allocator to ask; as the native `trimMemory`, `false` says so.
    run.trimMemory=()=>false;
    if(api.lw_cache_stats){
      run.cacheStats=()=>{
        const packed=api.lw_cache_stats();const out=Number(packed & 0xffffffffn),len=Number(packed >> 32n);
        try {return JSON.parse(decoder.decode(new Uint8Array(api.memory.buffer,out,len)));} finally {api.lw_free(out,len);}
      };
    }
  }
  return run;
}
