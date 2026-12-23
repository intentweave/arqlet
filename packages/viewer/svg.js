import {FLOW_CSS,FLOW_DASH,flowAttributes} from './flow.js';
import {arrowShapeOf,headElements,shapeSpec,trimFits,trimOf,trimPoints} from './arrowheads.js';
import {isSceneColumns,sceneOfColumns} from './scene-columns.js';
import {createStyle, glyphOf, orientGlyphs, outlineOf, routeToGlyphs} from './style.js';
import {hatchPath, sketchHatch, sketchOf, sketchPath, sketchPoints, sketchShape} from './sketch.js';
let viewerId=0;
const markerIds=new WeakMap();
/** Paint a scene. Selection is an event; this module never mutates or computes layout. */
// The signature of each element the viewer put into a host (its markup when it was made), and whether the host's last drawing was
// kept element by element.
const signatures=new WeakMap();
const keptHosts=new WeakSet();
const fontHosts=new WeakSet();
const ELEMENT_NS='http://www.w3.org/2000/svg';
/**
 * Paints a scene into `host`. With `keyed: true` (and a real DOM) the drawing is made aside and then compared with what the host holds:
 * an element whose markup is unchanged stays where it is, so a press on it, a hover or a capture is not lost when a drag redraws
 * the scene, and only the elements that differ are replaced. The default is a complete drawing: on a view of 548 nodes the comparison
 * by markup costs about eight times what drawing everything again costs (median 480 to 550 ms against 59 to 63 ms from the pointer to
 * the preview, `browser-checks/latency.mjs`), because it serialises every element. A cheaper key would have to come from the scene's
 * data before the elements are made. The first keyed drawing, a drawing after one that was not keyed, and a host without a real DOM
 * are drawn completely. A kept element keeps the handlers it was made with; they call the host's
 * functions, which read the current state, and anything they show is part of the markup that is compared.
 */
