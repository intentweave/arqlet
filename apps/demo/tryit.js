// The try-it page (#986): a diagram typed on the left, laid out on the right as you type. Browser only: the engine runs in a worker as
// WebAssembly; the text is parsed by packages/mermaid, every edit becomes a `patch` through live.js, and the link carries the state in the
// URL fragment (share.js). Rendering and export are @arqlet/viewer's (copied beside this file by build.mjs). Provisional (ADR 0047).
import {createEngineWorker} from './vendor/engine-client/engine.js';
import {renderSvg} from './vendor/viewer/svg.js';
import {sceneToSvg} from './vendor/viewer/svg-export.js';
import {STYLE_PRESETS} from './vendor/viewer/style.js';
import {parseFlowchart, ParseError} from './vendor/mermaid/flowchart.js';
import {createLiveView} from './live.js';
import {encodeState, decodeState} from './share.js';
import {EXAMPLES, CYPHER_EXAMPLE} from './examples.js';

const $ = id => document.getElementById(id);
const isDark = () => document.documentElement.dataset.theme === 'dark';

// The engine in a worker (as demo.js): answers are matched by request id.
const worker = createEngineWorker({query: true});
let nextId = 0;
const waiting = new Map();
worker.onmessage = ({data}) => {
  const {requestId, ...answer} = data;
  waiting.get(requestId)?.(answer);
  waiting.delete(requestId);
};
worker.onerror = event => {
  for (const settle of waiting.values()) settle({ok: false, error: event.message ?? 'The engine worker failed'});
  waiting.clear();
};
const run = request => new Promise(settle => {
  const requestId = ++nextId;
  waiting.set(requestId, settle);
  worker.postMessage({requestId, request});
});

// What edge kinds look like (the engine keeps them as kinds; the page styles them).
const KIND_RULES = [
  {selector: 'edge[kind=open]', style: {arrow: 'none'}},
  {selector: 'edge[kind=dotted]', style: {dash: '6 5'}},
  {selector: 'edge[kind=dotted-open]', style: {dash: '6 5', arrow: 'none'}},
  {selector: 'edge[kind=thick]', style: {width: 3.5}},
  {selector: 'edge[kind=thick-open]', style: {width: 3.5, arrow: 'none'}},
];
const sheet = () => { const base = isDark() ? {} : STYLE_PRESETS.light; return {...base, rules: [...(base.rules ?? []), ...KIND_RULES]}; };

const state = {mode: 'text', strategy: 'layered', direction: '', example: EXAMPLES[0].id};
let live = createLiveView(run);
let lastInput = null; // {graph, edgeLabels} of the last text or JSON that compiled
let lastScene = null;
let draws = 0;

// --- Reading the source -----------------------------------------------------------------------------------------------------
const lineColumn = (text, offset) => { const before = text.slice(0, offset).split('\n'); return {line: before.length, column: before.at(-1).length + 1}; };
const offsetOf = (text, line, column) => text.split('\n').slice(0, line - 1).reduce((n, l) => n + l.length + 1, 0) + column - 1;

function compileJson(text) {
  let doc;
  try { doc = JSON.parse(text); } catch (error) {
    const at = /position (\d+)/.exec(error.message), lc = /line (\d+) column (\d+)/.exec(error.message);
    const {line, column} = at ? lineColumn(text, Number(at[1])) : lc ? {line: Number(lc[1]), column: Number(lc[2])} : {line: 1, column: 1};
    throw new ParseError(`the JSON does not parse (${error.message.replace(/ in JSON.*/, '')})`, line, column);
  }
  const fail = message => { throw new ParseError(message, 1, 1); };
  if (!doc || typeof doc !== 'object' || Array.isArray(doc)) fail('the JSON is an object with "graph" and, for edge texts, "edgeLabels"');
  const graph = doc.graph ?? (Array.isArray(doc.nodes) ? doc : null);
  if (!graph || !Array.isArray(graph.nodes) || !Array.isArray(graph.edges)) fail('"graph" needs a "nodes" list and an "edges" list');
  const edgeLabels = doc.edgeLabels ?? {};
  if (typeof edgeLabels !== 'object' || Array.isArray(edgeLabels) || Object.values(edgeLabels).some(v => typeof v !== 'string')) fail('"edgeLabels" maps edge ids to text');
  return {graph, edgeLabels};
}
// The engine reads the CREATE patterns (cypherGraph, #988); a refusal comes with its line and column.
async function compileCypher(text) {
  const answer = await run({op: 'cypherGraph', text});
  if (!answer.ok) throw new ParseError(String(answer.error).replace(/^cypherGraph: /, ''), answer.line ?? 1, answer.column ?? 1);
  return {graph: answer.graph, edgeLabels: answer.edgeLabels ?? {}};
}
const jsonOf = input => JSON.stringify({graph: input.graph, edgeLabels: input.edgeLabels}, null, 2);

