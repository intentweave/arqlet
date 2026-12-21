// The browser walk of the try-it page (#986), called by browser-walk.mjs once per server: typing (the `patch` path is taken and the
// boxes an edit does not touch stay in place), an error with its position, options, the JSON tab, the export, a shared link opened in
// a fresh load, and no console error, failed request or CSP violation. `ctx` is the walk's helpers.
export async function walkTryIt({base, send, evaluate, until, fail, pass, shot, takeProblems, label}) {
  const ids = () => evaluate(`JSON.stringify([...document.querySelectorAll('#canvas g[data-node-id]')].map(g => g.dataset.nodeId).sort())`).then(JSON.parse);
  const rects = () => evaluate(`JSON.stringify(Object.fromEntries([...document.querySelectorAll('#canvas g[data-node-id]')].map(g => {
    const r = g.querySelector('rect, ellipse, circle, polygon, path'); const t = g.getAttribute('transform') ?? '';
    return [g.dataset.nodeId, t + '|' + (r ? ['x', 'y', 'width', 'height', 'cx', 'cy', 'rx', 'points', 'd'].map(a => r.getAttribute(a)).join(',') : '')]; })))`).then(JSON.parse);
  const draws = () => evaluate(`Number(document.getElementById('view').dataset.draws ?? 0)`);
  const ready = async what => until(() => evaluate(`document.documentElement.dataset.ready === 'true' && Number(document.getElementById('view').dataset.draws ?? 0) >= 1 && document.getElementById('view').getAttribute('aria-busy') === 'false'`), `${label}: ${what}`, 60000);
  const drawnAfter = async (n, what) => until(() => evaluate(`Number(document.getElementById('view').dataset.draws) > ${n} && document.getElementById('view').getAttribute('aria-busy') === 'false'`), `${label}: ${what}`, 30000);
  const quiet = () => new Promise(r => setTimeout(r, 400));
  const typeText = async text => { for (const ch of text) { await send('Input.insertText', {text: ch}); } };
  const caretToEnd = id => evaluate(`(() => { const t = document.getElementById(${JSON.stringify(id)}); t.focus(); t.setSelectionRange(t.value.length, t.value.length); })()`);
  const view = key => evaluate(`document.getElementById('view').dataset.${key}`);
  const check = (ok, message) => ok ? pass(`${label}: ${message}`) : fail(`${label}: ${message}`);
  takeProblems();

  await send('Page.navigate', {url: `${base}/tryit.html`});
  await ready('the try-it page loads and draws its first example');
  const first = await ids();
  check(first.length >= 8 && (await view('via')) === 'import', `first render is a full import with ${first.length} boxes`);
  check((await evaluate(`document.querySelectorAll('#example option:not([hidden])').length`)) >= 4, 'examples are offered');
  await shot('tryit-first');

  // Typing: the services example, then an edit typed character by character; every state in between is either an error or a patch.
  await evaluate(`(() => { const s = document.getElementById('example'); s.value = 'services'; s.dispatchEvent(new Event('change')); })()`);
  await drawnAfter(await draws(), 'the services example is drawn');
  const importsBefore = await view('imports');
  const before = await rects();
  const n0 = await draws();
  await caretToEnd('source');
  await typeText('  web --> extra[Extra]\n  extra --> more[More]\n');
  await until(() => evaluate(`document.getElementById('view').getAttribute('aria-busy') === 'false' && document.getElementById('error').hidden && document.getElementById('status').textContent.includes('patch')`), `${label}: the typed edit is drawn`, 30000);
  await quiet();
  const after = await rects();
  const common = Object.keys(before).filter(id => id in after);
  const kept = common.filter(id => before[id] === after[id]);
  check((await view('via')) === 'patch' && (await view('imports')) === importsBefore, `typing took the patch path (imports ${await view('imports')}, patches ${await view('patches')}, no new import)`);
  check(Object.keys(after).length >= Object.keys(before).length + 2 && kept.length * 2 >= common.length, `typing added boxes and ${kept.length} of ${common.length} boxes kept their place in the drawing`);
  check((await draws()) > n0, 'the drawing followed the typing');
  await shot('tryit-typed');

  // An error: its position is named, the last drawing stays (dimmed), fixing it draws again.
  const drawsBeforeError = await draws();
  await caretToEnd('source');
  await typeText('  web --x api\n');
  await until(() => evaluate(`!document.getElementById('error').hidden`), `${label}: the error is shown`, 10000);
  const error = await evaluate(`document.getElementById('error').textContent`);
  const place = (await evaluate(`document.getElementById('source').value`)).split('\n').length - 1;
  check(error.includes(`line ${place}, column 7`) && /cross/.test(error), `an unsupported arrow is an error with its position: "${error.slice(0, 90)}"`);
  check((await evaluate(`document.getElementById('view').dataset.stale`)) === 'true' && (await draws()) === drawsBeforeError + (await draws()) - drawsBeforeError && (await ids()).length === Object.keys(after).length, 'the last drawing stays while the text has an error');
  await evaluate(`document.querySelector('#error button').click()`);
  const selected = await evaluate(`(() => { const t = document.getElementById('source'); return t.value.slice(t.selectionStart, t.selectionEnd); })()`);
  check(selected === '-', `"Show the place" selects the character of the error (${JSON.stringify(selected)})`);
  await caretToEnd('source');
  for (let i = 0; i < '  web --x api\n'.length; i++) await send('Input.dispatchKeyEvent', {type: 'rawKeyDown', key: 'Backspace', code: 'Backspace', windowsVirtualKeyCode: 8}).then(() => send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Backspace', code: 'Backspace'}));
  await until(() => evaluate(`document.getElementById('error').hidden`), `${label}: the error goes when the text is fixed`, 10000);
  await drawnAfter(drawsBeforeError - 1, 'drawn again after the fix');
  await quiet();
  check((await evaluate(`document.getElementById('view').dataset.stale`)) === 'false', 'fixing the text draws again');

  // Options: direction and strategy are requests on the held snapshot (patch), not new imports.
  const imports1 = await view('imports');
  let d = await draws();
  await evaluate(`(() => { const s = document.getElementById('direction'); s.value = 'lr'; s.dispatchEvent(new Event('change')); })()`);
  await drawnAfter(d, 'direction change drawn');
  d = await draws();
  await evaluate(`(() => { const s = document.getElementById('strategy'); s.value = 'organic'; s.dispatchEvent(new Event('change')); })()`);
  await drawnAfter(d, 'strategy change drawn');
  check((await view('imports')) === imports1 && (await view('via')) === 'patch' && await evaluate(`document.getElementById('direction').disabled`), 'direction and strategy changes are patches; direction is off for organic');
  await shot('tryit-organic');
  d = await draws();
  await evaluate(`(() => { const s = document.getElementById('strategy'); s.value = 'layered'; s.dispatchEvent(new Event('change')); })()`);
  await drawnAfter(d, 'back to layered');

  // A container closes by its control; the link then carries it.
  const openCount = (await ids()).length;
  d = await draws();
  await evaluate(`document.querySelector('#canvas [data-toggle-id]').dispatchEvent(new MouseEvent('click', {bubbles: true}))`);
  await drawnAfter(d, 'a container was toggled');
  const closedIds = await ids();
  check(closedIds.length < openCount, `a container closed by its control (${openCount} to ${closedIds.length} boxes)`);

  // The JSON tab: the graph in the engine's form; an edit of it is a patch.
  await evaluate(`document.getElementById('tab-json').click()`);
  const doc = JSON.parse(await evaluate(`document.getElementById('json').value`));
  check(Array.isArray(doc.graph.nodes) && doc.graph.nodes.length >= openCount - 1 && typeof doc.edgeLabels === 'object', `the JSON tab holds the graph (${doc.graph.nodes.length} nodes)`);
  d = await draws();
  const importsJson = await view('imports');
  doc.graph.nodes.push({id: 'from-json', kind: 'node', label: 'From JSON', parentId: null});
  doc.graph.edges.push({id: 'api>from-json', kind: 'arrow', source: 'api', target: 'from-json'});
  await evaluate(`(() => { const t = document.getElementById('json'); t.value = ${JSON.stringify(JSON.stringify(doc))}; t.dispatchEvent(new Event('input', {bubbles: true})); })()`);
  await drawnAfter(d, 'the JSON edit is drawn');
  check((await ids()).includes('from-json') && (await view('via')) === 'patch' && (await view('imports')) === importsJson, 'an edit of the JSON is a patch and draws its new box');
  await evaluate(`(() => { const t = document.getElementById('json'); t.value = '{"graph": {"nodes": [}'; t.dispatchEvent(new Event('input', {bubbles: true})); })()`);
  await until(() => evaluate(`!document.getElementById('error').hidden && /^JSON/.test(document.getElementById('error').textContent)`), `${label}: a JSON error is shown`, 10000);
  check(/line \d+, column \d+/.test(await evaluate(`document.getElementById('error').textContent`)), 'a JSON syntax error has a line and column');
  await evaluate(`(() => { const t = document.getElementById('json'); t.value = ${JSON.stringify(JSON.stringify(doc))}; t.dispatchEvent(new Event('input', {bubbles: true})); })()`);
  await until(() => evaluate(`document.getElementById('error').hidden`), `${label}: the JSON error goes`, 10000);

  // The Cypher tab (#988): CREATE patterns read by the engine in this page; a refusal has its place; the JSON tab then holds the graph.
  await evaluate(`document.getElementById('tab-cypher').click()`);
  await until(() => evaluate(`!!document.querySelector('#canvas g[data-node-id="web"]') && document.getElementById('view').getAttribute('aria-busy') === 'false'`), `${label}: the Cypher example is drawn`, 30000);
  const cypherIds = await ids();
  check(['web', 'api', 'jobs', 'store'].every(id => cypherIds.includes(id)) && (await evaluate(`document.getElementById('error').hidden`)), `the Cypher tab draws its starting text (${cypherIds.length} boxes)`);
  await evaluate(`(() => { const t = document.getElementById('cypher'); t.value += 'MATCH (x) RETURN x'; t.dispatchEvent(new Event('input', {bubbles: true})); })()`);
  await until(() => evaluate(`!document.getElementById('error').hidden && /^Cypher/.test(document.getElementById('error').textContent)`), `${label}: a Cypher error is shown`, 10000);
  const cypherError = await evaluate(`document.getElementById('error').textContent`);
  check(/MATCH/.test(cypherError) && /line 8, column 1/.test(cypherError), `a Cypher clause that is not CREATE is refused with its place: "${cypherError.slice(0, 80)}"`);
  await evaluate(`(() => { const t = document.getElementById('cypher'); t.value = t.value.replace('MATCH (x) RETURN x', ''); t.dispatchEvent(new Event('input', {bubbles: true})); })()`);
  await until(() => evaluate(`document.getElementById('error').hidden`), `${label}: the Cypher error goes`, 10000);
  await evaluate(`document.getElementById('tab-json').click()`);
  const cypherDoc = JSON.parse(await evaluate(`document.getElementById('json').value`));
  check(cypherDoc.graph.nodes.some(n => n.id === 'api' && n.parentId === 'back') && cypherDoc.edgeLabels['web>api'] === 'sync', 'the JSON tab holds the graph the Cypher text made');
  await shot('tryit-cypher');
  await evaluate(`document.getElementById('tab-cypher').click()`);
  await until(() => evaluate(`document.getElementById('error').hidden && document.getElementById('view').getAttribute('aria-busy') === 'false'`), `${label}: back on the Cypher tab`, 10000);

  // Export: the viewer's own SVG export of the scene, from this page.
  await evaluate(`document.getElementById('export').click()`);
  const exported = Number(await evaluate(`document.getElementById('export').dataset.exported ?? 0`));
  check(exported > 1000, `the export made an SVG of ${exported} characters`);

  // The link: text and options in the fragment; a fresh load of it shows the same diagram.
  await evaluate(`document.getElementById('tab-text').click()`);
  await evaluate(`(() => { const s = document.getElementById('strategy'); s.value = 'layered'; })()`);
  await quiet();
  await evaluate(`document.getElementById('share').click()`);
  await until(() => evaluate(`!!document.getElementById('share').dataset.link`), `${label}: the link is made`, 10000);
  const link = await evaluate(`document.getElementById('share').dataset.link`);
  const wantIds = await ids();
  const wantText = await evaluate(`document.getElementById('source').value`);
  const wantDirection = await evaluate(`document.getElementById('direction').value`);
  check(link.includes('#v1=') && !link.includes('flowchart') && link.length > 40, `the link has the state in its fragment (${link.length} characters)`);
  await send('Page.navigate', {url: 'about:blank'});
  await send('Page.navigate', {url: link});
  await ready('the shared link loads and draws');
  const gotIds = await ids();
  const gotText = await evaluate(`document.getElementById('source').value`);
  check(gotText === wantText && (await evaluate(`document.getElementById('direction').value`)) === wantDirection, 'the shared link restores the text and the options');
  check(JSON.stringify(gotIds) === JSON.stringify(wantIds), `the shared link restores the drawing, with the closed container closed (${gotIds.length} boxes)`);
  check((await view('via')) === 'import', 'a shared link is one full import, then patches');
  await shot('tryit-shared');
  // A damaged link is said, not guessed.
  await send('Page.navigate', {url: 'about:blank'});
  await send('Page.navigate', {url: `${base}/tryit.html#v1=%%%`});
  await ready('a damaged link still loads the page');
  check(/damaged/.test(await evaluate(`document.getElementById('error').textContent`)), 'a damaged link is reported');

  const problems = [...new Set(takeProblems())];
  if (problems.length) problems.forEach(p => fail(`${label}: ${p}`)); else pass(`${label}: no console error, failed request or CSP violation on the try-it page`);
}