export function renderSvg(host,scene,options={}){
 // The columns of a scene (`session.columns()`, ADR 0019 step 4) draw as the scene they stand for.
 if(isSceneColumns(scene))scene=sceneOfColumns(scene);
 const canKeep=options.keyed===true&&typeof host.insertBefore==='function'&&typeof host.removeChild==='function';
 // The appearance (style.js): a sheet or a resolved style; without one the default colours.
 const style=createStyle(options.style);
 if(!canKeep){keptHosts.delete(host);const out=drawScene(host,host,scene,{...options,style});if(options.trace)applyTrace(host,options.trace,style.theme.trace);return out;}
 const document=options.document??host.ownerDocument;
 const stage=document.createElementNS(ELEMENT_NS,'svg');
 drawScene(stage,host,scene,{...options,style});
 if(options.trace)applyTrace(stage,options.trace,style.theme.trace);
 const next=[...stage.children];
 if(!keptHosts.has(host)){
  host.replaceChildren(...next);
  for(const el of next)signatures.set(el,el.outerHTML);
  keptHosts.add(host);
  return;
 }
 const pool=new Map();
 for(const el of [...host.children]){const sig=signatures.get(el)??el.outerHTML;if(!pool.has(sig))pool.set(sig,[]);pool.get(sig).push(el);}
 const wanted=next.map(el=>{const sig=el.outerHTML;const reuse=pool.get(sig)?.shift()??el;signatures.set(reuse,sig);return reuse;});
 wanted.forEach((el,i)=>{const at=host.children[i];if(at!==el)host.insertBefore(el,at??null);});
 while(host.children.length>wanted.length)host.removeChild(host.children[host.children.length-1]);
}
// Draws the scene's elements into `svg` (the host, or a stage that is compared with it afterwards); the host carries the view box
// and the arrow marker's identity.
function drawScene(svg,host,scene,{onPortDragStart,onLabelDragStart,selected=null,selectedRoute=null,pinned=new Set(),sized=new Map(),onSelect,onSelectRoute,onNodeDragStart,onToggle,onCompartment,onPin,onReset,onResize,onOpenEnd,onHover,scale=1,document=host.ownerDocument,style,labelWidth=DEFAULT_LABEL_WIDTH,idPrefix,highlight,labels,flow,reducedMotion}){
 if(scene.schemaVersion!==1)throw Error('Unsupported scene schema');
 const T=style.theme,HOVER_STROKE=T.hover,looks=style.bind(scene);
 // Provisional (#1000): the hand-drawn look (sketch.js). A sketched box is one path holding both strokes, a sketched route one
 // polyline holding both: the same element, id and attributes as the plain drawing, so selection, hover and trace mark it alike.
 // The font hint is the viewer's only while it sets it: a style without one takes it off again, and leaves a host's own alone.
 if(style.font){host.setAttribute('font-family',style.font);fontHosts.add(host);}else if(fontHosts.has(host)){host.removeAttribute?.('font-family');fontHosts.delete(host);}
 const SKETCH_ATTRS={'stroke-linejoin':'round','stroke-linecap':'round'},sketchClass=attrs=>[attrs.class,'lw-sketch'].filter(Boolean).join(' ');
 const sketched=(sk,kind,geometry,id,attrs)=>{const {line,echo}=sketchShape(kind,geometry,id,sk.roughness);return element('path',{d:sketchPath([line,echo]),...attrs,...SKETCH_ATTRS,class:sketchClass(attrs)});};
 const hatched=(sk,shape,id,colour)=>sk.hatch?element('path',{d:hatchPath(sketchHatch(shape,id,sk.roughness,sk.hatch)),fill:'none',stroke:colour,'stroke-width':.8,'stroke-opacity':.45,'pointer-events':'none',class:'lw-sketch-hatch'}):null;
 // A corner radius from the style: a number, or 'pill' (half the shorter side).
 const radiusOf=(own,r,fallback)=>own.radius==='pill'?Math.min(r.width,r.height)/2:own.radius??fallback;
 const ns='http://www.w3.org/2000/svg';
 const element=(tag,attrs={},text)=>{const e=document.createElementNS(ns,tag);for(const [k,v] of Object.entries(attrs))e.setAttribute(k,v);if(text!==undefined)e.textContent=text;return e;};
 let markerId=idPrefix??markerIds.get(host);if(!markerId){markerId=`lw-arrow-${++viewerId}`;markerIds.set(host,markerId);}
 svg.replaceChildren();const r=scene.bounds;
 host.setAttribute('viewBox',`${r.x} ${r.y} ${r.width} ${r.height}`);host.setAttribute('width',r.width*scale);host.setAttribute('height',r.height*scale);
 const defs=element('defs'),marker=element('marker',{id:markerId,viewBox:'0 0 10 10',refX:9,refY:5,markerUnits:'userSpaceOnUse',markerWidth:8,markerHeight:8,orient:'auto-start-reverse'});marker.append(element('path',{d:'M 0 0 L 10 5 L 0 10 z',fill:T.arrow}));defs.append(marker);svg.append(defs);
 // Provisional (#1108): flowing routes (`flow`): dashes that move from the source to the target, no arrowhead; under reduced motion (the option, else the
 // media query) the dashes stand still and the arrowhead stays.
 const still=reducedMotion??(typeof globalThis.matchMedia==='function'&&globalThis.matchMedia('(prefers-reduced-motion: reduce)').matches),flowOn=!!flow,flowMoves=flowOn&&!still,flowOptions=typeof flow==='object'?flow:{};
 if(flowMoves)svg.append(element('style',{},FLOW_CSS));
 // One marker per arrowhead colour: the theme's is the first (its id is the host's), a style's others follow.
 const markers=new Map([[`${T.arrow}|triangle|false`,markerId]]);
 // Provisional (#1152): a marker per colour and head shape; a hollow head sits at the base of a route that was cut short (`trimmed`).
 const markerFor=(colour,shape='triangle',trimmed=false)=>{if((!colour||colour===T.arrow)&&shape==='triangle')return markerId;const key=`${colour||T.arrow}|${shape}|${trimmed}`;if(!markers.has(key)){const id=`${markerId}-${markers.size}`,spec=shapeSpec(shape);const m=element('marker',{id,viewBox:'0 0 10 10',refX:trimmed?10-spec.trim:spec.tip,refY:5,markerUnits:'userSpaceOnUse',markerWidth:8,markerHeight:8,orient:'auto-start-reverse',...(shape==='triangle'?{}:{overflow:'visible'})});for(const e of headElements(shape,colour||T.arrow))m.append(element(e.tag,e.attrs));defs.append(m);markers.set(key,id);}return markers.get(key);};
 const nodes=new Map(scene.nodes.map(n=>[n.id,n])),absolute=new Map(scene.nodes.map(n=>[n.id,n.bounds]));
 // Provisional (#1065, ADR 0047 section 9.8), all off by default: line drawing (the sheet's `lineDrawing`: no fills, hairlines that keep
 // one pixel at any scale), highlight and dim (`highlight` ids at full strength, the others at the sheet's `dimOpacity`; `faded` nodes
 // too when the sheet sets it; a route is bright between two highlighted nodes), the `opacity` of nodes and routes of a transition
 // frame, and labels by drawn size (`labels: {minSize, containerMinSize}`: a text whose font size times `scale` is below it is left out).
 const lineMode=style.lineDrawing===true,lit=highlight===undefined?null:new Set(highlight),dimOn=style.dimOpacity!==undefined,dimTo=style.dimOpacity??.25;
 const round4=x=>Math.round(x*1e4)/1e4,own1=o=>typeof o==='number'&&o<1?o:1;
 const nodeFactor=n=>((lit?!lit.has(n.id):dimOn&&n.faded===true)?dimTo:1)*own1(n.opacity);
 const routeLit=rt=>!!lit&&lit.has(rt.source)&&lit.has(rt.target);
 const routeFactor=rt=>((lit?!routeLit(rt):dimOn&&(nodes.get(rt.source)?.faded===true||nodes.get(rt.target)?.faded===true))?dimTo:1)*own1(rt.opacity);
 const minSize=labels?.minSize??0,textAt=(size,container)=>!labels||size*scale>=(container?labels.containerMinSize??minSize*.6:minSize);
 let hl=null;
 if(lit&&style.page?.highlight){hl=style.page.highlight;const g=style.page.gradient;if(g&&!style.page.groups){const gid=`${markerId}-gradient`,grad=element('linearGradient',{id:gid,gradientUnits:'userSpaceOnUse',x1:r.x,y1:r.y,x2:r.x+r.width,y2:r.y+r.height});grad.append(element('stop',{offset:0,'stop-color':g.from}),element('stop',{offset:1,'stop-color':g.to}));defs.append(grad);hl=`url(#${gid})`;}}
 // Provisional (#1071), the multicolour sheets (`page.groups`, `edge`, `strokes`, `glow`, `labelWeight`): a container takes a colour of its own, a
 // leaf the colour of its container, colours given out in order of first appearance; frames are drawn in it, highlighted nodes too; highlighted routes
 // take the edge colour; the widths and the glow apply to what is highlighted (frames: always). Off without `groups`.
 const pg=style.page,groupColours=pg?.groups,strokes=pg?.strokes??{},lw=pg?.labelWeight?{'font-weight':pg.labelWeight}:{};
 const rootOf=n=>n.container||!n.parentId||!nodes.has(n.parentId)?n.id:n.parentId,roots=new Map();
 if(groupColours)for(const n of scene.nodes){const id=rootOf(n);if(!roots.has(id))roots.set(id,roots.size);}
 const groupOf=n=>groupColours?groupColours[roots.get(rootOf(n))%groupColours.length]:null;
 const glowId=lit&&pg?.glow?`${markerId}-glow`:null;
 if(glowId){const f=element('filter',{id:glowId,x:'-50%',y:'-50%',width:'200%',height:'200%'});f.append(element('feGaussianBlur',{in:'SourceGraphic',stdDeviation:3,result:'blur'}));const m=element('feMerge');m.append(element('feMergeNode',{in:'blur'}),element('feMergeNode',{in:'SourceGraphic'}));f.append(m);defs.append(f);}
 const routeInk=pg?.edge&&hl?pg.edge:hl,glow=el=>{if(glowId)el.setAttribute('filter',`url(#${glowId})`);return el;};
 const hairline=el=>{el.setAttribute('stroke-width',1);el.setAttribute('vector-effect','non-scaling-stroke');};
 // Property lines are view-only content (#338). Clip to the existing outline: painting must never resize a node.
 let propertyClip=0;
 const propertyLines=(group,n,colour)=>{
  if(!n.propertyLines?.length||n.rows?.length)return;
  const b=n.bounds,id=`${markerId}-properties-${++propertyClip}`,clip=element('clipPath',{id});
  clip.append(n.shape==='circle'?element('circle',{cx:b.x+b.width/2,cy:b.y+b.height/2,r:Math.max(0,Math.min(b.width,b.height)/2-2)})
   :element('rect',{x:b.x+2,y:b.y+2,width:Math.max(0,b.width-4),height:Math.max(0,b.height-4)}));
  defs.append(clip);
  const g=element('g',{'clip-path':`url(#${id})`,class:'lw-properties'});
  const full=n.propertyLines.map(line=>String(line.text)).join('\n');
  g.append(element('title',{},full));
  const chars=Math.max(0,Math.floor(((n.shape==='circle'?Math.min(b.width,b.height):b.width)-20)/7));
  const top=n.shape==='circle'?b.y+(b.height-Math.min(b.height,50+n.propertyLines.length*16))/2:b.y;
  n.propertyLines.forEach((line,i)=>{
   if(top+46+i*16>b.y+b.height-6)return;
   const text=String(line.text),letters=Array.from(text);
   const shown=n.propertyMode!=='grow'&&letters.length>chars?(chars?letters.slice(0,Math.max(0,chars-1)).join('')+'…':''):text;
   const t=element('text',{x:n.shape==='circle'?b.x+b.width/2:b.x+10,y:top+46+i*16,...(n.shape==='circle'?{'text-anchor':'middle'}:{}),fill:colour,'font-size':12,'data-property-key':line.key},shown);
   t.append(element('title',{},text));g.append(t);
  });
  // Keep the full text discoverable even when the box is too small to show any property line.
  group.append(element('title',{},full),g);
 };
 const parents=new Set(scene.nodes.filter(n=>n.container).map(n=>n.id));
 // Every party of every conflict is marked, whatever its kind: the nodes a conflict names (also a node a route runs through) and
 // its routes, each with the reasons as its hint.
 const conflictReasons=new Map(),conflictedRoutes=new Set();
 for(const c of scene.conflicts??[]){
  for(const id of c.nodes??[]){if(!conflictReasons.has(id))conflictReasons.set(id,[]);conflictReasons.get(id).push(c.reason);}
  for(const id of c.routes??[])conflictedRoutes.add(id);
 }
 const invalid=new Set([...scene.nodes.filter(n=>n.invalid).map(n=>n.id),...conflictReasons.keys()]);
 const hint=id=>conflictReasons.has(id)?element('title',{},conflictReasons.get(id).join('\n')):null;
 const collapsed=new Set(scene.nodes.filter(n=>n.collapsed).map(n=>n.id));
 const choose=(n,e)=>onSelect?.(n.id,e);
 const depth=n=>{let d=0;while(n.parentId){d++;n=nodes.get(n.parentId);}return d;};
 // Optional controls, drawn only when the host handles them: collapse or expand (`onToggle(id)`) and pin or unpin the
 // position (`onPin(id, pin)`). A control is its own target: a press on it never starts a drag, a pan or a selection.
 // Its size follows the screen (16 px) within the box it sits in.
 const controlSize=limit=>Math.max(4,Math.min(Math.max(16/scale,14),limit));
 const control=(x,y,size,label,action,attrs,down)=>{
  const g=element('g',{class:'lw-control',role:'button',tabindex:0,'aria-label':label,...attrs});
  g.append(element('rect',{x,y,width:size,height:size,rx:size/4,fill:'transparent'}),element('title',{},label));
  g.onpointerdown=e=>{e.stopPropagation();down?.(e);};
  g.onclick=e=>{e.stopPropagation();action(e);};
  g.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();e.stopPropagation();action(e);}};
  return g;
 };
 const toggleControl=(n,x,y,size)=>{
  const open=!collapsed.has(n.id);
  const c=control(x,y,size,`${open?'Collapse':'Expand'} ${n.label}`,e=>onToggle(n.id,e),{'data-toggle-id':n.id});
  const at=(u,v)=>`${x+u*size},${y+v*size}`;
  c.append(element('polygon',{points:open?[at(.25,.38),at(.75,.38),at(.5,.7)].join(' '):[at(.38,.25),at(.7,.5),at(.38,.75)].join(' '),fill:T.controlIcon,'pointer-events':'none'}));
  return c;
 };
 // Reset to content, one per authored axis (`sized` maps a container to its axes, ADR 0010): the width and the height
 // each have their own control, and `onReset(id, axis)` removes that axis only.
 const resetControl=(n,axis,x,y,size)=>{
  const word=axis==='width'?'width':'height';
  const c=control(x,y,size,`Reset the ${word} of ${n.label} to content`,()=>onReset(n.id,axis),{class:'lw-control lw-reset','data-reset-id':n.id,'data-reset-axis':axis});
  c.append(element('text',{x:x+size/2,y:y+size*.78,'text-anchor':'middle','font-size':size*.9,fill:T.controlIcon,'pointer-events':'none'},axis==='width'?'↔':'↕'));
  return c;
 };
 const pinControl=(n,x,y,size)=>{
  const on=pinned.has(n.id),colour=on?T.pin:T.control,cx=x+size/2;
  // Dragging the pin moves the node and fixes where it is dropped; a press without movement toggles the pin. A drag on
  // the node itself only moves it (the host decides: `onNodeDragStart(node, event, {fromPin: true})`).
  const c=control(x,y,size,`${on?'Unpin':'Pin'} the position of ${n.label}${onNodeDragStart?' (drag the pin to fix a new position)':''}`,()=>onPin(n.id,!on),{class:on?'lw-control lw-pin lw-pinned':'lw-control lw-pin','data-pin-id':n.id,...(onNodeDragStart?{style:'cursor:grab'}:{})},onNodeDragStart?e=>onNodeDragStart(n,e,{fromPin:true}):undefined);
  c.append(element('line',{x1:cx,y1:y+size*.45,x2:cx,y2:y+size*.95,stroke:colour,'stroke-width':size*.1,'stroke-linecap':'round','pointer-events':'none'}));
  c.append(element('circle',{cx,cy:y+size*.35,r:size*.25,fill:on?colour:'none',stroke:colour,'stroke-width':size*.1,'pointer-events':'none'}));
  return c;
 };
 const hulls=scene.membershipHulls??[],marks=scene.membershipMarks??[];
 // One hue per dimension, shared by its hulls and its marks (ADR 0022 §3, M2b).
 const membershipDimensions=[...new Set([...hulls,...marks].map(h=>h.dimension))];
 const hueOf=dimension=>(membershipDimensions.indexOf(dimension)*67+191)%360;
 // Provisional (ADR 0022 M4c): the bands of lanes, behind everything else: a faint fill that alternates from band to band,
 // a line where two bands meet, and the lane's name at the start of its band. Like hulls they take no pointer events.
 const allLanes=scene.membershipLanes??[],lanes=allLanes.filter(l=>!l.area),innerLanes=allLanes.filter(l=>l.area);
 const drawBands=list=>{
 list.forEach((lane,i)=>{
  const r=lane.rect;
  const band=element('rect',{...r,fill:i%2?T.laneFill??'rgba(127,127,127,.06)':T.laneFillAlt??'rgba(127,127,127,.12)',stroke:'none','pointer-events':'none',class:'lw-lane','data-lane-dimension':lane.dimension,'data-lane-group':lane.group});
  band.append(element('title',{},`${lane.dimensionLabel||lane.dimension}: ${lane.label}`));
  svg.append(band);
 });
 for(const [i,lane] of list.entries()){
  if(i>0){const r=lane.rect;svg.append(element('line',{...(lane.vertical?{x1:r.x,y1:r.y,x2:r.x,y2:r.y+r.height}:{x1:r.x,y1:r.y,x2:r.x+r.width,y2:r.y}),stroke:T.frameStroke,'stroke-width':1,'stroke-dasharray':'4 4','pointer-events':'none',class:'lw-lane-border'}));}
  // A phase whose band runs across x (a flow from top to bottom) has its name in a narrow strip at the left: turned.
  const r=lane.rect,turned=lane.phase&&!lane.vertical;
  svg.append(element('text',{x:turned?r.x+16:r.x+8,y:turned?r.y+8:r.y+14,...(turned?{transform:`rotate(90 ${r.x+16} ${r.y+8})`}:{}),fill:T.title,'font-size':12,'font-weight':600,'pointer-events':'none',class:lane.phase?'lw-lane-label lw-phase-label':'lw-lane-label'},lane.label));
 }
 };
 drawBands(lanes);
 // Provisional (#447, `openEnds: "all"`): the nodes of the scene that exist in the store and are not loaded (`scene.stubs`).
 const stubs=new Set(scene.stubs??[]);
 const rings=[],top=[];
 for(const n of [...nodes.values()].filter(n=>parents.has(n.id)).sort((a,b)=>depth(a)-depth(b))){const r=absolute.get(n.id);
  // A circle container is a disc inscribed in its square box, like a circle leaf; its controls sit on the disc.
  const round=n.shape==='circle',mx=r.x+r.width/2,my=r.y+r.height/2,rad=Math.min(r.width,r.height)/2,on45=rad*.62,look=looks.node(n);
  const frameStroke=invalid.has(n.id)?T.invalid:look.stroke??(groupColours?groupOf(n):hl&&lit.has(n.id)?hl:T.frameStroke),extra={...(look.strokeWidth??strokes.frame!==undefined?{'stroke-width':look.strokeWidth??strokes.frame}:{}),...(look.dash?{'stroke-dasharray':look.dash}:{})};
  const skF=sketchOf(look),frame=skF?sketched(skF,round?'circle':'rect',round?{cx:mx,cy:my,r:rad}:{rect:r,radius:radiusOf(look,r,10)},n.id,{fill:look.fill??T.frameFill,stroke:frameStroke,...extra,'data-container-id':n.id,...(onNodeDragStart?{'pointer-events':'none'}:{})}):round?element('circle',{cx:mx,cy:my,r:rad,fill:look.fill??T.frameFill,stroke:frameStroke,...extra,'data-container-id':n.id,...(onNodeDragStart?{'pointer-events':'none'}:{})})
   :element('rect',{...r,rx:radiusOf(look,r,10),fill:look.fill??T.frameFill,stroke:frameStroke,...extra,'data-container-id':n.id,...(onNodeDragStart?{'pointer-events':'none'}:{})});if(stubs.has(n.id)){frame.setAttribute('stroke-dasharray','6 4');frame.setAttribute('opacity','.45');frame.setAttribute('data-stub','true');}if(lineMode){frame.setAttribute('fill','none');hairline(frame);}{const f=nodeFactor(n);if(f<1)frame.setAttribute('opacity',round4(f*(stubs.has(n.id)?.45:1)));}if(pinned.has(n.id))frame.setAttribute('data-pinned-id',n.id);{const why=hint(n.id);if(why)frame.append(why);}svg.append(frame);{const h=skF&&hatched(skF,round?{cx:mx,cy:my,r:rad}:r,n.id,frameStroke);if(h)svg.append(h);}if(n.kind==='entity')svg.append(element('line',{x1:r.x,y1:r.y+34,x2:r.x+r.width,y2:r.y+34,stroke:T.frameStroke,'pointer-events':'none'}));
  const size=controlSize(Math.min(24,r.width/4));
  // The inside of the frame, 18 screen pixels wide, is the handle of a container: a press there starts a move, as a press on
  // a leaf does (ADR 0009, section 4). Top-level containers move the same way; their pins are in the view's frame. Hovering
  // the ring lights the frame, so the handle is visible.
  if(onNodeDragStart){
   const t=Math.min(Math.max(18/scale,8),r.width/2,r.height/2);
   // A rectangle has four strips along its sides; a disc has one ring of the same width inside its border.
   const zones=round?[{ring:true}]:[{x:r.x,y:r.y,width:r.width,height:t},{x:r.x,y:r.y+r.height-t,width:r.width,height:t},{x:r.x,y:r.y,width:t,height:r.height},{x:r.x+r.width-t,y:r.y,width:t,height:r.height}];
   for(const z of zones){
    const zone=z.ring?element('circle',{cx:mx,cy:my,r:Math.max(rad-t/2,1),fill:'none',stroke:'transparent','stroke-width':t,'pointer-events':'stroke',class:'lw-header','data-header-id':n.id,style:'cursor:move'})
     :element('rect',{...z,fill:'transparent',class:'lw-header','data-header-id':n.id,style:'cursor:move'});
    zone.onpointerdown=e=>onNodeDragStart(n,e);
    zone.onpointerenter=()=>frame.setAttribute('stroke',HOVER_STROKE);
    zone.onpointerleave=()=>frame.setAttribute('stroke',frameStroke);
    rings.push(zone);
   }
  }
  const title=element('text',round?{x:mx,y:my-rad+Math.min(34,rad*.3),'text-anchor':'middle',fill:look.text??T.title,'font-size':14,...lw,tabindex:0,role:'button',style:'cursor:pointer','data-container-id':n.id}:{x:onToggle?r.x+10+size:r.x+12,y:r.y+25,fill:look.text??T.title,'font-size':14,...lw,tabindex:0,role:'button',style:'cursor:pointer','data-container-id':n.id},(onToggle||round?'':'▾ ')+n.label.slice(0,55));title.onclick=e=>choose(n,e);
  // The header is the handle of a container: dragging it moves the container with its children (ADR 0009, section 4).
  if(onNodeDragStart)title.onpointerdown=e=>onNodeDragStart(n,e);title.onkeydown=e=>{if(e.key==='Enter')choose(n,e);};{const f=nodeFactor(n);if(f<1)title.setAttribute('opacity',round4(f));}if(textAt(14,true))top.push(title);
  if(onToggle)top.push(round?toggleControl(n,mx-on45-size/2,my-on45-size/2,size):toggleControl(n,r.x+6,r.y+6,size));
  if(onPin)top.push(round?pinControl(n,mx+on45-size/2,my-on45-size/2,size):pinControl(n,r.x+r.width-size-6,r.y+6,size));
  // The resize handle at the bottom-right corner: dragging it sets the container's minimum size (ADR 0010, decision 3).
  if(onResize){const handle=element('rect',{x:round?mx+on45-6:r.x+r.width-14,y:round?my+on45-6:r.y+r.height-14,width:12,height:12,rx:2,fill:T.control,class:'lw-resize','data-resize-id':n.id,style:'cursor:nwse-resize'});handle.onpointerdown=e=>{e.stopPropagation();onResize(n,e);};top.push(handle);}
  if(onReset)(sized.get(n.id)??[]).forEach((axis,index)=>top.push(round?resetControl(n,axis,mx-(index+1)*size-4,my+rad-size-10,size):resetControl(n,axis,r.x+r.width-(index+2)*size-12,r.y+6,size)));
 }
 // Provisional (ADR 0022 M4d): lanes inside containers, above each container's frame and below the hulls.
 for(const area of [...new Set(innerLanes.map(l=>l.area))])drawBands(innerLanes.filter(l=>l.area===area));
 // Provisional (ADR 0022): membership hulls, drawn after the container frames — whose fill would hide every hull inside
 // a container — and before routes and leaves, which stay on top. Outlines only, no fill: a hull crosses frames and other
 // hulls, and a fill would tint what it crosses. A hull takes no pointer events, because it is not a thing to select and
 // because a node under it must stay reachable. One hue per dimension, so two dimensions over the same nodes stay apart;
 // the group's name sits at the hull's topmost point, or at the next free place along its top or bottom when another name or a
 // container's title is there. Each dimension is drawn a step further in than the one before (less than the hull's padding
 // of 10, so it stays outside its members): outlines of two dimensions around the same nodes stay apart.
 if(hulls.length){
  const taken=[];
  for(const n of nodes.values())if(parents.has(n.id)){const r=absolute.get(n.id);taken.push({x:r.x+6,y:r.y+6,width:Math.min(r.width-12,40+8*String(n.label??'').length),height:24});}
  const labelSpot=(h,at)=>{
   const width=7*String(h.label??'').length+6,xs=h.points.map(p=>p.x),left=at.x+6,right=Math.max(...xs),bottom=Math.max(...h.points.map(p=>p.y));
   const free=s=>taken.every(t=>s.x>=t.x+t.width||t.x>=s.x+width||s.y-10>=t.y+t.height||t.y>=s.y+2);
   const along=[left];for(let x=left+12;x+width<=right&&along.length<40;x+=12)along.push(x);
   const spots=[at.y-5,bottom+12].flatMap(y=>along.map(x=>({x:y>at.y&&x===left?Math.min(...xs)+6:x,y})));
   const spot=spots.find(free)??[1,2,3,4].map(k=>({x:left,y:at.y-5-12*k})).find(free)??spots[0];
   taken.push({x:spot.x,y:spot.y-10,width,height:12});
   return spot;
  };
  for(const h of hulls){
   if(!(h.points?.length>=3))continue;
   const hue=hueOf(h.dimension),step=3*(membershipDimensions.indexOf(h.dimension)%3);
   const mid={x:(Math.min(...h.points.map(p=>p.x))+Math.max(...h.points.map(p=>p.x)))/2,y:(Math.min(...h.points.map(p=>p.y))+Math.max(...h.points.map(p=>p.y)))/2};
   const points=h.points.map(p=>`${p.x+step*Math.sign(mid.x-p.x)},${p.y+step*Math.sign(mid.y-p.y)}`).join(' ');
   const shape=element('polygon',{points,fill:'none',stroke:`hsl(${hue} 60% 62% / .8)`,'stroke-width':1.6,'stroke-dasharray':'6 4','pointer-events':'none',class:'lw-hull','data-hull-dimension':h.dimension,'data-hull-group':h.group});
   shape.append(element('title',{},`${h.dimensionLabel||h.dimension}: ${h.label}${(h.pieces??1)>1?` (piece ${(h.piece??0)+1} of ${h.pieces})`:''}${h.intruders?.length?` (${h.intruders.length} foreign inside)`:''}`));
   svg.append(shape);
   const at=h.points.reduce((a,b)=>b.y<a.y||(b.y===a.y&&b.x<a.x)?b:a);
   const spot=labelSpot(h,at);
   svg.append(element('text',{x:spot.x,y:spot.y,fill:`hsl(${hue} 55% 78%)`,'font-size':11,'pointer-events':'none',class:'lw-hull-label'},h.label));
  }
 }
 // The selected route is drawn above the others; the other routes are dimmed. A wide transparent line makes a thin route clickable.
 const active=scene.routes.find(r=>r.id===selectedRoute),endpoints=new Set(active?[active.source,active.target]:[]);
 // Leaves drawn as glyphs (a style's `glyph: 'dot'`): their routes run on to the dot's middle.
 const glyphs=new Map();
 for(const n of nodes.values())if(!parents.has(n.id)&&n.kind!=='attribute'&&!n.rows?.length&&!n.propertyLines?.length){const gl=glyphOf(looks.node(n),n.bounds);if(gl)glyphs.set(n.id,gl);}
 // A tick (a station on one line) or a pill (an interchange) stands across its lines.
 orientGlyphs(glyphs,scene);
 // Provisional (#770, `trunks`): the edges of a net are drawn as their tree, each line once (trunk and branches, in one look),
 // and the junctions as dots below. A net is drawn per edge instead (its routes are whole) when its edges differ in look, stand for
 // several edges, or end at a glyph.
 const byRoute=new Map(scene.routes.map(r=>[r.id,r])),netOf=new Map();
 for(const net of scene.nets??[]){const members=net.edges.map(m=>byRoute.get(m.edge)),sig=r=>{const l=looks.edge(r);return JSON.stringify([l.stroke,l.width,l.opacity,l.dash,l.arrow,l.arrowHead]);};
  if(members.every(r=>r&&(r.weight??1)===1&&(r.backWeight===undefined||r.backWeight===null)&&!r.members?.length&&!glyphs.has(r.source)&&!glyphs.has(r.target))&&new Set(members.map(sig)).size===1)for(const r of members)netOf.set(r.id,net);}
 for(const route of scene.routes){const weight=route.weight??1,isActive=route===active,dim=!!active&&!isActive;
  if(netOf.has(route.id)){if(onSelectRoute){const hit=element('polyline',{points:route.points.map(p=>`${p.x},${p.y}`).join(' '),fill:'none',stroke:'transparent','stroke-width':10,'pointer-events':'stroke',class:'route-hit','data-route-id':route.id});hit.onclick=()=>onSelectRoute(route.id);if(onHover){hit.onpointerenter=()=>onHover({edgeId:route.id});hit.onpointerleave=()=>onHover(null);}svg.append(hit);}continue;}
  // The engine's points already contain the arcs of a rounded route (crates/scene realize.rs); they are drawn as given.
  const drawn=routeToGlyphs(route.points,glyphs.get(route.source),glyphs.get(route.target)),points=drawn.map(p=>`${p.x},${p.y}`).join(' ');
  // A route that stands for collapsed content (communities) carries its edges in both directions: it grows wider and
  // more opaque with their number (logarithmically, so strong links stand out), and has an arrow at the start too when
  // some run back.
  const aggregated=route.backWeight!==undefined&&route.backWeight!==null,back=aggregated?route.backWeight:0,total=weight+back;
  const look=looks.edge(route);
  const width=look.width??(aggregated?Math.min(7,1+1.2*Math.log2(total+1)):Math.min(4,1.6+0.4*(weight-1)));
  const opacity=look.opacity??(aggregated?0.3+0.55*Math.min(1,Math.log2(total+1)/6):.75);
  const headName=look.arrow==='none'||flowMoves?null:arrowShapeOf(look.arrowHead),startName=look.arrow==='none'||flowMoves?null:look.arrowStart!==undefined?arrowShapeOf(look.arrowStart):back>0?headName:null;
  const cutEnd=headName&&trimFits(drawn,headName),cutStart=startName&&trimFits(drawn.slice().reverse(),startName),shown=cutEnd||cutStart?trimPoints(drawn,cutStart?trimOf(startName):0,cutEnd?trimOf(headName):0):drawn,shownPoints=shown===drawn?points:shown.map(p=>`${p.x},${p.y}`).join(' ');
  const skR=sketchOf(look);
  const line=element('polyline',{'data-route-id':route.id,points:skR?sketchPoints(shown,route.id,skR.roughness,!!look.dash):shownPoints,fill:'none',stroke:route.invalid||conflictedRoutes.has(route.id)?T.invalid:isActive?T.activeRoute:look.stroke??(hl&&routeLit(route)?routeInk:T.route),'stroke-width':lineMode?1:(look.width===undefined&&hl&&routeLit(route)&&strokes.route!==undefined?strokes.route:width)+(isActive?1.5:0),'stroke-opacity':dim?.2:isActive?1:opacity,...(look.dash?{'stroke-dasharray':look.dash}:flowOn?{'stroke-dasharray':flowOptions.dash??FLOW_DASH}:{}),...(flowMoves?flowAttributes({weight:total,speed:flowOptions.speed,dash:look.dash??flowOptions.dash}):{}),...(headName?{'marker-end':`url(#${markerFor(look.arrow,headName,cutEnd)})`}:{}),...(startName?{'marker-start':`url(#${markerFor(look.arrow,startName,cutStart)})`}:{}),'pointer-events':'none',...(skR?{...SKETCH_ATTRS,class:'lw-sketch'}:groupColours?SKETCH_ATTRS:{})});
  if(hl&&routeLit(route))glow(line);if(lineMode)line.setAttribute('vector-effect','non-scaling-stroke');{const f=routeFactor(route);if(f<1)line.setAttribute('opacity',round4(f));}
  if(look.count==='none'){}
  else if(aggregated&&total>1){line.append(element('title',{},`${weight} edge${weight===1?'':'s'} ${route.source} → ${route.target}${back?`, ${back} back`:''}`));const mid=route.points[Math.floor(route.points.length/2)];svg.append(element('text',{x:mid.x+6,y:mid.y-6,fill:T.text,'font-size':12,'pointer-events':'none'},back?`${weight} ⇄ ${back}`:String(weight)));}
  else if(weight>1){line.append(element('title',{},`${weight} bundled edges${route.members?.length?': '+route.members.join(', '):''}`));const mid=route.points[Math.floor(route.points.length/2)];svg.append(element('text',{x:mid.x+6,y:mid.y-6,fill:T.text,'font-size':12,'pointer-events':'none'},String(weight)));}
  svg.append(line);
  if(onSelectRoute){const hit=element('polyline',{points,fill:'none',stroke:'transparent','stroke-width':10,'pointer-events':'stroke',class:'route-hit','data-route-id':route.id});hit.onclick=()=>onSelectRoute(route.id);if(onHover){hit.onpointerenter=()=>onHover({edgeId:route.id});hit.onpointerleave=()=>onHover(null);}svg.append(hit);}
 }
  for(const net of new Set(netOf.values())){
   const look=looks.edge(byRoute.get(net.edges[0].edge)),skN=sketchOf(look),width=look.width??1.6,opacity=look.opacity??.75,headName=look.arrow==='none'?null:arrowShapeOf(look.arrowHead);
   const ids=new Set(net.edges.map(m=>m.edge)),dim=!!active&&!ids.has(active.id);
   // The branch each edge ends on (the trunk, -1, for an edge that ends where the trunk does) carries the arrow.
   const ends=new Set(net.edges.map(m=>m.branches.length?m.branches[m.branches.length-1]:-1));
   const part=(index,points,edges)=>{if(points.length<2)return;const isActive=!!active&&edges.includes(active.id),bad=edges.some(id=>{const r=byRoute.get(id);return r.invalid||conflictedRoutes.has(id);});
    const line=element('polyline',{'data-net':net.id,'data-net-part':index<0?'trunk':String(index),'data-route-ids':edges.join(' '),...(edges.length===1?{'data-route-id':edges[0]}:{}),points:(()=>{const shown=headName&&ends.has(index)&&trimFits(points,headName)?trimPoints(points,0,trimOf(headName)):points;return skN?sketchPoints(shown,`${net.id}:${index}`,skN.roughness,!!look.dash):shown.map(p=>`${p.x},${p.y}`).join(' ');})(),fill:'none',stroke:bad?T.invalid:isActive?T.activeRoute:look.stroke??(hl&&edges.some(id=>routeLit(byRoute.get(id)))?routeInk:T.route),'stroke-width':lineMode?1:(look.width===undefined&&hl&&edges.some(id=>routeLit(byRoute.get(id)))&&strokes.route!==undefined?strokes.route:width)+(isActive?1.5:0),'stroke-opacity':dim?.2:isActive?1:opacity,...(look.dash?{'stroke-dasharray':look.dash}:{}),...(headName&&ends.has(index)?{'marker-end':`url(#${markerFor(look.arrow,headName,trimFits(points,headName))})`}:{}),'pointer-events':'none','stroke-linejoin':'round',...(skN?{'stroke-linecap':'round',class:'lw-sketch'}:{})});
    if(lineMode)line.setAttribute('vector-effect','non-scaling-stroke');{const f=Math.max(...edges.map(id=>routeFactor(byRoute.get(id))));if(f<1)line.setAttribute('opacity',round4(f));}
    svg.append(line);};
   part(-1,net.trunk,[...ids]);
   net.branches.forEach((b,i)=>part(i,b.points,b.edges));
  }
  // Provisional: bus lines (a bus kept as a node of shape busLine in the source graph): a bar past the nodes it attaches, with
  // one tap per edge of the bus in the edge's direction. The bar answers to the bus's id as a node does (selection, trace),
  // each tap to its edge's id as a route does.
  for(const bus of scene.busLines??[]){const r=bus.bounds,flat=r.width>=r.height,cx=r.x+r.width/2,cy=r.y+r.height/2;
   for(const tap of bus.taps){const dim=!!active;svg.append(element('polyline',{'data-route-id':tap.edge,...(tap.edges?.length?{'data-route-ids':tap.edges.map(e=>e.id).join(' ')}:{}),points:tap.points.map(p=>`${p.x},${p.y}`).join(' '),fill:'none',stroke:T.route,'stroke-width':1.6,'stroke-opacity':dim?.2:.75,'marker-end':`url(#${markerId})`,'pointer-events':'none'}));}
   const g=element('g',{class:'node lw-bus-line',tabindex:0,role:'button','aria-label':bus.label,'data-node-id':bus.id});
   const shape=element('rect',{...r,rx:Math.min(r.width,r.height)/2,fill:bus.id===selected?T.selectedStroke:T.bus,stroke:bus.id===selected?T.selectedStroke:T.leafStroke});
   g.append(element('rect',{x:r.x-4,y:r.y-4,width:r.width+8,height:r.height+8,fill:'transparent',class:'lw-hit'}),shape);
   // The name beside the bar (above a flat one, right of a standing one), in the widest stretch that no tap reaches from
   // that side, so it does not sit on a tap.
   const at=busLabelAt(bus,flat);
   g.append(element('text',flat?{x:at,y:r.y-6,'text-anchor':'middle',fill:T.busText,'font-size':12,'pointer-events':'none'}:{x:r.x+r.width+14,y:at,'text-anchor':'middle',transform:`rotate(-90 ${r.x+r.width+14} ${at})`,fill:T.busText,'font-size':12,'pointer-events':'none'},bus.label.slice(0,40)));
   g.append(element('title',{},`${bus.id} · ${bus.taps.length} connection${bus.taps.length===1?'':'s'}`));
   const node={id:bus.id,label:bus.label,kind:bus.kind,shape:'busLine'};g.onclick=e=>choose(node,e);g.onkeydown=e=>{if(e.key==='Enter')choose(node,e);};
   g.onpointerenter=()=>{shape.setAttribute('stroke',HOVER_STROKE);onHover?.({nodeId:bus.id});};g.onpointerleave=()=>{shape.setAttribute('stroke',bus.id===selected?T.selectedStroke:T.leafStroke);onHover?.(null);};
   svg.append(g);}
  // Provisional (hubRefs): an edge of a hub drawn as a stub at its other end with the hub's name, as a wiring diagram
  // refers to another sheet; the stub answers to the edge's id as a route does (selection, trace).
  for(const ref of scene.hubRefs??[]){
   const line=element('polyline',{'data-route-id':ref.edge,points:ref.points.map(p=>`${p.x},${p.y}`).join(' '),fill:'none',stroke:T.route,'stroke-width':1.6,'stroke-opacity':active?.2:.85,'marker-end':`url(#${markerId})`,'pointer-events':'none'});
   line.append(element('title',{},`${ref.edge}: ${ref.outgoing?`${ref.node} → ${ref.text}`:`${ref.text} → ${ref.node}`}`));
   svg.append(line);
   const r=ref.label;
   svg.append(element('rect',{...r,rx:3,fill:T.hubFill,stroke:T.hubStroke,'stroke-width':0.8,'pointer-events':'none'}));
   svg.append(element('text',{x:r.x+4,y:r.y+r.height/2,'dominant-baseline':'middle',fill:T.busText,'font-size':10.5,'pointer-events':'none'},(ref.outgoing?'→ ':'← ')+ref.text.slice(0,32)));
  }
  // Provisional (#447, `appearance.openEnds`): the edges across the cut of a scope session, one dashed stub per node, direction and
  // kind of end, in the edge's direction (the arrow at the end of the points, a thick end point at the free end), with the count beside it.
  for(const end of scene.openEnds??[]){
   const g=element('g',{class:'lw-open-end','data-open-end':end.id,'pointer-events':onOpenEnd?'all':'none'});
   const free=end.direction==='out'?end.points[end.points.length-1]:end.points[0];
   // With `onOpenEnd(end, event)` a press on the stub (a wide invisible line along it) reports the end, so a host can expand there.
   if(onOpenEnd){
    g.append(element('polyline',{points:end.points.map(p=>`${p.x},${p.y}`).join(' '),fill:'none',stroke:'transparent','stroke-width':14,'pointer-events':'stroke',class:'lw-hit'}));
    g.setAttribute('role','button');g.setAttribute('tabindex','0');g.setAttribute('style','cursor:pointer');
    g.onclick=e=>onOpenEnd(end,e);
    g.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault?.();onOpenEnd(end,e);}};
   }
   g.append(element('polyline',{points:end.points.map(p=>`${p.x},${p.y}`).join(' '),fill:'none',stroke:T.route,'stroke-width':1.6,'stroke-dasharray':'4 3','stroke-opacity':active?.2:.85,'marker-end':`url(#${markerId})`}));
   g.append(element('circle',{cx:free.x,cy:free.y,r:3,fill:T.route,'fill-opacity':active?.2:.85}));
   if(end.count>1)g.append(element('text',{x:end.label.x+end.label.width/2,y:end.label.y+end.label.height/2,'text-anchor':'middle','dominant-baseline':'middle',fill:T.busText,'font-size':10.5},String(end.count)));
   const ends=end.farEnds.length?` ${end.direction==='out'?'→':'←'} ${end.farEnds.join(', ')}${end.farEndCount>end.farEnds.length?', …':''}`:'';
   g.append(element('title',{},`${end.count} edge${end.count===1?'':'s'} ${end.direction==='out'?'out of':'into'} ${end.node} across the scope's cut (${end.end==='stub'?'not loaded':end.end==='unresolved'?'unresolved':'no target'}; ${end.kinds.join(', ')})${ends}`));
   svg.append(g);
  }
  // Junctions of explicit buses: where the bus's lines branch (ADR 0005).
  for(const j of scene.junctions??[])svg.append(element('circle',{cx:j.x,cy:j.y,r:3.5,fill:T.junctionFill,stroke:T.junctionStroke,'stroke-width':1,'pointer-events':'none',class:'lw-junction'}));
  // The rings and the controls of the containers are drawn above the routes, so a route crossing a container's border does
  // not take the press meant for the border; the routes stay selectable everywhere else.
  for(const el of [...rings,...top])svg.append(el);
 for(const n of [...nodes.values()].filter(n=>!parents.has(n.id))){const r=absolute.get(n.id),g=element('g',{class:'node',tabindex:0,role:'button','aria-label':n.label,'data-node-id':n.id});
 // Provisional (#447, `openEnds: "all"`): a stub exists in the store and is not loaded; greyed, and the title says so.
 if(stubs.has(n.id)){g.setAttribute('class','node lw-stub');g.setAttribute('data-stub','true');g.setAttribute('opacity','.45');g.append(element('title',{},`${n.label} (not loaded)`));}
 {const why=hint(n.id);if(why)g.append(why);}
 // The outline is the engine's: a circle is the disc inscribed in its box, a rectangle is its box.
 const own=looks.node(n);
 const look={fill:n.id===selected?T.selectedFill:own.fill??T.leafFill,stroke:invalid.has(n.id)?T.invalid:n.id===selected?T.selectedStroke:own.stroke??(hl&&lit.has(n.id)?groupOf(n)??hl:T.leafStroke),...(own.strokeWidth??(hl&&lit.has(n.id)?strokes.node:undefined)!==undefined?{'stroke-width':own.strokeWidth??strokes.node}:{}),...(own.dash?{'stroke-dasharray':own.dash}:{})};
 // The hit area is at least 18 screen pixels, so a small node is as easy to press as a container's ring (ADR 0009).
 const hitW=Math.max(r.width,18/scale),hitH=Math.max(r.height,18/scale),cx=r.x+r.width/2,cy=r.y+r.height/2;
 // A circle node: its label is centred in the disc, and the pin control sits on the disc's upper right, not in the box corner.
 const round=(n.shape==='circle'||n.shape==='triangle'||n.shape==='polygon')&&n.kind!=='attribute'&&!n.rows?.length,rad=Math.min(r.width,r.height)/2;
 g.append(element('rect',{x:cx-hitW/2,y:cy-hitH/2,width:hitW,height:hitH,fill:'transparent',class:'lw-hit'}));
 // Entity-relationship notation: an attribute is a row of text in its entity; relationships are labelled edges.
 const attribute=n.kind==='attribute';
 const glyph=glyphs.get(n.id);
 // Provisional (#771): a triangle or polygon is drawn as its outline, the points the engine puts its ports on.
 const outline=attribute||glyph?null:outlineOf({...n,bounds:r}),skL=attribute||glyph?null:sketchOf(own);
 const shape=skL?sketched(skL,n.shape==='circle'?'circle':outline?'polygon':'rect',n.shape==='circle'?{cx,cy,r:Math.min(r.width,r.height)/2}:outline?{points:outline}:{rect:r,radius:radiusOf(own,r,7)},n.id,look)
  :attribute?element('rect',{...r,rx:4,fill:'transparent',stroke:'transparent'})
  :glyph?.kind==='pill'?element('rect',{x:glyph.cx-glyph.length/2,y:glyph.cy-glyph.thickness/2,width:glyph.length,height:glyph.thickness,rx:glyph.thickness/2,transform:`rotate(${Math.round(Math.atan2(glyph.ny,glyph.nx)*180/Math.PI*1e6)/1e6} ${glyph.cx} ${glyph.cy})`,...look,'stroke-width':glyph.width})
  :glyph?.kind==='tick'?element('line',{x1:glyph.cx,y1:glyph.cy,x2:glyph.x2,y2:glyph.y2,stroke:look.stroke,'stroke-width':glyph.width,'stroke-linecap':'butt'})
  :glyph?element('circle',{cx:glyph.cx,cy:glyph.cy,r:glyph.r,...look})
  :n.shape==='circle'?element('circle',{cx,cy,r:Math.min(r.width,r.height)/2,...look}):outline?element('polygon',{points:outline.map(p=>`${p.x},${p.y}`).join(' '),...look}):element('rect',{...r,rx:radiusOf(own,r,7),...look});
 g.append(shape);if(hl&&lit.has(n.id)&&!glyph&&!attribute)glow(shape);
 // Provisional (#1007): `ring` on a circle node: a second disc in the stroke's colour, `ring` units inside the outline (a final state).
 if(n.shape==='circle'&&own.ring>0&&!glyph&&!attribute&&!skL)g.append(element('circle',{cx,cy,r:Math.max(0,Math.min(r.width,r.height)/2-(own.strokeWidth??1)/2-own.ring),fill:look.stroke,stroke:'none','pointer-events':'none'}));
 if(lineMode&&!attribute&&glyph?.kind!=='tick'){shape.setAttribute('fill','none');if(!glyph)hairline(shape);}
 // Provisional (partly shown containers): a rest (`rest:<container>`, kind `rest`) holds the children a container does not show; its outline is dashed, so that it reads as "more here".
 if(n.kind==='rest'&&!outline&&glyph?.kind!=='tick')shape.setAttribute('stroke-dasharray','6 4');
 {const h=skL&&!outline&&hatched(skL,n.shape==='circle'?{cx,cy,r:Math.min(r.width,r.height)/2}:r,n.id,look.stroke);if(h)g.append(h);}
 g.onpointerenter=()=>{shape.setAttribute('stroke',HOVER_STROKE);onHover?.({nodeId:n.id});};
 g.onpointerleave=()=>{shape.setAttribute('stroke',attribute?'transparent':look.stroke);onHover?.(null);};if(pinned.has(n.id)){g.setAttribute('data-pinned-id',n.id);if(!onPin){const pin=element('circle',{cx:round?cx+rad*.62:r.x+r.width-10,cy:round?cy-rad*.62:r.y+10,r:4,fill:T.pin,'pointer-events':'none'});pin.append(element('title',{},'Pinned: layout keeps this position'));g.append(pin);}}
 const size=controlSize(Math.min(r.height*.5,r.width/5,24)),toggled=onToggle&&collapsed.has(n.id);
 // A glyph's name stands outside it, right of and below the dot.
 // A tick's or a pill's name beyond its tip or end.
 if(glyph?.kind==='tick'||glyph?.kind==='pill'){if(textAt(12))g.append(element('text',{x:glyph.labelX,y:glyph.labelY,'text-anchor':glyph.align==='left'?'start':glyph.align==='right'?'end':'middle','dominant-baseline':glyph.baseline==='middle'?'middle':glyph.baseline==='top'?'text-before-edge':'text-after-edge',fill:own.text??T.text,'font-size':12,'pointer-events':'none'},n.label.slice(0,32)));}
 else if(glyph){if(textAt(12))g.append(element('text',{x:glyph.labelX,y:glyph.labelY,fill:own.text??T.text,'font-size':12,'pointer-events':'none'},n.label.slice(0,32)));}
 else if(!n.rows?.length&&textAt(13)){
  // The label is cut by the room the box leaves (6 to 10 units of padding each side, a toggle's width), measured with the caller's metric.
  const full=(collapsed.has(n.id)&&!onToggle?'▸ ':'')+n.label,room=(round?2*rad:r.width)-16-(toggled&&!round?size-2:0),shown=fitLabel(full,room,13,labelWidth);
  const lt=element('text',round?{x:cx,y:n.propertyLines?.length?cy-Math.min(r.height,50+n.propertyLines.length*16)/2+26:cy+5,'text-anchor':'middle',fill:own.text??T.text,'font-size':13,...lw,'pointer-events':'none'}:{x:toggled?r.x+8+size:r.x+10,y:n.kind==='attribute'?r.y+r.height/2+5:r.y+(n.propertyLines?.length?26:32),fill:own.text??T.text,'font-size':13,...lw},shown);
  if(shown!==full)lt.append(element('title',{},full));
  g.append(lt);
 }
 propertyLines(g,n,own.text??T.row);
 if(toggled)g.append(toggleControl(n,r.x+4,r.y+(r.height-size)/2,size));
 // Rows of a node (ADR 0011): the engine gives each row its rectangle; the viewer draws the text inside it. The first row
// is the title, a rule separates it from the others.
if(n.rows?.length){
  n.rows.forEach((row,i)=>{const b=row.bounds,t=element('text',{x:b.x+6,y:b.y+b.height/2+5,fill:i===0?own.text??T.text:T.row,'font-size':i===0?14:13,'font-weight':i===0?'600':'400',...(row.id?.startsWith('arqlet:property:')?{}:{'pointer-events':'none'})},row.label);if(row.id?.startsWith('arqlet:property:'))t.append(element('title',{},row.label));if(textAt(i===0?14:13))g.append(t);});
  // Provisional (#1150): the first row of a compartment (or the header row of a folded one) carries a fold marker, `▾` open and
  // `▸` folded; with `onCompartment(nodeId, compartment, folded, event)` a click on it asks the host to fold or unfold.
  {const seen=new Set();for(const row of n.rows){if(!row.compartment||seen.has(row.compartment))continue;seen.add(row.compartment);const b=row.bounds,m=element('text',{x:b.x+b.width-14,y:b.y+b.height/2+5,'font-size':13,fill:T.row,class:'lw-compartment-marker','data-compartment-node':n.id,'data-compartment':row.compartment,'data-folded':row.folded?'true':'false','pointer-events':onCompartment?'all':'none',...(onCompartment?{style:'cursor:pointer',role:'button',tabindex:0,'aria-label':`${row.folded?'Unfold':'Fold'} ${row.compartment} of ${n.label}`}:{})},row.folded?'▸':'▾');if(onCompartment)m.onclick=e=>{e.stopPropagation();onCompartment(n.id,row.compartment,!!row.folded,e);};g.append(m);}}
  const t=n.rows[0].bounds;
  if(n.rows.length>1)g.append(element('line',{x1:r.x,y1:t.y+t.height+2,x2:r.x+r.width,y2:t.y+t.height+2,stroke:T.frameStroke,'pointer-events':'none'}));
}
if(onPin&&n.kind!=='attribute')g.append(glyph?pinControl(n,glyph.cx+glyph.r,glyph.cy-glyph.r-size,size):pinControl(n,round?cx+rad*.62-size/2:r.x+r.width-size-4,round?cy-rad*.62-size/2:r.y+4,size));g.append(element('title',{},n.id));const select=e=>choose(n,e);g.onclick=select;g.onkeydown=e=>{if(e.key==='Enter')select(e);};if(onNodeDragStart&&!parents.has(n.id))g.onpointerdown=e=>onNodeDragStart(n,e);if(active&&!endpoints.has(n.id))g.setAttribute('opacity','.4');{const f=nodeFactor(n);if(f<1)g.setAttribute('opacity',round4(f*(active&&!endpoints.has(n.id)?.4:stubs.has(n.id)?.45:1)));}svg.append(g);}
 // Provisional (ADR 0022 §3, M2b): marks of the groups too scattered for hulls. A dot at the bottom right of the member's
 // box (the pin is at the top right, a container's resize handle in the corner itself), in its dimension's hue, after the nodes so that it sits on them; several marks on one box step to the left.
 // Like hulls, marks take no pointer events: the node under them stays reachable.
 const markCount=new Map();
 for(const m of marks){
  const r=absolute.get(m.node);if(!r)continue;
  const k=markCount.get(m.node)??0;markCount.set(m.node,k+1);
  const hue=hueOf(m.dimension),radius=4;
  const dot=element('circle',{cx:r.x+r.width-radius-2-(parents.has(m.node)?14:0)-k*(2*radius+2),cy:r.y+r.height-radius-2,r:radius,fill:`hsl(${hue} 65% 58%)`,stroke:T.frameFill,'stroke-width':1,'pointer-events':'none',class:'lw-mark','data-mark-dimension':m.dimension,'data-mark-group':m.group,'data-mark-node':m.node});
  dot.append(element('title',{},`${m.dimensionLabel||m.dimension}: ${m.label}${m.ownBox?' (moved out of this box)':''}`));
  svg.append(dot);
 }
 // A glyph's ports are not marked: its lines run on to the dot.
 for(const port of (scene.showPorts?scene.ports:[]).filter(p=>!glyphs.has(p.nodeId))){// A collapsed container's port keeps its declared id and side; `standsFor` names the member ports a lifted end stands for (#769).
  const stands=port.standsFor?.length?port.standsFor:null;
  // A declared port no edge is bound to (#772) has no edge and no end: hollow.
  const unbound=!port.edgeId&&!port.endpoint;
  const dot=element('circle',unbound?{'data-port-id':port.id,class:'lw-port-unbound',...(stands?{'data-stands-for':stands.join(' ')}:{}),cx:port.position.x,cy:port.position.y,r:3.5,fill:T.frameFill,stroke:T.portTarget,'stroke-width':1.5,'pointer-events':'none'}:{'data-port-id':port.id,...(stands?{'data-stands-for':stands.join(' ')}:{}),cx:port.position.x,cy:port.position.y,r:3,fill:port.endpoint==='source'?T.portSource:T.portTarget,stroke:T.frameFill,'stroke-width':1,'pointer-events':'none'});dot.append(element('title',{},`${port.id} · ${port.side}${unbound?' (no edge)':''}${stands?` · stands for ${stands.join(', ')}`:''}${onPortDragStart?' (drag along the border to place it)':''}`));svg.append(dot);
  // A port can be dragged along the border of its node: a larger invisible circle gives it a target that is easy to hit.
  if(onPortDragStart){const hit=element('circle',{'data-port-hit':port.id,cx:port.position.x,cy:port.position.y,r:Math.min(9/Math.max(scale||1,.0001),6),fill:'transparent','pointer-events':'all',style:'cursor:grab'});hit.onpointerdown=e=>{e.stopPropagation();onPortDragStart(port,e);};svg.append(hit);}}
 for(const crossing of scene.crossings){const mark=element('rect',{x:crossing.position.x-3,y:crossing.position.y-3,width:6,height:6,fill:T.crossing,'pointer-events':'none'});mark.append(element('title',{},`${crossing.edgeId} → ${crossing.containerId}`));svg.append(mark);}
 for(const label of scene.labels){
  if(!textAt(12))continue;
  const r=label.bounds,lines=String(label.text).split('\n');
  // The text of a node (#772) lies in the node's box, which the engine made large enough: no box of its own, every line drawn whole.
  const node=label.kind==='node';
  // The name of a block outside its box (#1138): drawn where the engine kept the room free, centred, without a box of its own.
  if(label.kind==='name'){const t=element('text',{'text-anchor':'middle','dominant-baseline':'middle',fill:T.text,'font-size':12,'pointer-events':'none',class:'lw-node-name','data-label-id':label.id});lines.forEach((line,i)=>t.append(element('tspan',{x:r.x+r.width/2,y:r.y+r.height/2+(i-(lines.length-1)/2)*15},line)));svg.append(t);continue;}
  // An edge label that asks for an anchor is tied to the route by a leader from the anchor to the nearest point of the label's box.
  if(label.anchor){const ax=Math.min(Math.max(label.anchor.x,r.x),r.x+r.width),ay=Math.min(Math.max(label.anchor.y,r.y),r.y+r.height);svg.append(element('line',{x1:label.anchor.x,y1:label.anchor.y,x2:ax,y2:ay,stroke:T.labelText,'stroke-width':.75,'stroke-dasharray':'2 2',opacity:.6,'pointer-events':'none',class:'lw-label-leader','data-label-id':label.id}));}
  if(!node){const box=element('rect',{...r,rx:3,fill:T.labelFill,'pointer-events':onLabelDragStart?'all':'none','data-label-id':label.id,...(onLabelDragStart?{style:'cursor:grab'}:{})});if(onLabelDragStart)box.onpointerdown=e=>{e.stopPropagation();onLabelDragStart(label,e);};svg.append(box);}
  const attrs={fill:node?T.row:T.labelText,'font-size':12,'pointer-events':'none',...(node?{class:'lw-node-text','data-label-id':label.id}:{})};
  if(lines.length===1&&!node)svg.append(element('text',{x:r.x+4,y:r.y+r.height/2,'dominant-baseline':'middle',...attrs},label.text));
  else{const t=element('text',{x:r.x+4,y:r.y+r.height/2,'dominant-baseline':'middle',...attrs});lines.forEach((line,i)=>t.append(element('tspan',{x:r.x+4,y:r.y+r.height/2+(i-(lines.length-1)/2)*15},line)));svg.append(t);}
 }
}