const LABELS = {text: 'Text', json: 'JSON', cypher: 'Cypher'};
const BOXES = {text: 'source', json: 'json', cypher: 'cypher'};
function showError(error, textarea) {
  const box = $('error');
  box.replaceChildren(document.createTextNode(`${LABELS[state.mode]}: ${error.detail ?? error.message}`));
  if (error instanceof ParseError) {
    box.append(document.createTextNode(` (line ${error.line}, column ${error.column})`));
    const go = document.createElement('button');
    go.type = 'button';
    go.textContent = 'Show the place';
    go.addEventListener('click', () => {
      const at = offsetOf(textarea.value, error.line, error.column);
      textarea.focus();
      textarea.setSelectionRange(at, Math.min(at + 1, textarea.value.length));
    });
    box.append(go);
  }
  box.hidden = false;
  textarea.setAttribute('aria-invalid', 'true');
  $('view').dataset.stale = 'true';
}
function clearError() {
  $('error').hidden = true;
  $('source').removeAttribute('aria-invalid');
  $('json').removeAttribute('aria-invalid');
  $('cypher').removeAttribute('aria-invalid');
  $('view').dataset.stale = 'false';
}

// --- Drawing ----------------------------------------------------------------------------------------------------------------
function draw(answer) {
  const scene = answer.scene;
  lastScene = scene;
  const canvas = $('canvas');
  renderSvg(canvas, scene, {document, style: sheet(), onToggle: id => { live.toggle(id).then(settled); }});
  canvas.removeAttribute('width'); canvas.removeAttribute('height');
  canvas.setAttribute('aria-label', `The diagram: ${scene.nodes.length} boxes and ${scene.routes.length} edges`);
  const view = $('view');
  view.dataset.via = answer.via;
  view.dataset.kept = String(answer.kept);
  view.dataset.moved = String(answer.moved);
  view.dataset.revision = String(answer.revision);
  view.dataset.imports = String(live.stats.imports);
  view.dataset.patches = String(live.stats.patches);
  view.dataset.draws = String(++draws);
  const parts = {
    import: answer.refusal ? `The engine refused the patch (${answer.refusal}), so the diagram was laid out again in full.` : 'Laid out in full (the first render, or an edit a patch cannot carry).',
    patch: `Applied as a patch: ${answer.kept} boxes kept their place, ${answer.moved} moved, ${answer.added} new.`,
    toggle: 'A container was opened or closed.',
  };
  $('status').textContent = `${parts[answer.via]} ${scene.nodes.length} boxes, ${scene.routes.length} edges, revision ${answer.revision}.`;
  rememberLink();
}
function settled(answer) {
  if (answer.stale) return; // a newer edit overtook it: never drawn
  $('view').setAttribute('aria-busy', 'false');
  if (!answer.ok) { $('error').replaceChildren(document.createTextNode(`The engine did not draw this: ${answer.error}`)); $('error').hidden = false; $('view').dataset.stale = 'true'; return; }
  draw(answer);
}

const viewOptions = () => ({strategy: state.strategy, direction: state.direction || null});
function request() {
  if (!lastInput) return;
  $('view').setAttribute('aria-busy', 'true');
  live.update(lastInput, viewOptions()).then(settled);
}

// --- The state and the link -------------------------------------------------------------------------------------------------
const sourceBox = () => $(BOXES[state.mode]);
const currentState = () => ({mode: state.mode, source: sourceBox().value, strategy: state.strategy, direction: state.direction || null, collapsed: live.collapsed});
const linkText = () => `${location.href.split('#')[0]}#${encodeState(currentState())}`;
function rememberLink() { history.replaceState(null, '', `#${encodeState(currentState())}`); }

let compiled = 0; // the newest compile: an answer of the engine's Cypher reader that a later edit overtook is dropped
function edited() {
  const box = sourceBox(), mine = ++compiled;
  const done = input => {
    if (mine !== compiled) return;
    lastInput = input;
    clearError();
    if (state.mode !== 'json') $('json').value = jsonOf(input);
    request();
  };
  const failed = error => {
    if (!(error instanceof ParseError)) throw error;
    if (mine === compiled) showError(error, box);
  };
  if (state.mode === 'cypher') { compileCypher(box.value).then(done, failed); return; }
  let input;
  try { input = state.mode === 'json' ? compileJson(box.value) : parseFlowchart(box.value); } catch (error) { failed(error); return; }
  done(input);
}

function setMode(mode) {
  state.mode = mode;
  for (const [name, tab, panel] of [['text', 'tab-text', 'panel-text'], ['json', 'tab-json', 'panel-json'], ['cypher', 'tab-cypher', 'panel-cypher']]) {
    $(tab).setAttribute('aria-selected', String(name === mode));
    $(tab).tabIndex = name === mode ? 0 : -1;
    $(panel).hidden = name !== mode;
  }
}

