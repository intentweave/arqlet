#!/usr/bin/env node
// Node and WASM twin of `crates/runtime/examples/warm_start.rs` (#591, ADR 0046 stage 0). One process runs one step, cold.
//
//   node benchmarks/warm-start.mjs node|wasm import|export|load|baseline|export-binary|load-binary DIR [props]
//
// `node` is the native addon (`node packages/node/build.mjs --profile release`), `wasm` the engine module in this process
// (`cargo build -p arqlet-wasm --target wasm32-unknown-unknown --release --locked`). DIR holds `graph.json`, `payload.json`
// and, after the native `export` step, `snapshot[-props].json` and `content.json`. Every request is a text the step builds from
// those files; the clock covers the engine call alone (for WASM also the copy in and out, reported apart). The addon takes a
// JavaScript string, so a request above V8's string limit (2^29 - 24 = 536,870,888 characters, 512 MiB) cannot be sent: the
// step then prints `{"error": "stringTooLong"}` and exits 0 (a finding, not a failure). `baseline` reads the files and
// instantiates the engine without a call, for the process-level instruction count of `/usr/bin/time -l`.
// MiB = 2^20 bytes throughout.
import {readFileSync, writeFileSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {loadavg} from 'node:os';
import {join} from 'node:path';
import {pathToFileURL} from 'node:url';

const root = join(import.meta.dirname, '..');
const [engineName, step, dir, variant] = process.argv.slice(2);
const props = variant === 'props';
const suffix = props ? '-props' : '';
const mib = n => Math.round((n / 1048576) * 10) / 10;
const round = x => Math.round(x * 10) / 10;
const read = name => readFileSync(join(dir, name));
const emit = o => console.log(JSON.stringify({platform: engineName, step, props, load: round(loadavg()[0]), ...o}));

// Request pieces as buffers (no JavaScript string until the addon needs one).
const parts = (...p) => Buffer.concat(p.map(x => (typeof x === 'string' ? Buffer.from(x) : x)));
const importRequest = () => parts('{"op":"import","graph":', read('graph.json'), ',"limit":10000,"options":{"levelOfDetail":{"depth":0}},"layout":"defer","scene":false}');
const payloadRequest = () => parts('{"op":"payload","set":', read('payload.json'), ',"layout":"defer","scene":false}');
const marker = Buffer.from(',"ok":true,"snapshot":');
const loadRequest = () => {
  const answer = read(`snapshot${suffix}.json`);
  const at = answer.indexOf(marker);
  const body = answer.subarray(at + marker.length, answer.length - 1);
  return props ? parts('{"op":"load","snapshot":', body, ',"content":', read('content.json'), '}') : parts('{"op":"load","snapshot":', body, '}');
};

// An engine with one call that takes a request buffer and answers a buffer.
async function engine() {
  if (engineName === 'node') {
    const {loadNativeEngine} = await import(pathToFileURL(join(root, 'packages/node/index.js')).href);
    const run = loadNativeEngine();
    const session = await run.openSession();
    return {
      call: async request => {
        let text;
        try {
          text = request.toString('utf8');
        } catch (e) {
          if (e.code === 'ERR_STRING_TOO_LONG') return null;
          throw e;
        }
        if (text.length >= 536870888) return null;
        const t = performance.now();
        const answer = await session.text(text);
        return {ms: performance.now() - t, answer: Buffer.from(answer)};
      },
      // ADR 0046 stage 1: a request with a file beside it; answers the JSON text and the file.
      framed: async (json, bytes) => {
        const t = performance.now();
        const r = await session.framed(JSON.parse(json), bytes);
        return {ms: performance.now() - t, answer: Buffer.from(JSON.stringify(r.answer)), bytes: r.bytes};
      },
    };
  }
  const wasm = readFileSync(process.env.WARM_START_WASM ?? join(root, 'target/wasm32-unknown-unknown/release/arqlet_wasm.wasm'));
  const {instance} = await WebAssembly.instantiate(wasm, {env: {lw_now: () => performance.now(), lw_publish: () => {}}});
  const api = instance.exports;
  const id = api.lw_session_open();
  // Experiment of #615: WARM_START_PREGROW_MIB=n grows the linear memory by one block before the step (alloc, then free: dlmalloc
  // keeps the block), to tell the cost of many `memory.grow` calls from the cost of the bytes.
  const pregrow = Number(process.env.WARM_START_PREGROW_MIB || 0) * 1048576;
  if (pregrow) api.lw_free(api.lw_alloc(pregrow), pregrow);
  return {
    memory: () => api.memory.buffer.byteLength,
    // Only in a module built with the local grow statistics of #615 (see the results file): [grows, pages, bigGrows, bigPages,
    // reallocGrows, bigAllocs, bigReallocs].
    grow: api.lw_grow_stats && (() => [0, 1, 2, 3, 4, 5, 6].map(i => Number(api.lw_grow_stats(i)))),
    call: async request => {
      const t0 = performance.now();
      const ptr = api.lw_alloc(request.length);
      new Uint8Array(api.memory.buffer, ptr, request.length).set(request);
      const t1 = performance.now();
      const result = api.lw_session_run(id, ptr, request.length);
      const t2 = performance.now();
      const out = Number(result & 0xffffffffn);
      const len = Number(result >> 32n);
      const answer = Buffer.from(new Uint8Array(api.memory.buffer, out, len));
      api.lw_free(ptr, request.length);
      api.lw_free(out, len);
      const t3 = performance.now();
      return {ms: t2 - t1, copyInMs: t1 - t0, copyOutMs: t3 - t2, answer};
    },
    // ADR 0046 stage 1: the same through `lw_session_run_framed` (a frame each way); the file comes back as a copy.
    framed: async (json, bytes) => {
      const j = Buffer.from(json);
      const at = Math.ceil((4 + j.length) / 8) * 8;
      const total = at + (bytes ? bytes.length : 0);
      const t0 = performance.now();
      const ptr = api.lw_alloc(total);
      const view = new Uint8Array(api.memory.buffer, ptr, total);
      new DataView(api.memory.buffer, ptr, 4).setUint32(0, j.length, true);
      view.set(j, 4);
      if (bytes) view.set(bytes, at);
      const t1 = performance.now();
      const result = api.lw_session_run_framed(id, ptr, total);
      const t2 = performance.now();
      const out = Number(result & 0xffffffffn);
      const len = Number(result >> 32n);
      const frame = new Uint8Array(api.memory.buffer, out, len);
      const jl = new DataView(api.memory.buffer, out, 4).getUint32(0, true);
      const answer = Buffer.from(frame.subarray(4, 4 + jl));
      const from = Math.ceil((4 + jl) / 8) * 8;
      const file = len > from ? Buffer.from(frame.subarray(from)) : undefined;
      api.lw_free(ptr, total);
      api.lw_free(out, len);
      return {ms: t2 - t1, copyInMs: t1 - t0, copyOutMs: performance.now() - t2, answer, bytes: file};
    },
  };
}

const ok = a => {
  if (!a.answer.includes('"ok":true') && !a.answer.includes('"snapshot"')) throw Error(a.answer.subarray(0, 300).toString());
};
async function timed(name, e, request, extra = {}) {
  const cpu0 = process.cpuUsage();
  const r = await e.call(request);
  if (!r) {
    emit({what: name, error: 'stringTooLong', requestMiB: mib(request.length), limitChars: 536870888});
    return null;
  }
  ok(r);
  const cpu = process.cpuUsage(cpu0);
  emit({what: name, ms: round(r.ms), copyInMs: r.copyInMs && round(r.copyInMs), copyOutMs: r.copyOutMs && round(r.copyOutMs),
    cpuMs: round((cpu.user + cpu.system) / 1000), answerMiB: mib(r.answer.length), answerSha256: createHash('sha256').update(r.answer).digest('hex').slice(0, 16), requestMiB: mib(request.length),
    wasmMemoryMiB: e.memory && mib(e.memory()), grow: e.grow?.(), maxRssMiB: mib(process.resourceUsage().maxRSS * 1024), ...extra});
  return r;
}

// A framed step: the answer's JSON and the file beside it.
async function framedStep(name, e, json, bytes, extra = {}) {
  const cpu0 = process.cpuUsage();
  const r = await e.framed(json, bytes);
  ok(r);
  const cpu = process.cpuUsage(cpu0);
  emit({what: name, ms: round(r.ms), copyInMs: r.copyInMs && round(r.copyInMs), copyOutMs: r.copyOutMs && round(r.copyOutMs),
    cpuMs: round((cpu.user + cpu.system) / 1000), fileMiB: r.bytes && mib(r.bytes.length),
    fileSha256: r.bytes && createHash('sha256').update(r.bytes).digest('hex').slice(0, 16),
    wasmMemoryMiB: e.memory && mib(e.memory()), maxRssMiB: mib(process.resourceUsage().maxRSS * 1024), ...extra});
  return r;
}

const e = await engine();
// `WARM_START_WASM=path` runs another build of the module (before and after comparisons, #615).
try {
  if (step === 'baseline') {
    const request = loadRequest();
    emit({what: 'baseline', requestMiB: mib(request.length), importMiB: mib(importRequest().length)});
  } else if (step === 'import') {
    const request = importRequest();
    await timed('import', e, request);
    if (props) await timed('payload', e, payloadRequest());
  } else if (step === 'export') {
    await timed('import', e, importRequest());
    if (props) await timed('payload', e, payloadRequest());
    const r = await timed('export', e, Buffer.from('{"op":"export"}'));
    if (r) emit({what: 'exportAnswer', bytes: r.answer.length, sha256: createHash('sha256').update(r.answer).digest('hex').slice(0, 16)});
    if (props) {
      const c = await timed('content', e, Buffer.from('{"op":"content"}'));
      if (c) emit({what: 'contentAnswer', bytes: c.answer.length, sha256: createHash('sha256').update(c.answer).digest('hex').slice(0, 16)});
    }
  } else if (step === 'export-binary') {
    await timed('import', e, importRequest());
    if (props) await timed('payload', e, payloadRequest());
    const r = await framedStep('export-binary', e, JSON.stringify({op: 'export', format: 'binary', ...(props ? {content: true} : {})}));
    writeFileSync(join(dir, `snapshot${suffix}.arqb`), r.bytes);
  } else if (step === 'import-binary') {
    // ADR 0046 stage 2: the graph file beside the same request as `import` (`graph-binary` of the native example writes it).
    await framedStep('import-binary', e, '{"op":"import","bytes":true,"limit":10000,"options":{"levelOfDetail":{"depth":0}},"layout":"defer","scene":false}', read('graph.arqb'));
  } else if (step === 'load-binary') {
    await framedStep('load-binary', e, '{"op":"load","bytes":true}', read(`snapshot${suffix}.arqb`));
  } else if (step === 'load') {
    await timed('load', e, loadRequest());
  } else {
    throw Error('usage: warm-start.mjs node|wasm import|export|load|baseline DIR [props]');
  }
} catch (error) {
  emit({what: step, error: String(error?.message ?? error).slice(0, 300), wasmMemoryMiB: e.memory && mib(e.memory())});
}
