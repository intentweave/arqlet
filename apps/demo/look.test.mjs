// Tests of the page's look (look.js, ADR 0047 section 9.8): tones alternate and the dark choice flips them, every section has a sheet,
// and the contrast of the sheets' ink, of the muted text (a mix of ink and surface, as demo.css makes it) and of the dimmed ink of the
// query section holds whatever the palette. Run with `node --test apps/demo/look.test.mjs`.
import assert from 'node:assert/strict';
import {test} from 'node:test';
import {CANDIDATE_SHEETS, MONO_DARK, MONO_LIGHT, contrastRatio} from '../../packages/viewer/style.js';
import {makeLook, toneOf, MONO_EXTRAS} from './look.js';

const sheets = {...CANDIDATE_SHEETS, monoLight: MONO_LIGHT, monoDark: MONO_DARK};
const order = ['top', 'about', 'import', 'strategies', 'grouping', 'swimlanes', 'edit', 'query', 'drill-down', 'lenses', 'lens-expression', 'partial', 'explorer'];
const hex = rgb => '#' + rgb.map(v => Math.round(v).toString(16).padStart(2, '0')).join('');
const rgb = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16));
const blend = (a, b, k) => hex(rgb(a).map((v, i) => v * k + rgb(b)[i] * (1 - k)));

test('tones alternate down the page and the dark choice swaps them', () => {
  for (const dark of [false, true]) {
    const look = makeLook({order, sheets, dark: () => dark});
    const tones = order.map(look.toneOf);
    tones.forEach((t, i) => i && assert.notEqual(t, tones[i - 1], `${order[i]} differs from ${order[i - 1]}`));
    assert.equal(tones[0], dark ? 'dark' : 'light');
  }
  assert.equal(toneOf(0, false), 'light');
  assert.equal(toneOf(1, true), 'light');
});

test('every section has a sheet in both tones; the query uses the monochrome pair as a line drawing', () => {
  for (const dark of [false, true]) {
    const look = makeLook({order, sheets, dark: () => dark});
    for (const id of order) assert.ok(look.sheetOf(id)?.theme, `${id} has a sheet`);
    const query = look.sheetOf('query');
    assert.equal(query.lineDrawing, true);
    assert.equal(query.dimOpacity, MONO_EXTRAS.dimOpacity);
    assert.ok(look.sheetNameOf('query').startsWith('mono'));
    assert.equal(look.sheetOf('query'), look.sheetOf('query'), 'the same object each time');
  }
  // A light section never gets a dark sheet and the other way round (the sheet's surface decides).
  const look = makeLook({order, sheets, dark: () => false});
  for (const id of order) assert.equal(contrastRatio(look.sheetOf(id).page.surface, '#ffffff') > contrastRatio(look.sheetOf(id).page.surface, '#000000'), look.toneOf(id) === 'dark', id);
});

test('contrast: ink and muted text at least 4.5 on the surface and its gradient, dimmed ink at least 3', () => {
  for (const [name, sheet] of Object.entries(sheets)) {
    const {surface, ink, surfaceGradient} = sheet.page;
    for (const bg of [surface, surfaceGradient?.from, surfaceGradient?.to].filter(Boolean)) {
      assert.ok(contrastRatio(ink, bg) >= 4.5, `${name}: ink on ${bg}`);
      // demo.css: --muted is 74% ink over the surface.
      assert.ok(contrastRatio(blend(ink, bg, 0.74), bg) >= 4.5, `${name}: muted text on ${bg}`);
    }
  }
  for (const name of ['monoLight', 'monoDark']) {
    const {surface, ink} = sheets[name].page;
    assert.ok(contrastRatio(blend(ink, surface, MONO_EXTRAS.dimOpacity), surface) >= 3, `${name}: the dimmed ink keeps 3:1`);
  }
});

test('apply writes tone, sheet name and the colour properties', () => {
  const props = new Map(), element = {dataset: {}, style: {setProperty: (k, v) => props.set(k, v)}};
  const look = makeLook({order, sheets, dark: () => false});
  look.apply({import: element});
  assert.equal(element.dataset.tone, 'light');
  assert.equal(element.dataset.sheet, 'signal');
  assert.equal(props.get('--bg'), sheets.signal.page.surface);
  assert.equal(props.get('--text'), sheets.signal.page.ink);
  const explorer = {dataset: {}, style: {setProperty: (k, v) => props.set(`x${k}`, v)}};
  look.apply({explorer});
  assert.ok(![...props.keys()].includes('x--text'), 'the explorer keeps its own text colour');
});
