// The playground's shared theme (theme.css) uses the viewer's default theme tokens, and every page links it.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import {DEFAULT_THEME} from '../../packages/viewer/style.js';

const css = readFileSync(new URL('./theme.css', import.meta.url), 'utf8');
const themeVars = [...css.matchAll(/--([a-z]+)\s*:/g)].map(m => m[1]);
const value = name => new RegExp(`--${name}:\\s*(#[0-9a-fA-F]{3,6})`).exec(css)?.[1];

test('the chrome palette equals the viewer theme tokens it names', () => {
  const pairs = {panel: 'frameFill', raised: 'leafFill', line: 'frameStroke', control: 'leafStroke', text: 'text', muted: 'title',
    accent: 'selectedStroke', select: 'selectedFill', invalid: 'invalid', warn: 'crossing', hover: 'hover'};
  for (const [name, token] of Object.entries(pairs)) assert.equal(value(name), DEFAULT_THEME[token], `--${name} follows ${token}`);
});

test('every page links the shared theme and sets no palette of its own', () => {
  for (const page of ['index', 'compare', 'overview', 'demand']) {
    const html = readFileSync(new URL(`./${page}.html`, import.meta.url), 'utf8');
    assert.ok(html.includes('href="./theme.css"'), `${page}.html links theme.css`);
    const roots = [...html.matchAll(/:root\s*\{([^}]*)\}/g)].map(m => m[1]).join(';');
    for (const name of themeVars) assert.ok(!new RegExp(`--${name}\\s*:`).test(roots), `${page}.html does not redeclare --${name}`);
  }
});
