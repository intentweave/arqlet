// The Grouping, Leaf shape and Colour by controls of the cluster overview page (ADR 0034 sections 1, 13, 14, 17), in a real Chrome and
// in both engine modes (the WASM worker and the backend): every grouping gives another set of clusters than the default on the
// example, boxes are drawn with the answer's sizes, colouring gives a legend with a colour per value and a purity per cluster. Prints
// the numbers. Starts its own server and Chrome. Not part of CI (the engine-side checks, `overview-grouping.test.mjs` and
// `overview-appearance.test.mjs`, are).
// usage: node overview-appearance.mjs [source=code-10000] [modes=browser,backend]
import {launch} from './launch.mjs';
import {connect} from './cdp.mjs';
import {writeFileSync} from 'node:fs';

const wanted = process.argv[2] ?? 'code-10000';
const modes = (process.argv[3] ?? 'browser,backend').split(',');
const running = await launch({serverPort: 8797, debugPort: 9377});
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
  await evaluate(`(() => { const s = document.getElementById('source'); const o = [...s.options].find(o => o.value.includes(${JSON.stringify(wanted)})); s.value = o.value; s.dispatchEvent(new Event('change')); })()`);

  // Screenshots go to the folder named by SHOTS (default: none are written).
  const shot = async name => { if (!process.env.SHOTS) return; const {data} = await page.send('Page.captureScreenshot', {format: 'png'}); writeFileSync(`${process.env.SHOTS}/${name}.png`, Buffer.from(data, 'base64')); };
  const data = () => evaluate(`({...document.body.dataset})`);
  const done = (what, key, value) => waitFor(`!document.getElementById('run').disabled && document.body.dataset.${key} === ${JSON.stringify(value)}`, what, 600000);
  async function choose(id, value, key, expected, what) {
    await evaluate(`(() => { const g = document.getElementById(${JSON.stringify(id)}); g.value = ${JSON.stringify(value)}; g.dispatchEvent(new Event('change')); })()`);
    await waitFor(`document.getElementById('run').disabled`, `${what} starts`, 10000);
    await done(what, key, expected);
  }
  const grouping = (value, what) => choose('grouping', value, 'grouping', value || 'containment', what);
  const count = async () => { const d = await data(); return {clusters: Number(d.clusters), roots: JSON.parse(d.roots), groups: JSON.parse(d.groups)}; };

  for (const mode of modes) {
    console.log(mode);
    await evaluate(`(() => { const m = document.getElementById('mode'); m.value = ${JSON.stringify(mode)}; m.dispatchEvent(new Event('change')); document.getElementById('auto').checked = false; document.getElementById('progressive').checked = false; for (const id of ['leaf-shape', 'color-by', 'grouping']) document.getElementById(id).value = id === 'leaf-shape' ? 'disc' : ''; })()`);
    await evaluate(`document.getElementById('run').click()`);
    await done(`${mode}: the first layout`, 'grouping', 'containment');
    const base = await count();
    console.log(`  containment: ${base.clusters} clusters, ${base.roots.length} roots`);
    const seen = new Map([['containment', base]]);
    for (const name of ['fine', 'communities', 'top', 'kind']) {
      await grouping(name, `${mode}: ${name}`);
      const c = await count();
      seen.set(name, c);
      console.log(`  ${name}: ${c.clusters} clusters, ${c.roots.length} roots, ${c.groups.length} groups`);
      check(c.clusters > 0, `${mode}: ${name} has clusters`);
      check(c.clusters !== base.clusters || JSON.stringify(c.roots) !== JSON.stringify(base.roots), `${mode}: ${name} differs from the default (${c.clusters} against ${base.clusters} clusters)`);
    }
    check(seen.get('communities').roots.length !== base.roots.length, `${mode}: communities have other roots than the containment`);
    check(seen.get('fine').clusters > base.clusters, `${mode}: the split at 20 divides more (${seen.get('fine').clusters} against ${base.clusters})`);
    await shot(`${mode}-kind`);

    // Boxes and ports on the default grouping.
    await grouping('', `${mode}: back to the containment`);
    await choose('leaf-shape', 'box', 'leafShape', 'box', `${mode}: boxes`);
    let d = await data();
    console.log(`  boxes: ${d.boxes} leaves as boxes, ${d.edgeWeights} merged edges`);
    check(Number(d.boxes) > 0, `${mode}: leaves are boxes`);
    check(Number(d.edgeWeights) > 0, `${mode}: merged edges carry a count`);
    await choose('leaf-shape', 'ports', 'leafShape', 'ports', `${mode}: ports`);
    d = await data();
    check(Number(d.boxes) > 0, `${mode}: the ports level still draws boxes (${d.ports} ports; the example has none declared)`);

    // Colour by kind, and by the top-level container.
    await choose('leaf-shape', 'disc', 'leafShape', 'disc', `${mode}: discs`);
    await choose('color-by', 'top', 'colorBy', 'depth:0', `${mode}: coloured by top-level container`);
    d = await data();
    const legend = JSON.parse(d.legend);
    const tops = (await evaluate(`fetch(document.getElementById('source').value).then(r => r.json()).then(g => g.nodes.filter(n => !n.parentId).length)`));
    console.log(`  colour by top-level container: legend ${legend.length} values (graph has ${tops} roots), purity of ${d.purity} clusters`);
    check(legend.length === tops, `${mode}: one legend entry per top-level container`);
    check(Number(d.purity) > 0, `${mode}: purity is answered per cluster`);
    check(await evaluate(`document.querySelectorAll('#legend .k').length === ${legend.length}`), `${mode}: the legend is drawn`);
    await choose('color-by', 'kind', 'colorBy', 'kind', `${mode}: coloured by kind`);
    d = await data();
    console.log(`  colour by kind: ${d.legend}`);
    // Colour on a grouping that ignores the containment (the dimension `top`).
    await choose('grouping', 'communities', 'grouping', 'communities', `${mode}: communities, coloured`);
    await choose('color-by', 'top', 'colorBy', 'dimension:top', `${mode}: communities coloured by top-level container`);
    d = await data();
    console.log(`  communities coloured by top-level container: legend ${JSON.parse(d.legend).length} values`);
    check(JSON.parse(d.legend).length === tops, `${mode}: the flat lens colours by the dropped containment`);
    await shot(`${mode}-communities-coloured`);
    const status = await evaluate(`document.getElementById('status').textContent`);
    check(!/refused|error/i.test(status), `${mode}: no error in the status (${status})`);
    await choose('color-by', '', 'colorBy', '', `${mode}: colour off`);
    await grouping('', `${mode}: back to the default`);
  }
  failed = page.checks.some(c => !c.ok);
} catch (error) {
  console.error(error);
} finally {
  running.close();
  process.exit(failed ? 1 : 0);
}
