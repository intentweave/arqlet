import {inputGraph} from './gen.mjs';
// usage: node mkreq.mjs KEY [json]  -> import request on stdout; json: {options: {...}, graph: {...}} merged into the request
const g = inputGraph(process.argv[2]);
const extra = process.argv[3] ? JSON.parse(process.argv[3]) : {};
Object.assign(g, extra.graph ?? {});
process.stdout.write(JSON.stringify({op: 'import', graph: g, scene: false, limit: g.nodes.length, timings: true, ...(extra.options ? {options: extra.options} : {})}));
