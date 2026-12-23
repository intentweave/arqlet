// #985: a scene as text. Golden strings on two hand-made scenes (a layered view with a cycle, parallel edges, a self-loop, a
// nested container and a crossing; a bus view), and properties of the drawing computed from the scene itself.
import {test} from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync, writeFileSync} from 'node:fs';
import {sceneToText} from './text.js';

const scene = (name) => JSON.parse(readFileSync(new URL(`fixtures/${name}.scene.json`, import.meta.url), 'utf8'));
const golden = (name, text) => {
  const url = new URL(`golden/${name}`, import.meta.url);
  if (process.env.UPDATE_GOLDEN) writeFileSync(url, text);
  assert.equal(text, readFileSync(url, 'utf8'));
};
const SCALE = 8, ASPECT = 1.5;
const VARIANTS = [['', {}], ['-ascii', {ascii: true}], ['-rounded', {rounded: true}]];

for (const name of ['text-layered', 'text-bus']) {
  for (const [suffix, options] of VARIANTS) {
    test(`${name}${suffix} matches its golden file`, () => golden(`${name}${suffix}.txt`, sceneToText(scene(name), options)));
  }
}

// Row and column of the first text line: the module drops empty lines at the top, so find them by the corner of a box.
function offsets(s, text) {
  const n = s.nodes.find((x) => !x.container);
  const c0 = Math.round((n.bounds.x - s.bounds.x) / SCALE), r0 = Math.round((n.bounds.y - s.bounds.y) / (SCALE * ASPECT));
  const lines = text.split('\n');
  const row = lines.findIndex((l) => [...l][c0] === '┌' && /^[─ \w,…]*$/.test([...l].slice(c0 + 1, c0 + 4).join('')));
  return {dr: r0 - row, lines};
}

test('every route ends in an arrowhead beside its target box, in its direction', () => {
  for (const name of ['text-layered', 'text-bus']) {
    const s = scene(name), text = sceneToText(s, {scale: SCALE});
    const {dr, lines} = offsets(s, text);
    const cell = (c, r) => [...(lines[r - dr] ?? '')][c] ?? ' ';
    const col = (x) => Math.round((x - s.bounds.x) / SCALE), row = (y) => Math.round((y - s.bounds.y) / (SCALE * ASPECT));
    const box = (id) => {
      const b = s.nodes.find((n) => n.id === id).bounds, c0 = col(b.x), r0 = row(b.y);
      return {c0, r0, c1: Math.max(c0 + 2, col(b.x + b.width) - 1), r1: Math.max(r0 + 2, row(b.y + b.height) - 1)};
    };
    const within = (k, c, r) => c >= k.c0 && c <= k.c1 && r >= k.r0 && r <= k.r1;
    const step = {'▶': [1, 0], '◀': [-1, 0], '▲': [0, -1], '▼': [0, 1]};
    const arrows = [];
    lines.forEach((l, i) => [...l].forEach((ch, c) => { if (step[ch]) arrows.push([ch, c, i + dr]); }));
    // Targets of the routes; a tap's target is its node when it leaves the bar (t3 to t5), the bar otherwise (t1, t2: no box).
    const edges = [...s.routes.map((r) => r.target), ...(s.busLines ?? []).flatMap((b) => b.taps.map((t) => (['t1', 't2'].includes(t.edge) ? null : t.node)))];
    assert.equal(arrows.length, edges.length, `${name}: one arrowhead per edge`);
    for (const id of edges) {
      if (!id) continue;
      const k = box(id);
      assert.ok(arrows.some(([ch, c, r]) => within(k, c + step[ch][0], r + step[ch][1])), `${name}: arrowhead into ${id}`);
    }
  }
});

test('no route character inside a box, boxes keep their frames', () => {
  for (const name of ['text-layered', 'text-bus']) {
    const s = scene(name), text = sceneToText(s, {scale: SCALE});
    const {dr, lines} = offsets(s, text);
    const cell = (c, r) => [...(lines[r - dr] ?? '')][c] ?? ' ';
    const col = (x) => Math.round((x - s.bounds.x) / SCALE), row = (y) => Math.round((y - s.bounds.y) / (SCALE * ASPECT));
    for (const n of s.nodes.filter((x) => !x.container)) {
      const c0 = col(n.bounds.x), r0 = row(n.bounds.y), c1 = Math.max(c0 + 2, col(n.bounds.x + n.bounds.width) - 1), r1 = Math.max(r0 + 2, row(n.bounds.y + n.bounds.height) - 1);
      for (let r = r0; r <= r1; r++) for (let c = c0; c <= c1; c++) {
        const ch = cell(c, r), edge = r === r0 || r === r1 || c === c0 || c === c1;
        assert.ok(edge ? /[┌┐└┘─│]/.test(ch) : /[A-Za-z, …]/.test(ch), `${n.id}: ${JSON.stringify(ch)} at ${c},${r}`);
      }
    }
  }
});

test('a crossing is drawn as ┼, a container carries its title, a long label is cut with …', () => {
  const t = sceneToText(scene('text-layered'));
  assert.ok(t.includes('┼'));
  assert.ok(t.includes('┌─ Group ─'));
  assert.ok(t.includes('Gamma, …'));
  assert.ok(!sceneToText(scene('text-layered'), {ascii: true}).includes('…'));
});

test('the ASCII fallback uses ASCII only', () => {
  for (const name of ['text-layered', 'text-bus']) assert.match(sceneToText(scene(name), {ascii: true}), /^[\x20-\x7e\n]*$/);
});

test('bus bars are ═ with taps and a name; edges keep their direction', () => {
  const t = sceneToText(scene('text-bus'));
  assert.ok(t.includes('══ events ═'));
  const lines = t.split('\n'), bar = lines.findIndex((l) => l.includes('══'));
  const c = lines[bar - 1].indexOf('▼'); // Producer sends into the bus: the arrowhead is at the bar
  assert.ok(c > 0 && lines[bar + 1][c] === '│');
  assert.ok(lines.slice(bar + 1).some((l) => l.includes('▼')) && lines.slice(lines.findIndex((l) => l.includes('Reader'))).some((l) => l.includes('└')));
  assert.ok(lines.slice(0, bar).some((l) => l.includes('▲'))); // the Reader receives from the bus
});

test('output is deterministic and scale changes the grid, not the content', () => {
  const s = scene('text-layered');
  assert.equal(sceneToText(s), sceneToText(structuredClone(s)));
  const wide = sceneToText(s, {scale: 4}).split('\n'), narrow = sceneToText(s, {scale: 16}).split('\n');
  assert.ok(wide.length > narrow.length && wide[3].length > narrow[3].length);
  assert.ok(wide.join('\n').includes('Alpha') && narrow.join('\n').includes('┌'));
  assert.throws(() => sceneToText(s, {scale: 0}), RangeError);
});

test('a scene without nodes is an empty drawing, and a wrong schema is refused', () => {
  const s = {...scene('text-layered'), nodes: [], routes: []};
  assert.equal(sceneToText(s).trim(), '');
  assert.throws(() => sceneToText({...s, schemaVersion: 99}));
});