// Provisional (bus lines): where along a bar its name goes: the middle of the widest stretch between the taps that reach
// the bar from the name's side (above a flat bar, right of a standing one), the bar's middle when none does.
// Provisional (#713): without a metric from the caller a character is 7 units wide (13 px text), so a default box (180) fits 23.
const DEFAULT_LABEL_WIDTH=text=>7*Array.from(text).length;
/** `text` if `measure(text,fontSize)` fits `room`, else its longest prefix that fits with an ellipsis (`…` alone when none does). */
function fitLabel(text,room,fontSize,measure){
 if(measure(text,fontSize)<=room)return text;
 const letters=Array.from(text);let n=letters.length-1;
 while(n>0&&measure(letters.slice(0,n).join('')+'…',fontSize)>room)n--;
 return letters.slice(0,n).join('')+'…';
}
function busLabelAt(bus,flat){
 const r=bus.bounds,lo=flat?r.x:r.y,hi=flat?r.x+r.width:r.y+r.height;
 const cuts=[];
 for(const tap of bus.taps)for(const p of tap.points){
  // A point beyond the bar on the name's side belongs to a tap from that side; it cuts the bar where it meets it.
  const beyond=flat?p.y<r.y-0.5:p.x>r.x+r.width+0.5;
  if(beyond)cuts.push(flat?p.x:p.y);
 }
 if(!cuts.length)return (lo+hi)/2;
 const marks=[lo,...cuts.filter(c=>c>lo&&c<hi).sort((a,b)=>a-b),hi];
 let best=[lo,hi],width=-1;
 for(let i=1;i<marks.length;i++)if(marks[i]-marks[i-1]>width){width=marks[i]-marks[i-1];best=[marks[i-1],marks[i]];}
 return (best[0]+best[1])/2;
}

