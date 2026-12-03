// The engine of the example, through `@arqlet/node`: the native module (async, on libuv's pool) or its WASM fallback, which
// answer the same (`ARQLET_ENGINE=native|wasm`, default auto). Provisional (ADR 0033). One store per engine.
import {loadEngine} from '../../packages/node/index.js';

export async function openViewEngine({engine = process.env.ARQLET_ENGINE || 'auto'} = {}) {
  const run = await loadEngine({engine});
  const sources = new Map();
  let next = 0;
  return {
    kind: run.kind,
    async openSource(graph) {
      const source = await run.openSource(graph);
      sources.set(++next, source);
      return {ok: true, source: next, ...source.info};
    },
    write: async (id, request) => sources.get(id).write(request),
    cache: async (id, request) => sources.get(id).cache(request),
    stats: async () => run.cacheStats(),
  };
}
