// The explorer's part of the browser walk (ADR 0047, section 9; taken over from the walk of #706 and cut to what this page offers: no
// organic drawing, no "keep every position" switch). Called by browser-walk.mjs once per server and theme with the page loaded.
// Each of the four views draws; a grouping, a collapse, a selection and a question
// work; a plain wheel over the drawing scrolls the page and ctrl with the wheel zooms it. Provisional.
export async function walkExplorer({send, evaluate, until, fail, pass, shot, label}) {
  const ready = what => until(() => evaluate(`document.getElementById('x-view').getAttribute('aria-busy') === 'false' && document.getElementById('x-status').textContent.length > 0`), `${label}, explorer ${what}`, 90000);
  const shapes = () => evaluate(`document.getElementById('x-canvas').querySelectorAll('rect,circle,line,path,polyline,text').length`);
  const nodes = () => evaluate(`document.querySelectorAll('#x-canvas g[data-node-id]').length`);
  const status = () => evaluate(`document.getElementById('x-status').textContent`);
  const click = selector => evaluate(`document.querySelector(${JSON.stringify(selector)}).click()`);
  const setValue = (id, value) => evaluate(`(() => { const s = document.getElementById(${JSON.stringify(id)}); s.value = ${JSON.stringify(value)}; s.dispatchEvent(new Event('change')); })()`);
  const rectOf = sel => evaluate(`JSON.stringify(document.querySelector(${JSON.stringify(sel)}).getBoundingClientRect())`).then(JSON.parse);
  const key = async (k, code, vk) => { await send('Input.dispatchKeyEvent', {type: 'keyDown', key: k, code, windowsVirtualKeyCode: vk}); await send('Input.dispatchKeyEvent', {type: 'keyUp', key: k, code, windowsVirtualKeyCode: vk}); };
  // Every end of a drawn route touches a drawn box (a node's rect or a container's frame).
  const looseEnds = () => evaluate(`(() => {
    const c = document.getElementById('x-canvas');
    const boxes = [...c.querySelectorAll('g[data-node-id] > rect, g[data-node-id] > ellipse, rect[data-container-id]')].map(r => ({x: +r.getAttribute('x'), y: +r.getAttribute('y'), w: +r.getAttribute('width'), h: +r.getAttribute('height')})).filter(b => b.w > 0);
    let bad = 0, total = 0;
    for (const p of c.querySelectorAll('polyline[data-route-id]:not(.route-hit)')) {
      const pts = p.getAttribute('points').trim().split(/\\s+/).map(q => q.split(',').map(Number));
      for (const q of [pts[0], pts[pts.length - 1]]) { total++; if (!boxes.some(b => q[0] >= b.x - 2 && q[0] <= b.x + b.w + 2 && q[1] >= b.y - 2 && q[1] <= b.y + b.h + 2)) bad++; }
    }
    return JSON.stringify({bad, total});
  })()`).then(JSON.parse);
  const needEnds = async what => {
    const e = await looseEnds();
    if (e.total === 0 || e.bad > 0) fail(`${label}, explorer ${what}: ${e.bad} of ${e.total} route ends touch no box`); else pass(`${label}, explorer ${what}: all ${e.total} route ends touch a box`);
  };
  // Every drawn label fits its box (or is ellipsised).
  const labelsFit = what => evaluate(`(() => {
    const bad = []; let n = 0;
    for (const g of document.querySelectorAll('#x-canvas g[data-node-id], #x-canvas g:has(> rect[data-place])')) {
      const t = [...g.children].find(x => x.tagName === 'text' && !x.classList.contains('x-count')), r = [...g.children].find(x => x.tagName === 'rect' && !x.classList.contains('lw-hit') && !x.classList.contains('x-ring'));
      if (!t || !r) continue;
      n++;
      const tw = t.getComputedTextLength(), rw = +r.getAttribute('width');
      if (tw > rw - 2) bad.push(t.textContent + ' ' + Math.round(tw) + '>' + Math.round(rw));
    }
    return JSON.stringify({n, bad});
  })()`).then(JSON.parse).then(r => r.n === 0 || r.bad.length ? fail(`${label}, explorer ${what}: ${r.bad.length} of ${r.n} labels wider than their box: ${r.bad.slice(0, 3)}`) : pass(`${label}, explorer ${what}: all ${r.n} labels fit their boxes`));

  await evaluate(`document.documentElement.style.scrollBehavior = 'auto'; document.getElementById('explorer').scrollIntoView()`);
  for (const view of ['network', 'lineages', 'lenses', 'around']) {
    await click(`#x-views button[data-view=${view}]`);
    await ready(view);
    const text = await status();
    if (/refused|could not/i.test(text)) { fail(`${label}, explorer ${view}: ${text}`); continue; }
    const n = await shapes();
    if (n < 10) { fail(`${label}, explorer ${view}: nothing was drawn (${n} shapes)`); continue; }
    if (!(await evaluate(`document.getElementById('x-text').textContent.length > 0`))) { fail(`${label}, explorer ${view}: the text view is empty`); continue; }
    pass(`${label}, explorer ${view}: ${n} shapes, "${text.slice(0, 60)}..."`);
    if (view !== 'lineages') await labelsFit(view);
    await shot(`explorer-${view}`);
    if (view === 'network') {
      await needEnds('network, advisor and influence');
      // An aspect on adds boxes; off again, the drawing has its first number of boxes.
      const before = await nodes();
      await click('#x-aspect-workplace'); await ready('workplace on');
      const during = await nodes();
      if (!(during > before)) fail(`${label}, explorer network: switching on "where they worked" changed ${before} boxes to ${during}`);
      else pass(`${label}, explorer network: an aspect on, ${before} to ${during} boxes`);
      await needEnds('network, with workplaces');
      await click('#x-aspect-workplace'); await ready('workplace off');
      if ((await nodes()) !== before) fail(`${label}, explorer network: with the aspect off again the drawing has ${await nodes()} boxes, not ${before}`);
      // A prepared question outlines its answer.
      await setValue('x-query', 'nobel');
      await until(() => evaluate(`document.querySelectorAll('#x-canvas g.hit').length > 0`), `${label}, explorer network: the question's answer is outlined`);
      pass(`${label}, explorer network: a question outlines ${await evaluate(`document.querySelectorAll('#x-canvas g.hit').length`)} boxes`);
      await setValue('x-query', '');
      // Keyboard: Enter on a focused box lists its relations; Escape clears.
      await evaluate(`document.querySelector('#x-canvas g[data-node-id]').focus()`);
      await key('Enter', 'Enter', 13);
      await until(() => evaluate(`document.querySelectorAll('#x-detail li').length > 0`), `${label}, explorer network: Enter selects a box`);
      pass(`${label}, explorer network: Enter on a focused box lists its relations`);
      await key('Escape', 'Escape', 27);
      await until(() => evaluate(`/Nothing selected/.test(document.getElementById('x-detail').textContent)`), `${label}, explorer network: Escape clears the selection`);
      // The wheel: a plain wheel over the drawing scrolls the page and does not zoom; ctrl with the wheel zooms the drawing.
      await evaluate(`document.getElementById('x-view').scrollIntoView({block: 'start'})`);
      const r = await rectOf('#x-view');
      const at = {x: Math.round(r.left + r.width * 0.3), y: Math.round(r.top + Math.min(r.height * 0.3, 150))};
      const wide = () => evaluate(`document.getElementById('x-canvas').getBoundingClientRect().width`);
      const w0 = await wide(), y0 = await evaluate(`scrollY`);
      await send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: at.x, y: at.y});
      await send('Input.dispatchMouseEvent', {type: 'mouseWheel', x: at.x, y: at.y, deltaX: 0, deltaY: 240, modifiers: 0});
      await until(async () => (await evaluate(`scrollY`)) > y0 || (await evaluate(`document.getElementById('x-view').scrollTop`)) > 0, `${label}, explorer network: a plain wheel scrolls`);
      if (Math.abs((await wide()) - w0) > 1) fail(`${label}, explorer network: a plain wheel zoomed the drawing`); else pass(`${label}, explorer network: a plain wheel over the drawing scrolls and does not zoom`);
      await send('Input.dispatchMouseEvent', {type: 'mouseWheel', x: at.x, y: at.y, deltaX: 0, deltaY: -120, modifiers: 2});
      await until(async () => (await wide()) > w0 * 1.2, `${label}, explorer network: ctrl+wheel zooms`);
      pass(`${label}, explorer network: ctrl+wheel zooms the drawing`);
      await click('#x-zoom-fit');
      // A grouping as containers: a group collapses with Space on its header and expands with Enter.
      await setValue('x-group', 'employer'); await ready('grouping as containers');
      if (!(await evaluate(`document.querySelectorAll('#x-canvas rect[data-container-id]').length > 1`))) fail(`${label}, explorer network: no containers drawn`);
      await needEnds('network, grouped as containers');
      const header = `#x-canvas text[data-container-id][aria-expanded=true]`;
      const boxesBefore = await nodes();
      await evaluate(`document.querySelector(${JSON.stringify(header)}).focus()`);
      await key(' ', 'Space', 32);
      await until(() => evaluate(`document.querySelectorAll('#x-canvas g.x-collapsed[aria-expanded=false]').length === 1 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: Space on a group header collapses it`);
      await needEnds('network, one group collapsed');
      await key('Enter', 'Enter', 13);
      await until(() => evaluate(`document.querySelectorAll('#x-canvas g.x-collapsed').length === 0 && document.getElementById('x-view').getAttribute('aria-busy') === 'false'`), `${label}, explorer network: Enter on a collapsed box expands it`);
      if ((await nodes()) !== boxesBefore) fail(`${label}, explorer network: expanding did not bring every box back`); else pass(`${label}, explorer network: a group collapses and expands from the keyboard`);
      await setValue('x-group', ''); await ready('no grouping');
    }
    if (view === 'lenses') {
      // Another lens keeps the held person in place: the status says where they stood.
      const buttons = await evaluate(`document.querySelectorAll('#x-controls button').length`);
      await evaluate(`document.querySelectorAll('#x-controls button')[1].click()`);
      await ready('second lens');
      if (buttons < 5 || !/stood at/.test(await status())) fail(`${label}, explorer lenses: the held person's place is not reported (${await status()})`); else pass(`${label}, explorer lenses: ${buttons} lenses, the held person's place is reported`);
    }
    if (view === 'around') {
      const before = await nodes();
      const open = await evaluate(`document.querySelectorAll('#x-text ul button').length`);
      if (!open) fail(`${label}, explorer around: no open end is offered`);
      else {
        await evaluate(`document.querySelector('#x-text ul button').click()`);
        await until(async () => (await nodes()) > before && (await evaluate(`document.getElementById('x-view').getAttribute('aria-busy') === 'false'`)), `${label}, explorer around: opening an end adds nodes`, 60000);
        pass(`${label}, explorer around: an open end opened, ${before} to ${await nodes()} boxes`);
      }
    }
  }
}
