// Import graph and size budgets of the viewer's entries (#1131). The package has no root entry; every host imports a
// subpath, so the check is per entry: the optional style modules must stay out of the static closure of the renderers.
import test from 'node:test';
import assert from 'node:assert/strict';
import {closureOf, sizeOf, bundledSize, entries} from './size-report.mjs';

const OPTIONAL = ['bubble-hulls.js', 'bundle.js', 'liquid.js', 'findings.js', 'cause-effect.js', 'hover-path.js'];
// Entries that may import an optional module: cause-effect uses findings (its own subpath).
const MAY = {'cause-effect.js': ['findings.js', 'cause-effect.js']};

test('optional style modules are reachable only through their own subpath', () => {
  for (const e of entries()) {
    const allowed = new Set([...(MAY[e] ?? []), ...(OPTIONAL.includes(e) ? [e] : [])]);
    const leaked = closureOf(e).filter((f) => OPTIONAL.includes(f) && !allowed.has(f));
    assert.deepEqual(leaked, [], `${e} imports ${leaked.join(', ')} statically`);
  }
});

test('every optional module has a subpath export', () => {
  for (const f of OPTIONAL) assert.ok(entries().includes(f), f);
});

// Budgets: raw and gzip of the sources (no minifier) of the entry and its static imports, and the same of the entry bundled and
// minified by esbuild (#1166), a little above the numbers of 0.21 development (benchmarks/results/viewer-size-1131-20261223.md and
// viewer-size-1166-20261223.md). Raise them only with a reason.
const BUDGET = {
  'svg.js': [122_000, 41_000, 57_500, 20_800],
  'react-flow.js': [42_000, 15_200, 17_700, 6_900],
  'scene-view.js': [221_000, 70_500, 108_000, 39_000],
  'zoom-viewer.js': [366_000, 114_000, 159_000, 59_000],
  'text.js': [11_200, 4_500, 5_600, 2_700],
  'overview-svg.js': [172_000, 55_500, 58_500, 23_800],
};
for (const [file, [raw, gzip, minRaw, minGzip]] of Object.entries(BUDGET)) {
  test(`${file} stays within its size budget`, () => {
    const s = sizeOf(closureOf(file));
    assert.ok(s.raw <= raw, `${file}: ${s.raw} raw bytes over ${raw}`);
    assert.ok(s.gzip <= gzip, `${file}: ${s.gzip} gzip bytes over ${gzip}`);
    const m = bundledSize(file);
    assert.ok(m.raw <= minRaw, `${file}: ${m.raw} bundled and minified bytes over ${minRaw}`);
    assert.ok(m.gzip <= minGzip, `${file}: ${m.gzip} bundled, minified and gzip bytes over ${minGzip}`);
  });
}
