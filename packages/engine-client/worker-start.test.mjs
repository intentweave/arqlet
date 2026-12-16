import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, existsSync} from 'node:fs';

// worker.js run in Node: `self`, `fetch` and `WebAssembly.compileStreaming` are replaced (#879). Needs a built engine.
const shipped = new URL('./arqlet.wasm', import.meta.url);
const built = ['release', 'fast'].map(p => new URL(`../../target/wasm32-unknown-unknown/${p}/arqlet_wasm.wasm`, import.meta.url)).find(existsSync);
const wasm = existsSync(shipped) ? shipped : built;
const bytes = wasm ? readFileSync(wasm) : null;

// Loads a fresh copy of worker.js against a server that answers with `contentType`; returns what it posted.
let copy = 0;
async function startWorker(contentType) {
  const posted = [];
  const calls = {streaming: 0, buffer: 0};
  const realCompile = WebAssembly.compileStreaming;
  const realFetch = globalThis.fetch;
  globalThis.fetch = async url => {
    assert.equal(String(url), 'http://host/engine.wasm');
    return {ok: true, headers: new Headers({'content-type': contentType}), bytes, arrayBuffer: async function () { calls.buffer++; return this.bytes; }};
  };
  WebAssembly.compileStreaming = async response => { calls.streaming++; return WebAssembly.compile(response.bytes); };
  globalThis.self = {location: {href: 'http://host/worker.js?wasm=http%3A%2F%2Fhost%2Fengine.wasm'}, postMessage: m => posted.push(m)};
  await import(`./worker.js?copy=${++copy}`);
  const restore = () => { globalThis.fetch = realFetch; WebAssembly.compileStreaming = realCompile; };
  return {posted, calls, self: globalThis.self, restore};
}

for (const [contentType, streaming] of [['application/wasm', true], ['application/octet-stream', false]]) {
  test(`worker.js posts ready with a start time before the first answer (${streaming ? 'streaming compile' : 'buffer fallback'})`, {skip: !bytes}, async () => {
    const w = await startWorker(contentType);
    try {
      w.self.onmessage({data: {requestId: 1, request: {op: 'optionDefaults'}}});
      await new Promise(resolve => { const t = setInterval(() => { if (w.posted.length >= 2) { clearInterval(t); resolve(); } }, 5); });
      const [ready, answer] = w.posted;
      assert.equal(ready.ready, true);
      assert.equal(typeof ready.startMs, 'number');
      assert.ok(ready.startMs >= 0);
      assert.equal(ready.streaming, streaming);
      assert.equal(ready.requestId, undefined);
      assert.equal(answer.requestId, 1);
      assert.equal(answer.ok, true);
      assert.deepEqual(w.calls, streaming ? {streaming: 1, buffer: 0} : {streaming: 0, buffer: 1});
    } finally { w.restore(); }
  });
}
