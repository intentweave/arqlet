#!/usr/bin/env node
// Warm start (#305, step 1): size and time of a stored snapshot compressed with Node's zlib (gzip, brotli, zstd), and what
// JSON.parse of it costs in a JS host. Reads the snapshots `warm_start.py` left under target/warm-start.
//
//   node benchmarks/scaling/warm_start_compress.mjs OUT.jsonl SIZE...
//
// One row per (size, variant, codec, level, repetition): bytes, compress and decompress milliseconds, the 1-minute load.
import {readFileSync, appendFileSync} from 'node:fs';
import {loadavg} from 'node:os';
import zlib from 'node:zlib';

const [out, ...sizes] = process.argv.slice(2);
const reps = Number(process.env.REPS ?? 3);
const dir = new URL('../../target/warm-start/', import.meta.url);
const ms = t0 => Math.round(Number(process.hrtime.bigint() - t0) / 1e6);
const codecs = [
  ['gzip', 6, b => zlib.gzipSync(b, {level: 6}), zlib.gunzipSync],
  ['gzip', 9, b => zlib.gzipSync(b, {level: 9}), zlib.gunzipSync],
  ['brotli', 5, b => zlib.brotliCompressSync(b, {params: {[zlib.constants.BROTLI_PARAM_QUALITY]: 5, [zlib.constants.BROTLI_PARAM_SIZE_HINT]: b.length}}), zlib.brotliDecompressSync],
  ['brotli', 8, b => zlib.brotliCompressSync(b, {params: {[zlib.constants.BROTLI_PARAM_QUALITY]: 8, [zlib.constants.BROTLI_PARAM_SIZE_HINT]: b.length}}), zlib.brotliDecompressSync],
];
if (typeof zlib.zstdCompressSync === 'function') {
  for (const level of [3, 10]) {
    codecs.push(['zstd', level, b => zlib.zstdCompressSync(b, {params: {[zlib.constants.ZSTD_c_compressionLevel]: level}}), zlib.zstdDecompressSync]);
  }
}
const write = row => { appendFileSync(out, JSON.stringify(row) + '\n'); console.log(JSON.stringify(row)); };
write({node: process.version, platform: `${process.platform}-${process.arch}`, zstd: typeof zlib.zstdCompressSync === 'function', reps});
for (const size of sizes) {
  for (const variant of ['whole', 'lean']) {
    const raw = readFileSync(new URL(`${size}.${variant}.json`, dir));
    for (let rep = 0; rep < reps; rep++) {
      let t0 = process.hrtime.bigint();
      JSON.parse(raw.toString('utf8'));
      write({size: Number(size), variant, codec: 'json-parse', rawBytes: raw.length, parseMs: ms(t0), load: loadavg().map(x => +x.toFixed(2)), rep});
    }
    for (const [codec, level, compress, decompress] of codecs) {
      for (let rep = 0; rep < reps; rep++) {
        const load = loadavg().map(x => +x.toFixed(2));
        let t0 = process.hrtime.bigint();
        const packed = compress(raw);
        const compressMs = ms(t0);
        t0 = process.hrtime.bigint();
        const back = decompress(packed);
        const decompressMs = ms(t0);
        if (!back.equals(raw)) throw Error(`${codec} ${level}: round trip differs`);
        write({size: Number(size), variant, codec, level, rawBytes: raw.length, bytes: packed.length, compressMs, decompressMs, load, rep});
      }
    }
  }
}
