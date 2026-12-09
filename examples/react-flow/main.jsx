import React,{useEffect,useMemo,useRef,useState} from 'react';
import {createRoot} from 'react-dom/client';
import {createPortal} from 'react-dom';
import {ReactFlow,Handle,Position,BaseEdge,Controls,ViewportPortal,applyNodeChanges,useReactFlow} from '@xyflow/react';
import '@xyflow/react/dist/style.css';
import './style.css';
import {routePath} from '@arqlet/viewer/scene.js';
import {loadEngine,sceneOf} from '@arqlet/engine-client/engine.js';
import {toReactFlow} from '@arqlet/viewer/react-flow.js';
// applyPreset is deprecated (#499); the example still uses it until it is removed.
import {applyPreset} from '@arqlet/engine-client/presets.js';
import {openSceneView,reactFlowViewport} from '@arqlet/viewer/scene-view.js';
import {bindSceneNavigation} from '@arqlet/viewer/scene-renderer.js';
import {createStyle,STYLE_PRESETS} from '@arqlet/viewer/style.js';

const sides={left:Position.Left,right:Position.Right,top:Position.Top,bottom:Position.Bottom};
// With a style (`toReactFlow(…, {style})`), the node's resolved look (style.js) sets its colours, as in the SVG and GPU views.
function DiagramNode({data,selected}){
 const look=data.look;
 // A pill (metro style, an interchange): white across its lines, the name beyond its end.
 if(look?.glyph==='pill'&&look.pill){const p=look.pill,shift={left:'0',right:'-100%',center:'-50%'}[p.align],lift={middle:'-50%',top:'0',bottom:'-100%'}[p.baseline];return <div style={{width:'100%',height:'100%',position:'relative',pointerEvents:'auto'}}>
  <svg style={{position:'absolute',left:0,top:0,overflow:'visible'}} width="1" height="1"><rect x={p.cx-p.length/2} y={p.cy-p.thickness/2} width={p.length} height={p.thickness} rx={p.thickness/2} transform={`rotate(${p.angle} ${p.cx} ${p.cy})`} fill={selected?look.selectedFill:look.fill} stroke={selected?look.selectedStroke:look.stroke} strokeWidth={p.width}/></svg>
  <div style={{position:'absolute',left:p.labelX,top:p.labelY,transform:`translate(${shift},${lift})`,fontSize:12,whiteSpace:'nowrap',color:look.text}}>{data.label}</div>
  {data.handles.map(hd=><Handle key={hd.id} id={hd.id} type={hd.type} position={sides[hd.side]} isConnectable={false} style={{left:hd.x,top:hd.y,right:'auto',bottom:'auto',transform:'translate(-50%,-50%)',opacity:0}}/>)}</div>;}
 // A tick (metro style, a station on one line): a stub across its line in the line's colour, the name beyond its tip.
 if(look?.glyph==='tick'&&look.tick){const t=look.tick,shift={left:'0',right:'-100%',center:'-50%'}[t.align],lift={middle:'-50%',top:'0',bottom:'-100%'}[t.baseline];return <div style={{width:'100%',height:'100%',position:'relative',pointerEvents:'auto'}}>
  <svg style={{position:'absolute',left:0,top:0,overflow:'visible'}} width="1" height="1"><line x1={t.x1} y1={t.y1} x2={t.x2} y2={t.y2} stroke={selected?look.selectedStroke:look.stroke} strokeWidth={t.width}/></svg>
  <div style={{position:'absolute',left:t.labelX,top:t.labelY,transform:`translate(${shift},${lift})`,fontSize:12,whiteSpace:'nowrap',color:look.text}}>{data.label}</div>
  {data.handles.map(hd=><Handle key={hd.id} id={hd.id} type={hd.type} position={sides[hd.side]} isConnectable={false} style={{left:hd.x,top:hd.y,right:'auto',bottom:'auto',transform:'translate(-50%,-50%)',opacity:0}}/>)}</div>;}
 // A glyph (metro style): a station dot in the middle of the node, its name outside, right of and below it.
 if(look?.glyph==='dot'){const r=look.glyphSize,w=data.bounds.width,h=data.bounds.height;return <div style={{width:'100%',height:'100%',position:'relative',pointerEvents:'auto'}}>
  <div style={{position:'absolute',left:w/2-r,top:h/2-r,width:2*r,height:2*r,borderRadius:'50%',boxSizing:'border-box',background:selected?look.selectedFill:look.fill,border:`${look.strokeWidth}px solid ${selected?look.selectedStroke:look.stroke}`}}/>
  <div style={{position:'absolute',left:w/2+r+3,top:h/2+r,fontSize:12,whiteSpace:'nowrap',color:look.text}}>{data.label}</div>
  {data.handles.map(hd=><Handle key={hd.id} id={hd.id} type={hd.type} position={sides[hd.side]} isConnectable={false} style={{left:hd.x,top:hd.y,right:'auto',bottom:'auto',transform:'translate(-50%,-50%)',opacity:0}}/>)}</div>;}
 const colours=look?{background:selected?look.selectedFill:look.fill,borderColor:data.invalid?look.invalid:selected?look.selectedStroke:look.stroke,color:look.text,borderWidth:look.strokeWidth,borderStyle:look.dash?'dashed':'solid',...(look.radius!==undefined?{borderRadius:look.radius==='pill'?9999:look.radius}:{})}:undefined;
 const propertyTop=data.propertyLines?.length&&data.shape==='circle'?(data.bounds.height-Math.min(data.bounds.height,50+data.propertyLines.length*16))/2:0;
 return <div className={`lw-node ${data.container?'container':''} ${selected?'selected':''} ${data.invalid?'invalid':''}`} style={{...colours,...(data.propertyLines?.length&&data.shape==='circle'?{borderRadius:'50%',clipPath:'circle(closest-side)'}:{})}} title={data.propertyLines?.map(p=>p.text).join('\n')}>
  {!data.rows?.length&&<div className="title" style={propertyTop?{transform:`translateY(${propertyTop}px)`,textAlign:'center'}:undefined}>{data.container?'▾ ':data.collapsed?'▸ ':''}{data.label}</div>}
  {!data.rows?.length&&data.propertyLines?.length>0&&<div className="property-lines" style={data.shape==='circle'?{top:34+propertyTop,textAlign:'center'}:undefined}>{data.propertyLines.map(p=><div key={p.key} title={p.text}>{p.text}</div>)}</div>}
  {data.rows?.map((row,i)=><div className="node-row" key={row.id} title={row.label} style={{left:row.bounds.x-data.bounds.x,top:row.bounds.y-data.bounds.y,width:row.bounds.width,height:row.bounds.height,fontWeight:i===0?600:400}}>{row.label}</div>)}
  {data.handles.map(h=><Handle key={h.id} id={h.id} type={h.type} position={sides[h.side]} isConnectable={false} style={{left:h.x,top:h.y,right:'auto',bottom:'auto',transform:'translate(-50%,-50%)',opacity:data.showPorts?1:0,background:h.type==='source'?'#7ee1bc':'#9dbaff'}}/>)}
 </div>;
}
// An arrowhead marker per colour (the theme's and any a style sets), as renderSvg makes them.
const markerId=colour=>colour?`lw-rf-arrow-${colour.replace(/[^a-z0-9]/gi,'')}`:'lw-rf-arrow';
function DiagramEdge({id,data}){
 const look=data.look;
 return <BaseEdge id={id} path={routePath(look?.points??data.points)} markerEnd={look?.arrow==='none'?undefined:`url(#${markerId(look?.arrow)})`} style={{stroke:data.invalid?(look?.invalid??'#f08f80'):(look?.stroke??'#73bba7'),strokeWidth:look?.width??Math.min(4,1.6+.4*(data.weight-1)),strokeOpacity:look?.opacity,strokeDasharray:look?.dash}}/>;
}
// What is neither node nor edge (toReactFlow's overlays, with `overlayNode`): membership hulls behind everything, bus bars
// with their taps, junction dots and hub-reference stubs, in renderSvg's colours, inside one inert node over the scene.
function OverlayNode({data}){
 const o=data.origin,pt=p=>`${p.x-o.x},${p.y-o.y}`,dims=[...new Set(data.hulls.map(h=>h.dimension))];
 return <svg className="lw-overlay" width="100%" height="100%" style={{overflow:'visible',pointerEvents:'none'}}>
  {data.hulls.filter(h=>h.points?.length>=3).map(h=>{const hue=(dims.indexOf(h.dimension)*67+191)%360;return <polygon key={`${h.dimension}:${h.group}`} points={h.points.map(pt).join(' ')} fill={`hsl(${hue} 60% 55% / .12)`} stroke={`hsl(${hue} 60% 65% / .55)`} strokeWidth={1.4} strokeDasharray="6 4"/>;})}
  {data.busLines.map(b=><g key={b.id}>{b.taps.map(t=><polyline key={t.edge} points={t.points.map(pt).join(' ')} fill="none" stroke="#73bba7" strokeWidth={1.6} strokeOpacity={.75} markerEnd="url(#lw-rf-arrow)"/>)}
   <rect x={b.bounds.x-o.x} y={b.bounds.y-o.y} width={b.bounds.width} height={b.bounds.height} rx={Math.min(b.bounds.width,b.bounds.height)/2} fill="#6f93b8" stroke="#4c6682"/></g>)}
  {data.hubRefs.map(r=><g key={r.edge}><polyline points={r.points.map(pt).join(' ')} fill="none" stroke="#73bba7" strokeWidth={1.6} strokeOpacity={.85} markerEnd="url(#lw-rf-arrow)"/>
   <rect x={r.label.x-o.x} y={r.label.y-o.y} width={r.label.width} height={r.label.height} rx={3} fill="#142133" stroke="#3b5068" strokeWidth={.8}/>
   <text x={r.label.x-o.x+4} y={r.label.y-o.y+r.label.height/2} dominantBaseline="middle" fill="#9fc3e6" fontSize={10.5}>{(r.outgoing?'→ ':'← ')+r.text.slice(0,32)}</text></g>)}
  {data.junctions.map((j,i)=><circle key={i} cx={j.x-o.x} cy={j.y-o.y} r={3.5} fill="#73bba7" stroke="#142133"/>)}
 </svg>;
}
const nodeTypes={arqlet:DiagramNode,arqletOverlay:OverlayNode},edgeTypes={arqlet:DiagramEdge};
function FitScene({bounds}){const {fitBounds}=useReactFlow();useEffect(()=>{fitBounds(bounds,{padding:.1});},[bounds,fitBounds]);return null;}

