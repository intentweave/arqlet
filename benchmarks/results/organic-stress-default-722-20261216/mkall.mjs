// node mkall.mjs OUTDIR [optionsJSON]: writes one import request per organic view
import {readFileSync, writeFileSync, mkdirSync, existsSync} from 'node:fs';
import {graph} from '../organic-comparison-722-20261216/gen.mjs';
const [out, optJson] = process.argv.slice(2);
const options = optJson ? JSON.parse(optJson) : undefined;
mkdirSync(out, {recursive: true});
const R = process.env.ARQLET_ROOT + '/';
const imports = [['aspects-1-advisor',200,40,1],['aspects-2-workplace',200,110,2],['aspects-3-awards',200,220,3],['aspects-4-works',200,380,4],['aspects-8-all',200,506,8],['dense-200n-1000e',200,1000,8],['dense-200n-2000e',200,2000,8],['dense-500n-1500e',500,1500,8]];
const put = (name, g, limit) => writeFileSync(`${out}/${name}.json`, JSON.stringify({op:'import', graph:g, scene:false, ...(process.env.TIMINGS?{timings:true}:{}), limit: limit ?? g.nodes.length, ...(options?{options}:{})}));
for (const [n,a,b,c] of imports) put('imp-'+n, process.env.STRAIGHT ? {...graph(a,b,c), defaultRouting:'straight'} : graph(a,b,c));
const ds = ['organic-25','organic-50','organic-100','organic-200','organic-300','vehicle-buses-organic','vehicle-buses','vehicle-metro','vehicle-trunk','vehicle-zonal','petri-net','petri-net-shapes','mixed-large','mixed-layouts','nested-tree-radial','cloud-architecture','activity-order','deployment-cluster','state-order','state-tcp','workflow-dag','arqlet-pipeline','org-chart','uml-class','er-diagram','bpmn-pools','network-vlan','can-bus','metro-map','fixed-ports','tree-25','tree-50','tree-100','self-loops'];
for (const d of ds) {
  const f = R+'benchmarks/datasets/'+d+'.json';
  if (!existsSync(f)) { console.error('missing', d); continue; }
  const g = JSON.parse(readFileSync(f,'utf8'));
  put('ds-'+d, g, Math.min(g.nodes.length, 400));
  put('org-'+d, {...g, defaultStrategy:'organic'}, Math.min(g.nodes.length, 400));
}
