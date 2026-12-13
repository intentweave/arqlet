// A small static server for the built folder, to look at the page locally: `node apps/demo/serve.mjs [port]` (default 8766,
// loopback only). It serves `.wasm` as application/wasm and sets no cross-origin isolation headers (the page needs none).
// Not a deployment tool. Provisional.
import {createServer} from 'node:http';
import {readFile} from 'node:fs/promises';
import {extname, join, normalize} from 'node:path';

const dist = join(import.meta.dirname, 'generated');
const types = {'.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json',
  '.wasm': 'application/wasm', '.md': 'text/plain; charset=utf-8'};
const port = Number(process.argv[2] ?? 8766);
createServer(async (request, response) => {
  let path;
  try { path = normalize(decodeURIComponent(new URL(request.url, 'http://x').pathname)).replace(/^([/\\])+/, '') || 'index.html'; } catch { response.writeHead(400).end(); return; }
  if (path.startsWith('..')) { response.writeHead(403).end(); return; }
  try {
    const body = await readFile(join(dist, path));
    response.writeHead(200, {'Content-Type': types[extname(path)] ?? 'application/octet-stream'}).end(body);
  } catch {
    response.writeHead(404).end('not found');
  }
}).listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}/`));