const Arrow=({edges=[]})=>{const colours=[...new Set(edges.map(e=>e.data.look?.arrow).filter(c=>c&&c!=='none'))];return <svg style={{position:'absolute',width:0,height:0}}><defs>
 {[null,...colours].map(c=><marker key={c??''} id={markerId(c)} viewBox="0 0 10 10" refX="9" refY="5" markerUnits="userSpaceOnUse" markerWidth="8" markerHeight="8" orient="auto-start-reverse"><path d="M 0 0 L 10 5 L 0 10 z" fill={c??'#73bba7'}/></marker>)}</defs></svg>;};

// Large views (ADR 0025, V4): the scene view draws from afar on the GPU (WebGPU, else WebGL 2), and React Flow takes the
// near layer's place: it gets the excerpt in view (plus a margin) and a viewport set from the view, so both layers show
// the same geometry and the switch moves nothing. The scene view navigates (wheel, drag); React Flow's own panning and
// zooming are off. Views from FAR_AUTO elements open this way.
const FAR_AUTO=1500;
function FarSceneView({scene,selected,onSelect,style}){
 const host=useRef(null),view=useRef(null),select=useRef(onSelect);select.current=onSelect;
 const [layer]=useState(()=>{const d=document.createElement('div');d.style.width='100%';d.style.height='100%';return d;});
 const [near,setNear]=useState(null),[viewport,setViewport]=useState({x:0,y:0,zoom:1}),[info,setInfo]=useState('');
 useEffect(()=>{
  let alive=true,unbind=null;
  const describe=v=>setInfo(`${v.backend==='webgpu'?'WebGPU':v.backend==='webgl2'?'WebGL 2':'no GPU'} · ${v.layer==='near'?'near (React Flow)':'far'}`);
  const nearLayer={element:layer,draw:(excerpt,f)=>{setNear(excerpt);setViewport(reactFlowViewport(f.view,f.width,f.height));},move:f=>setViewport(reactFlowViewport(f.view,f.width,f.height)),clear:()=>setNear(null)};
  openSceneView(host.current,scene,{near:nearLayer,style,state:{selected},onLayer:()=>view.current&&describe(view.current)}).then(v=>{
   if(!alive){v.destroy();return;}
   view.current=v;describe(v);
   unbind=bindSceneNavigation(host.current,v,{onClick:(x,y)=>{if(v.layer!=='far')return;const hit=v.pick(x,y);if(hit?.kind==='node')select.current(hit.id);}});
  });
  return()=>{alive=false;unbind?.();view.current?.destroy();view.current=null;};
 },[]);
 useEffect(()=>{view.current?.setScene(scene);},[scene]);
 useEffect(()=>{view.current?.setState({selected});},[selected]);
 useEffect(()=>{view.current?.setState({style});},[style]);
 const mapped=useMemo(()=>near?toReactFlow(near,{overlayNode:true,style}):null,[near,style]);
 const nodes=useMemo(()=>mapped?mapped.nodes.map(n=>({...n,selected:n.id===selected})):[],[mapped,selected]);
 return <div className="far-host" ref={host}><span className="far-info">{info}</span>{createPortal(mapped&&<ReactFlow nodes={nodes} edges={mapped.edges} nodeTypes={nodeTypes} edgeTypes={edgeTypes} viewport={viewport} onNodeClick={(_,node)=>select.current(node.id)}
  nodesDraggable={false} nodesConnectable={false} elementsSelectable={false} panOnDrag={false} panOnScroll={false} zoomOnScroll={false} zoomOnPinch={false} zoomOnDoubleClick={false} preventScrolling={false} deleteKeyCode={null} proOptions={{hideAttribution:true}}>
  <Arrow edges={mapped.edges}/><ViewportPortal>{mapped.labels.map(l=><div className="scene-label" key={`${l.kind}:${l.id}`} style={{left:l.bounds.x,top:l.bounds.y,width:l.bounds.width,height:l.bounds.height}}>{l.text}</div>)}</ViewportPortal>
 </ReactFlow>,layer)}</div>;
}

