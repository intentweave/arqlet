// The Grouping selector of the cluster overview page (issue #530, ADR 0034), in a real Chrome and in both engine modes (the
// WASM worker and the backend): the page opens on the containment lens; switching to "communities" and to "by kind" lays the same
// graph out again under another lens with the places carried over. The expected values come from the example graph (read from the
// server), not from the engine: the roots of the containment lens are the graph's nodes without a container, and the groups of
// "by kind" are the kinds of its nodes without children. Starts its own server and Chrome. Not part of CI (the engine-side check,
// `overview-grouping.test.mjs`, is).
// usage: node overview-grouping.mjs [source=code-10000]
import {launch} from './launch.mjs';
import {connect} from './cdp.mjs';

const wanted = process.argv[2] ?? 'code-10000';
const running = await launch({serverPort: 8796, debugPort: 9376});
let failed = true;
try {
  const page = await connect(running.debugPort);
  const {evaluate, waitFor} = page;
  const check = (ok, name) => page.check(name, ok);
  await page.send('Runtime.enable');
  await page.send('Page.enable');
  await page.send('Emulation.setDeviceMetricsOverride', {width: 1400, height: 900, deviceScaleFactor: 1, mobile: false});
  await page.send('Page.navigate', {url: `${running.url}overview.html`});
  await waitFor(`!!document.querySelector('#source option[value*=${JSON.stringify(wanted)}]')`, `the source ${wanted} is offered`);
  const url = await evaluate(`(() => { const s = document.getElementById('source'); const o = [...s.options].find(o => o.value.includes(${JSON.stringify(wanted)})); s.value = o.value; s.dispatchEvent(new Event('change')); return o.value; })()`);
  const graph = await evaluate(`fetch(${JSON.stringify(url)}).then(r => r.json())`);
  const parents = new Set(graph.nodes.map(n => n.parentId).filter(Boolean));
  const expectedRoots = graph.nodes.filter(n => !n.parentId).map(n => n.id).sort();
  // The groups lie inside each container: one per kind that occurs in it (`group:<container>:<kind>`, `#` for the top level).
  const expectedGroups = [...new Set(graph.nodes.filter(n => !parents.has(n.id)).map(n => `group:${n.parentId ?? '#'}:${n.kind}`))].sort();

  const data = () => evaluate(`({...document.body.dataset})`);
  // Chooses a grouping and waits for the layout it starts (the "Lay out" button is disabled while one runs).
  async function choose(value) {
    await evaluate(`(() => { const g = document.getElementById('grouping'); g.value = ${JSON.stringify(value)}; g.dispatchEvent(new Event('change')); })()`);
    await waitFor(`document.getElementById('run').disabled`, `the layout for ${value || 'containment'} starts`, 10000);
    await waitFor(`!document.getElementById('run').disabled && document.body.dataset.grouping === ${JSON.stringify(value || 'containment')}`, `the layout for ${value || 'containment'}`, 600000);
  }

  for (const mode of ['browser', 'backend']) {
    console.log(mode);
    await evaluate(`(() => { const m = document.getElementById('mode'); m.value = ${JSON.stringify(mode)}; m.dispatchEvent(new Event('change')); document.getElementById('auto').checked = false; document.getElementById('progressive').checked = false; })()`);
    await evaluate(`document.getElementById('run').click()`);
    await waitFor(`!document.getElementById('run').disabled && document.body.dataset.grouping === 'containment'`, `${mode}: the first layout`, 600000);
    let d = await data();
    check(Number(d.clusters) > 0, `${mode}: the containment lens has clusters (${d.clusters})`);
    check(JSON.stringify(JSON.parse(d.roots).sort()) === JSON.stringify(expectedRoots), `${mode}: the top clusters are the graph's top containers (${expectedRoots.length})`);
    check(JSON.parse(d.groups).length === 0, `${mode}: the containment lens has no groups`);

    await choose('communities');
    d = await data();
    check(Number(d.clusters) > 0, `${mode}: the communities lens has clusters (${d.clusters})`);
    check(JSON.stringify(JSON.parse(d.roots).sort()) === JSON.stringify(expectedRoots), `${mode}: the communities lens keeps the top containers`);

    await choose('kind');
    d = await data();
    check(Number(d.clusters) > 0, `${mode}: the domain lens has clusters (${d.clusters})`);
    check(JSON.stringify(JSON.parse(d.groups).sort()) === JSON.stringify(expectedGroups), `${mode}: the groups are the kinds of the leaves in each container (${expectedGroups.length})`);

    await choose('');
    d = await data();
    check(JSON.stringify(JSON.parse(d.roots).sort()) === JSON.stringify(expectedRoots), `${mode}: back on the containment lens`);
    const status = await evaluate(`document.getElementById('status').textContent`);
    check(!/refused|error/i.test(status), `${mode}: no error in the status (${status})`);
  }
  failed = page.checks.some(c => !c.ok);
} catch (error) {
  console.error(error);
} finally {
  running.close();
  process.exit(failed ? 1 : 0);
}
