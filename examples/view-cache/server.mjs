// A stateless HTTP host over the view cache (ADR 0033 step 4, #368; example, provisional).
//
//   node examples/view-cache/server.mjs GRAPH.json [--id orders] [--port 8780]
//
// `QUERY /sources/<id>/view` (or `POST`, the same request: proxies and CDNs support QUERY unevenly) takes the cache request as
// its body: `{descriptor}` or `{limit, options}` or `{viewKey}` or `{leaseToken}`, an optional `request` (an operation on the
// view) and an optional `lease: {ttlMs}`. The server keeps no state per client; the answer names `viewKey`, `sourceRevision` and
// `cache.hit`. 404 means "unknown view/lease": send the descriptor. 409 means stale: the descriptor names a revision the source
// has left. Any process can answer any request (it loads the source from the same file); routing by source id only raises hits.
// `POST /sources/<id>/write` applies a source write (`patch`) to this process's source; it exists to show a new revision.
import http from 'node:http';
import {readFileSync} from 'node:fs';
import {openViewEngine} from './engine.mjs';

export async function createViewServer({graphs, now = () => Date.now(), engine, engineKind} = {}) {
  engine ??= await openViewEngine(engineKind ? {engine: engineKind} : {});
  const handles = new Map();
  for (const [name, graph] of Object.entries(graphs)) {
    const opened = await engine.openSource(graph);
    if (!opened.ok) throw Error(`source ${name}: ${opened.error}`);
    handles.set(name, opened.source);
  }
  const body = req => new Promise((resolve, reject) => {
    const chunks = [];
    req.on('data', c => chunks.push(c)).on('end', () => resolve(Buffer.concat(chunks).toString())).on('error', reject);
  });
  const send = (res, status, value) => {
    const text = JSON.stringify(value);
    res.writeHead(status, {'content-type': 'application/json', 'content-length': Buffer.byteLength(text)});
    res.end(text);
  };
  const server = http.createServer(async (req, res) => {
    try {
      const url = new URL(req.url, 'http://x');
      const parts = url.pathname.split('/').filter(Boolean);
      if (req.method === 'GET' && url.pathname === '/stats') return send(res, 200, await engine.stats());
      const source = handles.get(parts[1]);
      if (parts[0] !== 'sources' || source === undefined) return send(res, 404, {ok: false, error: 'unknown source'});
      if (req.method === 'POST' && parts[2] === 'write') return send(res, 200, await engine.write(source, JSON.parse(await body(req))));
      if ((req.method === 'QUERY' || req.method === 'POST') && parts[2] === 'view') {
        // The host's clock: the engine reads none.
        const answer = await engine.cache(source, {...JSON.parse(await body(req)), now: now()});
        return send(res, answer.ok ? 200 : answer.unknown ? 404 : answer.stale ? 409 : 400, answer);
      }
      return send(res, 404, {ok: false, error: 'unknown route'});
    } catch (error) {
      return send(res, 400, {ok: false, error: String(error.message ?? error)});
    }
  });
  return {server, engine, sources: handles};
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const args = process.argv.slice(2);
  const option = (name, fallback) => (args.includes(name) ? args[args.indexOf(name) + 1] : fallback);
  const file = args.find(a => !a.startsWith('--') && a !== option('--id') && a !== option('--port'));
  if (!file) throw Error('usage: server.mjs GRAPH.json [--id NAME] [--port N]');
  const {server} = await createViewServer({graphs: {[option('--id', 'graph')]: JSON.parse(readFileSync(file, 'utf8'))}});
  server.listen(Number(option('--port', 8780)), '127.0.0.1', () => console.log(`listening on ${server.address().port}`));
}
