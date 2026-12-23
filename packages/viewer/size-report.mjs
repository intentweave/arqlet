// Size report of @arqlet/viewer (#1131, provisional): per subpath export, the module and its static import closure,
// raw and gzip bytes of the sources as shipped (no minifier, no bundler: the sum of the files, and the gzip of their
// concatenation in sorted order), and per entry the bundle a host would ship: esbuild (a build-only dependency, #1166), bundled and
// minified in memory (esm, es2022), raw and gzip. The package itself is published unminified. Deterministic.
// `node packages/viewer/size-report.mjs [--markdown]`.
import {readFileSync} from 'node:fs';
import {gzipSync} from 'node:zlib';
import {dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';
import {buildSync} from 'esbuild';

const dir = dirname(fileURLToPath(import.meta.url));
const IMPORT = /^\s*(?:import|export)\b[^'"`;]*?\bfrom\s*['"](\.[^'"]+)['"]|^\s*import\s*['"](\.[^'"]+)['"]/gm;

/** Files a module imports statically (relative specifiers only; `import()` is lazy and not followed). */
export function importsOf(file) {
  const src = readFileSync(join(dir, file), 'utf8');
  const out = [];
  for (const m of src.matchAll(IMPORT)) out.push((m[1] ?? m[2]).replace(/^\.\//, ''));
  return out;
}

/** The module and everything it imports statically, sorted. */
export function closureOf(file) {
  const seen = new Set();
  const walk = (f) => { if (!seen.has(f)) { seen.add(f); importsOf(f).forEach(walk); } };
  walk(file);
  return [...seen].sort();
}

export function sizeOf(files) {
  const parts = files.map((f) => readFileSync(join(dir, f)));
  const all = Buffer.concat(parts);
  return {raw: all.length, gzip: gzipSync(all, {level: 9}).length};
}

/** The entry bundled with everything it imports and minified (in memory), as a host's bundler would ship it. */
export function bundledSize(file) {
  const {outputFiles} = buildSync({entryPoints: [join(dir, file)], bundle: true, minify: true, format: 'esm', target: 'es2022', legalComments: 'none',
    write: false, outdir: join(dir, 'out'), logLevel: 'silent'});
  const bytes = Buffer.concat(outputFiles.map((f) => f.contents));
  return {raw: bytes.length, gzip: gzipSync(bytes, {level: 9}).length};
}

/** The subpath exports of package.json, as file names. */
export function entries() {
  const pkg = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
  return Object.keys(pkg.exports).map((k) => k.replace(/^\.\//, '')).sort();
}

export function report() {
  return entries().map((file) => {
    const closure = closureOf(file);
    return {file, own: sizeOf([file]), closure: closure.length, total: sizeOf(closure), min: bundledSize(file), files: closure};
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const rows = report();
  if (process.argv.includes('--markdown')) {
    console.log('| entry | own raw | own gzip | files | closure raw | closure gzip | bundled + minified | + gzip |\n|---|---:|---:|---:|---:|---:|---:|---:|');
    for (const r of rows) console.log(`| ${r.file} | ${r.own.raw} | ${r.own.gzip} | ${r.closure} | ${r.total.raw} | ${r.total.gzip} | ${r.min.raw} | ${r.min.gzip} |`);
  } else {
    for (const r of rows) console.log(`${r.file.padEnd(22)} own ${String(r.own.raw).padStart(6)} / ${String(r.own.gzip).padStart(5)}  closure(${r.closure}) ${String(r.total.raw).padStart(6)} / ${String(r.total.gzip).padStart(5)}  min ${String(r.min.raw).padStart(6)} / ${String(r.min.gzip).padStart(5)}`);
  }
}
