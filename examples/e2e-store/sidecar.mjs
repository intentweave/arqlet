// The store as a sidecar process of the playground backend (#837 acceptance 5, ADR 0042, provisional): `server.py --store GRAPH.json` starts it and
// forwards the demand rounds of a scope session to it, so that in the split and the backend-only mode the blocks come from SQL, not from `referenceBlocks`.
// One JSON object per line on stdin, one answer per line on stdout; nothing else is written to stdout. The store is in memory, loaded from the file at start.
//   {op: 'info'}                                 -> {ok: true, revision, nodes, edges, resolvedEdges}     (what the page compares with its graph)
//   {op: 'blocks', demands, revision?}           -> the adapter's answer (`{ok: true, revision, blocks}`, or `{ok: false, error: 'stale', storeRevision}`)
// Plain Node 24 (`node:sqlite`), no dependencies. Run: node examples/e2e-store/sidecar.mjs GRAPH.json
import {readFileSync} from 'node:fs';
import {createInterface} from 'node:readline';
import {GraphStore} from './store.mjs';
import {createAdapter} from './adapter.mjs';

const graph = JSON.parse(readFileSync(process.argv[2], 'utf8'));
const nodes = graph.nodes.map(({id, kind, label, parentId = null}) => ({id, kind, label: label ?? id, parentId}));
const edges = graph.edges.map(({id, kind, source, target, weight}) => ({id, kind, source, target: target ?? null, ...(weight === undefined ? {} : {weight})}));
const store = new GraphStore().load({nodes, edges});
const adapter = createAdapter(store);

const ids = new Set(nodes.map(n => n.id));
const resolvedEdges = edges.filter(e => e.target !== null && ids.has(e.source) && ids.has(e.target)).length; // the engine's graph has only these

const answer = request => {
  if (request?.op === 'info') return {ok: true, revision: store.revision(), nodes: nodes.length, edges: edges.length, resolvedEdges};
  if (request?.op === 'blocks' && Array.isArray(request.demands)) return adapter.answer(request.demands, request.revision === undefined ? {} : {revision: request.revision});
  return {ok: false, error: 'Unsupported store request'};
};

for await (const line of createInterface({input: process.stdin})) {
  let reply;
  try { reply = answer(JSON.parse(line)); } catch (error) { reply = {ok: false, error: `Store failed: ${error.message}`}; }
  process.stdout.write(JSON.stringify(reply) + '\n');
}