// Loads a state (an example, or a link): the text or the JSON, the options, the containers that were closed.
function load(next, {fresh} = {}) {
  state.strategy = next.strategy;
  state.direction = next.direction ?? '';
  $('strategy').value = state.strategy;
  $('direction').value = state.direction;
  $('direction').disabled = state.strategy !== 'layered';
  if (fresh) live = createLiveView(run, {collapsed: next.collapsed});
  $(BOXES[next.mode]).value = next.source;
  setMode(next.mode);
  edited();
}

// --- Wiring -----------------------------------------------------------------------------------------------------------------
$('example').replaceChildren(...EXAMPLES.map(e => Object.assign(document.createElement('option'), {value: e.id, textContent: e.title})), Object.assign(document.createElement('option'), {value: '', textContent: 'Your own text', hidden: true}));
$('example').addEventListener('change', () => {
  const example = EXAMPLES.find(e => e.id === $('example').value);
  if (example) load({mode: 'text', source: example.text, strategy: example.strategy, direction: null, collapsed: []});
});
$('source').addEventListener('input', () => { state.mode = 'text'; setMode('text'); $('example').value = ''; edited(); });
$('json').addEventListener('input', () => { state.mode = 'json'; $('example').value = ''; edited(); });
$('cypher').addEventListener('input', () => { state.mode = 'cypher'; $('example').value = ''; edited(); });
$('strategy').addEventListener('change', () => { state.strategy = $('strategy').value; $('direction').disabled = state.strategy !== 'layered'; request(); });
$('direction').addEventListener('change', () => { state.direction = $('direction').value; request(); });
const TABS = [['tab-text', 'text'], ['tab-json', 'json'], ['tab-cypher', 'cypher']];
for (const [i, [tab, mode]] of TABS.entries()) {
  $(tab).addEventListener('click', () => {
    setMode(mode);
    if (mode === 'json' && lastInput && !$('json').value) $('json').value = jsonOf(lastInput);
    if (mode === 'cypher' && !$('cypher').value) $('cypher').value = CYPHER_EXAMPLE;
    clearError();
    edited();
  });
  $(tab).addEventListener('keydown', event => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    const other = TABS[(i + (event.key === 'ArrowRight' ? 1 : TABS.length - 1)) % TABS.length][0];
    $(other).focus(); $(other).click();
  });
}
$('share').addEventListener('click', async () => {
  rememberLink();
  const link = linkText();
  let copied = false;
  try { await navigator.clipboard.writeText(link); copied = true; } catch { /* the address bar holds the link as well */ }
  $('share-note').textContent = copied ? 'The link is copied. It holds the diagram and the options in its fragment, which the browser never sends to a server.' : 'The address bar now holds the link (copy it from there). It holds the diagram and the options in its fragment, which the browser never sends to a server.';
  $('share').dataset.link = link;
});
$('export').addEventListener('click', () => {
  if (!lastScene) return;
  // #295 / #1052: sceneToSvg is the viewer's own export of a scene to a standalone file.
  const svg = sceneToSvg(lastScene, {title: 'A diagram laid out by Arqlet', style: sheet(), background: isDark() ? '#0d1117' : '#ffffff', idPrefix: 'try'});
  const url = URL.createObjectURL(new Blob([svg], {type: 'image/svg+xml'}));
  const a = Object.assign(document.createElement('a'), {href: url, download: 'diagram.svg'});
  document.body.append(a); a.click(); a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10000);
  $('export-note').textContent = `Saved diagram.svg (${svg.length} characters of SVG), made in this page.`;
  $('export').dataset.exported = String(svg.length);
});
document.addEventListener('themechange', () => { if (lastScene) draw({scene: lastScene, via: $('view').dataset.via, kept: Number($('view').dataset.kept), moved: Number($('view').dataset.moved), added: 0, revision: Number($('view').dataset.revision)}); });
window.addEventListener('hashchange', () => {
  const next = decodeState(location.hash);
  if (next && !next.error && JSON.stringify(next) !== JSON.stringify(currentState())) load(next, {fresh: true});
});

// First render: a link's state, or the first example.
const fromLink = decodeState(location.hash);
if (fromLink?.error) {
  $('error').textContent = fromLink.error;
  $('error').hidden = false;
}
const first = fromLink && !fromLink.error ? fromLink : {mode: 'text', source: EXAMPLES[0].text, strategy: EXAMPLES[0].strategy, direction: null, collapsed: []};
if (first === fromLink) $('example').value = '';
load(first, {fresh: true});
if (fromLink?.error) { $('error').hidden = false; }
document.documentElement.dataset.ready = 'true';
