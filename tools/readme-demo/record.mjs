// Real WASM session + SVG viewer, captured in headless Chrome. No npm dependencies.
import {createServer} from 'node:http';
import {readFile, mkdir, writeFile, mkdtemp} from 'node:fs/promises';
import {spawn} from 'node:child_process';
import {join, resolve, extname, sep} from 'node:path';
import {tmpdir} from 'node:os';
import {fileURLToPath} from 'node:url';
import {connect} from '../../apps/playground/browser-checks/cdp.mjs';
const root=fileURLToPath(new URL('../../',import.meta.url));
const wasm=process.env.ARQLET_DEMO_WASM??join(root,'target/wasm32-unknown-unknown/release/arqlet_wasm.wasm');
const chromePath=process.env.CHROME??'/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const out=process.env.OUT??await mkdtemp(join(tmpdir(),'arqlet-readme-demo-'));
await mkdir(out,{recursive:true});
const server=createServer(async(req,res)=>{try{
 const pathname=decodeURIComponent(new URL(req.url,'http://localhost').pathname);
 const path=pathname==='/engine.wasm'?wasm:resolve(root,'.'+pathname);
 if(path!==wasm&&!path.startsWith(root.replace(/\/$/,'')+sep)){res.writeHead(403);res.end();return;}
 const body=await readFile(path);res.setHeader('Content-Type',({'.html':'text/html','.js':'text/javascript','.wasm':'application/wasm'})[extname(path)]??'application/octet-stream');res.end(body);
}catch{res.writeHead(404);res.end();}});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const port=server.address().port;
const profile=await mkdtemp(join(tmpdir(),'arqlet-demo-chrome-'));
const chrome=spawn(chromePath,['--headless=new','--remote-debugging-port=0',`--user-data-dir=${profile}`,'--hide-scrollbars','--window-size=1000,640','about:blank'],{stdio:'ignore'});
let page;
try{
 let debugPort;
 for(let i=0;i<100;i++){try{debugPort=Number((await readFile(join(profile,'DevToolsActivePort'),'utf8')).split('\n')[0]);break;}catch{await new Promise(r=>setTimeout(r,100));}}
 if(!debugPort)throw Error('Chrome did not start');
 page=await connect(debugPort);
 await page.send('Page.enable');
 await page.send('Emulation.setDeviceMetricsOverride',{width:1000,height:640,deviceScaleFactor:1,mobile:false});
 await page.send('Page.navigate',{url:`http://127.0.0.1:${port}/tools/readme-demo/index.html`});
 await page.waitFor('window.demoReady===true','demo import',60000);
 const steps=['close','open','trace','close'];
 for(let i=0;i<steps.length;i++){
  const name=steps[i];
  await page.evaluate('window.demoStep=null');
  const p=await page.evaluate(`(()=>{const r=document.getElementById('${name}').getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2}})()`);
  await page.mouse('mousePressed',p.x,p.y);await page.mouse('mouseReleased',p.x,p.y);
  await page.waitFor(`window.demoStep==='${name}' && !window.demoError`,name);
  await page.sleep(300);
  const state=await page.evaluate(`({nodes:document.querySelectorAll('#graph g.node').length,error:window.demoError??null})`);
  if(state.error||state.nodes!==([4,6,6,4][i]))throw Error(JSON.stringify(state));
  const shot=await page.send('Page.captureScreenshot',{format:'png'});
  await writeFile(join(out,`${i}.png`),Buffer.from(shot.data,'base64'));
  console.log(name,JSON.stringify(state));
 }
 await writeFile(join(out,'provenance.json'),JSON.stringify({steps,width:1000,height:640,wasm,recordedAt:new Date().toISOString()},null,2)+'\n');
 console.log('Frames:',out);
}finally{page?.close();chrome.kill();server.close();}
