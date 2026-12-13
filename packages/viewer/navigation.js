/** Scroll-based navigation; zoom keeps the world point under the pointer fixed. */
export function zoomAnchor(scroll, anchor, oldScale, newScale) {
 return (scroll + anchor) * newScale / oldScale - anchor;
}
/**
 * Options (all optional; with none the behaviour is the original: every wheel turn zooms, a drag pans):
 * `wheel: 'modifier'` zooms only on a wheel with ctrl or meta (how browsers report a touchpad pinch) and leaves a plain wheel to the
 * viewport's own scrolling, so a two-finger scroll pans; `limits: [min, max]` of the scale; `keys: true` adds `+`, `-`, `0` (zoom, reset)
 * and the arrow keys (pan) while the focus is inside the viewport; `gestures: true` adds Safari's `gesturestart`/`gesturechange` pinch;
 * `skip(target)` returns true for a press that must not start a pan (a focusable box or header).
 */
export function bindNavigation(viewport, getScale, setScale, options={}) {
 const {wheel='always',limits=[.02,4],keys=false,gestures=false,skip}=options;
 const zoomTo=(next,clientX,clientY)=>{
  const rect=viewport.getBoundingClientRect(),old=getScale();
  next=Math.max(limits[0],Math.min(limits[1],next));
  const x=zoomAnchor(viewport.scrollLeft,clientX-rect.left,old,next);
  const y=zoomAnchor(viewport.scrollTop,clientY-rect.top,old,next);
  setScale(next);viewport.scrollLeft=x;viewport.scrollTop=y;
 };
 viewport.addEventListener('wheel', e => {
  if(wheel==='modifier'&&!e.ctrlKey&&!e.metaKey)return;
  e.preventDefault();
  zoomTo(getScale()*Math.exp(-e.deltaY*(wheel==='modifier'?.01:.002)),e.clientX,e.clientY);
 },{passive:false});
 if(gestures){
  let start=1;
  viewport.addEventListener('gesturestart',e=>{e.preventDefault();start=getScale();});
  viewport.addEventListener('gesturechange',e=>{e.preventDefault();zoomTo(start*e.scale,e.clientX,e.clientY);});
 }
 if(keys)viewport.addEventListener('keydown',e=>{
  if(e.ctrlKey||e.metaKey||e.altKey)return;
  const rect=viewport.getBoundingClientRect(),cx=rect.left+rect.width/2,cy=rect.top+rect.height/2,step=48;
  if(e.key==='+'||e.key==='=')zoomTo(getScale()*1.25,cx,cy);
  else if(e.key==='-'||e.key==='_')zoomTo(getScale()/1.25,cx,cy);
  else if(e.key==='0')zoomTo(1,cx,cy);
  else if(e.key==='ArrowLeft')viewport.scrollLeft-=step;
  else if(e.key==='ArrowRight')viewport.scrollLeft+=step;
  else if(e.key==='ArrowUp')viewport.scrollTop-=step;
  else if(e.key==='ArrowDown')viewport.scrollTop+=step;
  else return;
  e.preventDefault();e.stopPropagation();
 });
 let drag=null,moved=false;
 viewport.addEventListener('pointerdown',e=>{
  // A press that an element has claimed (for example a node drag) belongs to that element, not to a pan.
  if(e.defaultPrevented||(e.button!==0&&e.button!==1)||skip?.(e.target))return;
  drag={id:e.pointerId,x:e.clientX,y:e.clientY,left:viewport.scrollLeft,top:viewport.scrollTop};moved=false;
 });
 viewport.addEventListener('pointermove',e=>{
  if(!drag||e.pointerId!==drag.id)return;
  const dx=e.clientX-drag.x,dy=e.clientY-drag.y;
  if(!moved&&Math.hypot(dx,dy)<4)return;
  moved=true;viewport.setPointerCapture(e.pointerId);
  viewport.scrollLeft=drag.left-dx;viewport.scrollTop=drag.top-dy;e.preventDefault();
 });
 for(const event of ['pointerup','pointercancel','lostpointercapture'])viewport.addEventListener(event,()=>{drag=null;});
 viewport.addEventListener('click',e=>{if(moved){e.preventDefault();e.stopImmediatePropagation();moved=false;}},true);
}
