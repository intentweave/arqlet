// The view ABI of the WASM engine (sources, views, view cache), called directly: engine-client has no wrapper for it yet.
// Provisional (ADR 0033). Every call takes and answers JSON text; one module is one store, on one thread.
import {readFileSync} from 'node:fs';

const wasmFile = new URL('../../packages/engine-client/arqlet.wasm', import.meta.url);

export async function openViewEngine(bytes = readFileSync(wasmFile)) {
  const {instance} = await WebAssembly.instantiate(bytes, {env: {lw_now: () => performance.now(), lw_publish: () => {}}});
  const api = instance.exports;
  const decoder = new TextDecoder();
  const read = packed => {
    const out = Number(packed & 0xffffffffn), len = Number(packed >> 32n);
    try {
      return JSON.parse(decoder.decode(new Uint8Array(api.memory.buffer, out, len)));
    } finally {
      if (out) api.lw_free(out, len);
    }
  };
  const call = (value, invoke) => {
    const encoded = new TextEncoder().encode(JSON.stringify(value));
    const ptr = api.lw_alloc(encoded.length);
    try {
      new Uint8Array(api.memory.buffer, ptr, encoded.length).set(encoded);
      return read(invoke(ptr, encoded.length));
    } finally {
      api.lw_free(ptr, encoded.length);
    }
  };
  return {
    openSource: graph => call({graph}, (p, n) => api.lw_source_open(p, n)),
    write: (source, request) => call(request, (p, n) => api.lw_source_run(source, p, n)),
    cache: (source, request) => call(request, (p, n) => api.lw_cache_run(source, p, n)),
    stats: () => read(api.lw_cache_stats()),
  };
}
