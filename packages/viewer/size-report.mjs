// Size report of @arqlet/viewer (#1131, provisional): per subpath export, the module and its static import closure,
// raw and gzip bytes of the sources as shipped (no minifier, no bundler: the sum of the files, and the gzip of their
// concatenation in sorted order). Deterministic. `node packages/viewer/size-report.mjs [--markdown]`.
import {readFileSync} from 'node:fs';
import {gzipSync} from 'node:zlib';
import {dirname, join} from 'node:path';
import {fileURLToPath} from 'node:url';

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

/** The subpath exports of package.json, as file names. */
export function entries() {
  const pkg = JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));
  return Object.keys(pkg.exports).map((k) => k.replace(/^\.\//, '')).sort();
}

export function report() {
  return entries().map((file) => {
    const closure = closureOf(file);
    return {file, own: sizeOf([file]), closure: closure.length, total: sizeOf(closure), files: closure};
  });
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const rows = report();
  if (process.argv.includes('--markdown')) {
    console.log('| entry | own raw | own gzip | files | closure raw | closure gzip |\n|---|---:|---:|---:|---:|---:|');
    for (const r of rows) console.log(`| ${r.file} | ${r.own.raw} | ${r.own.gzip} | ${r.closure} | ${r.total.raw} | ${r.total.gzip} |`);
  } else {
    for (const r of rows) console.log(`${r.file.padEnd(22)} own ${String(r.own.raw).padStart(6)} / ${String(r.own.gzip).padStart(5)}  closure(${r.closure}) ${String(r.total.raw).padStart(6)} / ${String(r.total.gzip).padStart(5)}`);
  }
}