// Provisional (path cut-out): marks a trace on a drawn scene. The routes and nodes of the path are drawn in amber and
// stronger; the other routes recede. With `fade`, every node is the fainter the farther it is from the path (`distance`,
// hops through the drawn edges; nodes the path cannot reach are faintest). Only attributes change, not the geometry.
function applyTrace(root,{nodes=[],routes=[],distance={},fade=false}={},TRACE_COLOUR='#ffc861'){
 const onNode=new Set(nodes),onRoute=new Set(routes);
 const hops=id=>distance instanceof Map?distance.get(id):distance[id];
 const faint=id=>{if(!fade||onNode.has(id))return 1;const d=hops(id);return d===undefined?0.12:Math.max(0.15,1-0.3*d);};
 const all=selector=>typeof root.querySelectorAll==='function'?[...root.querySelectorAll(selector)]:[];
 for(const line of all('polyline[data-route-id]')){
  if(line.getAttribute('class')==='route-hit')continue;
  const id=line.getAttribute('data-route-id');
  // A drawn tap that stands for several edges (#883) is on the path when any of them is.
  const ids=line.getAttribute('data-route-ids');
  if(onRoute.has(id)||(ids&&ids.split(' ').some(e=>onRoute.has(e)))){line.setAttribute('stroke',TRACE_COLOUR);line.setAttribute('stroke-opacity','1');line.setAttribute('stroke-width',String(Number(line.getAttribute('stroke-width')??2)+1.5));}
  else line.setAttribute('stroke-opacity',String(fade?0.08:0.25));
 }
 for(const g of all('g[data-node-id]')){
  const id=g.getAttribute('data-node-id');
  if(onNode.has(id)){const shape=g.querySelector('rect:not(.lw-hit), circle, ellipse, path, polygon');shape?.setAttribute('stroke',TRACE_COLOUR);shape?.setAttribute('stroke-width','2.5');}
  g.setAttribute('opacity',String(faint(id)));
 }
 for(const frame of all('[data-container-id]')){
  const id=frame.getAttribute('data-container-id');
  if(onNode.has(id)){frame.setAttribute('stroke',TRACE_COLOUR);frame.setAttribute('stroke-width','2.5');}
  frame.setAttribute('opacity',String(faint(id)));
 }
}