async function getJson(url){const response=await fetch(url,{cache:'no-store'});if(!response.ok)throw Error(`${url} is not available`);return response.json();}

function App(){
 const [snapshot,setSnapshot]=useState(null),[error,setError]=useState(''),[selected,setSelected]=useState(null),[busy,setBusy]=useState(false),[nodes,setNodes]=useState([]);
 const [engine,setEngine]=useState(null),[profiles,setProfilees]=useState([]),[farChoice,setFarChoice]=useState(null),[stylePreset,setStylePreset]=useState('default');
 // One resolved style (style.js) for React Flow and the GPU far layer.
 const style=useMemo(()=>createStyle(STYLE_PRESETS[stylePreset]),[stylePreset]);
 const epoch=useRef(0),fileInput=useRef(null);
 // The engine computes scene geometry; this host only maps and renders it.
 const built=useMemo(()=>{if(!snapshot||!engine)return null;try{return {scene:sceneOf(engine,snapshot)};}catch(e){return {error:e.message};}},[snapshot,engine]);
 const scene=built?.scene??null;
 const sceneError=built?.error??'';
 const mapped=useMemo(()=>scene?toReactFlow(scene,{overlayNode:true,style}):null,[scene,style]);
 useEffect(()=>{if(mapped)setNodes(mapped.nodes);},[mapped]);
 useEffect(()=>{setError(sceneError);},[sceneError]);

 useEffect(()=>{
  let alive=true;
  loadEngine('/generated/arqlet.wasm').then(run=>{if(alive)setEngine(()=>run);}).catch(e=>{if(alive)setError(e.message);});
  getJson('/generated/presets/index.json').then(list=>{if(alive)setProfilees(list);}).catch(()=>{});
  return()=>{alive=false;};
 },[]);

 async function load(){const token=++epoch.current;setBusy(false);try{const data=await getJson('/generated/snapshot.json');if(token===epoch.current){setSnapshot(data);setSelected(null);setError('');}}catch(e){if(token===epoch.current)setError(e.message.replace(' is not available','')+' – zuerst die SVG-Demo bauen/starten.');}}
 useEffect(()=>{load();return()=>{epoch.current++;};},[]);

 // Every change goes to the engine as a versioned command; stale answers are dropped by the epoch check.
 // Returns {ok, snapshot?, error?}; a chained request may name the snapshot it builds on.
 async function send(request){
  const token=epoch.current;setBusy(true);
  try{
   const base=request.snapshot??snapshot;
   const response=await fetch('/api/op',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({...request,snapshot:base,expectedRevision:base.revision,expectedLayoutVersion:base.layoutVersion??0})});
   const data=await response.json();if(!data.ok)throw Error(data.error);
   if(token===epoch.current){setSnapshot(data.snapshot);setError('');return {ok:true,snapshot:data.snapshot};}
   return {ok:false,error:'The view changed in the meantime.'};
  }catch(e){if(token===epoch.current)setError(e.message);return {ok:false,error:e.message};}
  finally{if(token===epoch.current)setBusy(false);}
 }
 async function toggle(){if(!snapshot||busy||!selected)return;await send({op:'toggle',nodeId:selected});}
 // Same two-step sequence as the demo (direction, then config set), shared through viewer/presets.js.
 async function applyProfilee(id){
  const profile=profiles.find(p=>p.id===id);if(!snapshot||busy||!profile)return;
  const started=epoch.current;
  const result=await applyPreset({preset:profile,snapshot,stillCurrent:()=>epoch.current===started,run:send});
  if(!result.ok)setError(result.error);
 }
 async function openFile(event){const file=event.target.files?.[0];if(!file)return;const token=++epoch.current;setBusy(false);try{const value=JSON.parse(await file.text());if(token===epoch.current){setSnapshot(value);setSelected(null);setError('');}}catch(e){if(token===epoch.current)setError(e.message);}event.target.value='';}

 const active=scene?.nodes.find(n=>n.id===selected);
 const far=!!scene&&(farChoice??(scene.nodes.length+scene.routes.length>=FAR_AUTO));
 return <main><header><strong>Arqlet · React Flow</strong><button onClick={load}>Initial snapshot</button><button onClick={()=>fileInput.current.click()}>Open snapshot</button><input ref={fileInput} type="file" accept=".json" hidden onChange={openFile}/>
  <select aria-label="Profile" disabled={busy||!profiles.length} value="" onChange={e=>applyProfilee(e.target.value)}><option value="" disabled>Choose profile …</option>{profiles.map(p=><option key={p.id} value={p.id}>{p.title??p.id}</option>)}</select>
  <button disabled={busy||!active?.aggregate} onClick={toggle}>{active?.collapsed?'Expand':'Collapse'}</button><select aria-label="Style" value={stylePreset} onChange={e=>setStylePreset(e.target.value)}><option value="default">Default style</option><option value="byKind">By kind</option><option value="metro">Metro</option></select><label><input type="checkbox" checked={far} disabled={!scene} onChange={e=>setFarChoice(e.target.checked)}/> GPU far layer</label><span>{selected??'Select a node'} · {scene?.nodes.length??0} nodes</span></header>
 {error&&<p role="alert">{error}</p>}
 {scene&&far&&<FarSceneView scene={scene} selected={selected} onSelect={setSelected} style={style}/>}
 {scene&&!far&&<ReactFlow nodes={nodes} edges={mapped.edges} nodeTypes={nodeTypes} edgeTypes={edgeTypes} onNodesChange={changes=>setNodes(ns=>applyNodeChanges(changes,ns))} onNodeClick={(_,node)=>setSelected(node.id)} nodesDraggable={false} nodesConnectable={false} deleteKeyCode={null} elevateEdgesOnSelect={false} elevateNodesOnSelect={false} minZoom={.02} fitView>
  <Arrow edges={mapped.edges}/>
  <ViewportPortal>{mapped.labels.map(l=><div className="scene-label" key={`${l.kind}:${l.id}`} style={{left:l.bounds.x,top:l.bounds.y,width:l.bounds.width,height:l.bounds.height}}>{l.text}</div>)}{mapped.crossings.map((c,i)=><div className="crossing" key={i} style={{left:c.position.x-3,top:c.position.y-3}}/>)}</ViewportPortal>
  <FitScene bounds={scene.bounds}/><Controls showInteractive={false}/>
 </ReactFlow>}
 </main>;
}
createRoot(document.getElementById('root')).render(<App/>);
