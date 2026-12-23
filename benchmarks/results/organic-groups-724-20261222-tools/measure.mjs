import {spawnSync} from 'node:child_process';
import {readFileSync} from 'node:fs';
export const run=r=>{const o=spawnSync('target/fast/layout-command',[],{input:JSON.stringify(r),encoding:'utf8',maxBuffer:1<<30});return JSON.parse(o.stdout);};
const segX=(p,q,r,s)=>{const d=(q.x-p.x)*(s.y-r.y)-(q.y-p.y)*(s.x-r.x);if(Math.abs(d)<1e-9)return false;const t=((r.x-p.x)*(s.y-r.y)-(r.y-p.y)*(s.x-r.x))/d,u=((r.x-p.x)*(q.y-p.y)-(r.y-p.y)*(q.x-p.x))/d;return t>1e-6&&t<1-1e-6&&u>1e-6&&u<1-1e-6;};
const segBox=(p,q,b)=>{let t0=0,t1=1;const dx=q.x-p.x,dy=q.y-p.y;for(const [pp,qq] of [[-dx,p.x-b.x-1],[dx,b.x+b.width-1-p.x],[-dy,p.y-b.y-1],[dy,b.y+b.height-1-p.y]]){if(pp===0){if(qq<0)return false;}else{const r=qq/pp;if(pp<0){if(r>t1)return false;if(r>t0)t0=r;}else{if(r<t0)return false;if(r<t1)t1=r;}}}return t1>t0;};
export function measure(scene,{groupOf=null}={}){
  const byId=new Map(scene.nodes.map(n=>[n.id,n]));
  const anc=id=>{const out=new Set();let c=byId.get(id);while(c){out.add(c.id);c=c.parentId?byId.get(c.parentId):null;}return out;};
  const isContainer=new Set(scene.nodes.filter(n=>scene.nodes.some(m=>m.parentId===n.id)).map(n=>n.id));
  let hits=0,bends=0,cross=0,missing=0;
  const segs=[];
  for(const r of scene.routes){const P=r.points;if(!P||P.length<2){missing++;continue;}bends+=Math.max(0,P.length-2);
    const skip=new Set([...anc(r.source),...anc(r.target)]);
    for(const n of scene.nodes){if(skip.has(n.id)||isContainer.has(n.id))continue;if(n.bounds.width<=0)continue;
      if(P.some((p,i)=>i&&segBox(P[i-1],p,n.bounds))){hits++;}}
    for(let i=1;i<P.length;i++)segs.push([r.id,P[i-1],P[i]]);}
  for(let i=0;i<segs.length;i++)for(let j=i+1;j<segs.length;j++){if(segs[i][0]!==segs[j][0]&&segX(segs[i][1],segs[i][2],segs[j][1],segs[j][2]))cross++;}
  // containment
  let outside=0;for(const n of scene.nodes){if(!n.parentId)continue;const p=byId.get(n.parentId),b=n.bounds,q=p.bounds;if(b.x<q.x-0.5||b.y<q.y-0.5||b.x+b.width>q.x+q.width+0.5||b.y+b.height>q.y+q.height+0.5)outside++;}
  let x0=1e18,y0=1e18,x1=-1e18,y1=-1e18;for(const n of scene.nodes){if(n.parentId)continue;const b=n.bounds;x0=Math.min(x0,b.x);y0=Math.min(y0,b.y);x1=Math.max(x1,b.x+b.width);y1=Math.max(y1,b.y+b.height);}
  return {hits,crossings:cross,bends,area:Math.round((x1-x0)*(y1-y0)),outside,routesMissing:missing,routes:scene.routes.length,invalidRoutes:scene.routes.filter(r=>r.invalid).length};
}
export function go(graph,strategy,options,label){
  const g=JSON.parse(JSON.stringify(graph));if(strategy)g.defaultStrategy=strategy;
  const t=process.hrtime.bigint();const a=run({op:'import',graph:g,limit:5000,options});const ms=Number(process.hrtime.bigint()-t)/1e6;
  if(!a.ok)return {label,error:a.error};
  const s=run({op:'scene',snapshot:a.snapshot}).scene;
  return {label,importMs:Math.round(ms),...measure(s),containers:s.nodes.filter(n=>n.kind==='membership').length};
}
