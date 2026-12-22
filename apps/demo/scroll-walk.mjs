// The browser walk of the scrolling page's sections (ADR 0047, section 9.6), called by browser-walk.mjs once per server and theme, and a
// second time with `reduced: true` (prefers-reduced-motion emulated through the DevTools protocol). It scrolls with `scrollIntoView`
// and `scrollTo`, reads `data-section`, `data-beat` and `data-camera` from the page, and counts the requests at the worker
// (`globalThis.__engineStats`, engine-host.js). Provisional.
export async function walkSections({base, tour, send, evaluate, until, fail, pass, shot, label, reduced = false, problems}) {
  const check = (ok, message) => ok ? pass(`${label}: ${message}`) : fail(`${label}: ${message}`);
  const stats = () => evaluate(`JSON.stringify({requests: [...__engineStats.requests], opened: __engineStats.opened, closed: __engineStats.closed})`).then(JSON.parse);
  const count = async op => (await stats()).requests.filter(o => o === op).length;
  const sleep = ms => new Promise(r => setTimeout(r, ms));
  const stage = id => `document.querySelector('.stage[data-section=${JSON.stringify(id)}]')`;
  const beatOf = id => evaluate(`${stage(id)}.dataset.beat`);
  const cameraOf = id => evaluate(`${stage(id)}.dataset.camera`);
  const drawingOf = id => evaluate(`(() => { const s = ${stage(id)}.querySelector('svg.drawing:not([hidden])'); return s ? s.outerHTML.replace(' swap"', '"') : ''; })()`); // `swap` is the class of the 200 ms fade-in
  const busy = id => evaluate(`${stage(id)}.getAttribute('aria-busy') === 'true'`);
  const goBeat = async (id, k) => {
    await evaluate(`document.getElementById(${JSON.stringify(`${id}-b${k}`)}).scrollIntoView({block: 'center', behavior: 'instant'})`);
    await until(async () => (await beatOf(id)) === String(k) && !(await busy(id)), `${label}, ${id}: beat ${k} is shown`, 90000);
  };
  // The page scrolls smoothly (`scroll-behavior: smooth`); the walk reads the state after a jump, so it asks for jumps.
  const noSmooth = () => evaluate(`document.documentElement.style.scrollBehavior = 'auto'`);
  const load = async id => {
    await send('Page.navigate', {url: `${base}/?walk=${Date.now()}#${id}`});
    await until(() => evaluate(`document.documentElement.dataset.ready === 'true'`), `${label}: ${id} loads`, 60000);
    await noSmooth();
  };
  const inView = selector => evaluate(`(() => { const r = document.querySelector(${JSON.stringify(selector)}).getBoundingClientRect(); return r.bottom > 0 && r.top < innerHeight; })()`);
  const keyframes = {};

  // --- Burst of scroll events: nothing fires an edit, a query or an expansion while the page passes over the sections.
  await send('Page.navigate', {url: `${base}/?burst=${Date.now()}`});
  await until(() => evaluate(`document.documentElement.dataset.ready === 'true'`), `${label}: the page loads`, 60000);
  await noSmooth();
  const total = await evaluate(`document.documentElement.scrollHeight`);
  for (let y = 0; y <= total; y += Math.round(total / 40)) { await evaluate(`scrollTo({top: ${y}, behavior: 'instant'})`); await sleep(12); }
  for (let y = total; y >= 0; y -= Math.round(total / 40)) { await evaluate(`scrollTo({top: ${y}, behavior: 'instant'})`); await sleep(12); }
  await sleep(500);
  // A pass over the whole page may warm the sections it passes (each opens its first beat), but no request is sent twice and none by a scroll event
  // (80 events here): at most as many of each op as the tour holds, plus the explorer's.
  const sent = (await stats()).requests, allowed = {};
  for (const st of tour.steps) for (const r of st.requests) allowed[r.op] = (allowed[r.op] ?? 0) + 1;
  const tooMany = Object.entries(Object.groupBy ? Object.groupBy(sent, o => o) : {}).filter(([op, list]) => list.length > (allowed[op] ?? 0) + 8).map(([op, list]) => `${op} ${list.length}`);
  check(tooMany.length === 0 && sent.length < 80, `a burst of 80 scroll events sent ${sent.length} requests and no operation more often than the tour holds it plus the explorer's (${tooMany.join(', ')})`);

  for (const step of tour.steps) {
    const id = step.id;
    try {
      await load(id);
      await until(async () => (await beatOf(id)) === '0' && !(await busy(id)) && (await cameraOf(id)).length > 0, `${label}, ${id}: the first beat is drawn`, 90000);
      await sleep(300);
      check(await inView(`#${id} h2`), `#${id} shows its heading`);
      await sleep(400);
      check((await evaluate(`document.body.dataset.section`)) === id, `data-section is ${id} (${await evaluate(`document.body.dataset.section`)})`);
      const summary = await evaluate(`${stage(id)}.querySelector('.summary').textContent`);
      const shapes = await evaluate(`${stage(id)}.querySelectorAll('svg.drawing:not([hidden]) rect, svg.drawing:not([hidden]) circle, svg.drawing:not([hidden]) path, svg.drawing:not([hidden]) polyline, svg.drawing:not([hidden]) line').length`);
      check(!/failed|refused by|could not/i.test(summary) && shapes >= 3, `${id}: ${shapes} shapes, "${summary.slice(0, 160)}..."`);
      check((await evaluate(`document.querySelector('#${id} .text').textContent.length > 0`)), `${id}: the text view is not empty`);
      // The first beat as the caption's middle shows it: the camera is a function of the position, so the same position gives the same camera.
      await goBeat(id, 0);
      await sleep(200);
      const first = {camera: await cameraOf(id), drawing: await drawingOf(id)};
      keyframes[id] = [first.camera];
      await shot(`section-${id}-b0`);
      // The beats in order, then back to the first: the same camera and the same drawing as the first visit.
      const afterBeat = [];
      for (let k = 1; k < step.beats.length; k++) {
        await goBeat(id, k);
        await sleep(200);
        afterBeat.push({camera: await cameraOf(id), drawing: await drawingOf(id)});
        keyframes[id].push(afterBeat.at(-1).camera);
        await shot(`section-${id}-b${k}`);
      }
      const camerasDiffer = afterBeat.some(a => a.camera !== first.camera);
      check(camerasDiffer, `${id}: the camera moves between beats`);
      // Every keyframe is known by now (the beats were visited): the first beat from here, then once more after another beat, is the same state.
      await goBeat(id, 0);
      await sleep(250);
      first.camera = await cameraOf(id); first.drawing = await drawingOf(id);
      await goBeat(id, 1);
      await goBeat(id, 0);
      await sleep(250);
      check((await cameraOf(id)) === first.camera, `${id}: back at the first beat the camera is as on the first visit (${first.camera} then ${await cameraOf(id)})`);
      const again = await drawingOf(id);
      const at = [...again].findIndex((c, i) => c !== first.drawing[i]);
      check(again === first.drawing, `${id}: back at the first beat the drawing is the same text${at < 0 ? '' : ` (differs at ${at}: ${JSON.stringify(first.drawing.slice(Math.max(0, at - 60), at + 60))} then ${JSON.stringify(again.slice(Math.max(0, at - 60), at + 60))})`}`);
      if (reduced) {
        // With reduced motion the camera has only the keyframe values: halfway between two beats it is still one of them.
        const caption = `document.getElementById(${JSON.stringify(`${id}-b0`)})`;
        await evaluate(`${caption}.scrollIntoView({block: 'start'}); scrollBy(0, ${caption}.getBoundingClientRect().height * 0.2)`);
        await sleep(300);
        const now = await cameraOf(id);
        check(keyframes[id].includes(now), `${id}: reduced motion keeps the camera on a keyframe (${now})`);
      }
      // Keyboard: the graphic is focusable and Escape in it returns the focus to the section heading.
      await evaluate(`${stage(id)}.querySelector('svg.drawing:not([hidden])').focus()`);
      await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
      await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
      check(await evaluate(`document.activeElement === document.querySelector('#${id} h2')`), `${id}: Escape in the graphic returns the focus to the heading`);
      // Next beat button.
      await evaluate(`document.querySelector('#${id}-b0 [data-go=next]').click()`);
      await until(async () => (await beatOf(id)) === '1' && !(await busy(id)), `${label}, ${id}: the next-beat button`, 60000);
      pass(`${label}: ${id}: the next-beat button scrolls to beat 1`);
    } catch (error) {
      fail(`${label}, ${id}: ${error.message}`);
    }
  }

  // --- The requests of each section, counted at the worker, on a fresh load of each.
  try {
    // import: one import and one scene across b0 to b2.
    await load('import'); await until(async () => (await beatOf('import')) === '0' && !(await busy('import')), `${label}: import b0`, 90000);
    const before = await stats();
    for (const k of [1, 2, 0]) await goBeat('import', k);
    const after = await stats();
    // Going to b2 brings the next section within one screen, which opens its first beat (`warm`): those requests, and no other, are allowed.
    const next = tour.steps[tour.steps.findIndex(x => x.id === 'import') + 1];
    const warmOps = (next.warm ?? [0]).map(i => next.requests[i].op);
    const added = after.requests.slice(before.requests.length);
    // Only the kinds of request of that warm-up (which section is near when decides how often: a section is warmed once, so the count is bounded by two screens).
    check(added.length <= 2 * warmOps.length && added.every(o => warmOps.includes(o)), `import: no request at b1, b2 or back besides the next section's warm-up (${added.join(' ')} sent; the next section warms ${warmOps.join(' ')})`);
    check((await count('import')) <= 2 && (await count('scene')) <= 2, `import: its own import and scene, at most the next section's (${await count('import')} imports, ${await count('scene')} scenes in all)`);
    // edit: no add before b1, one at b1, the refused one at b2, none on the way back and forward again.
    await load('edit'); await until(async () => (await beatOf('edit')) === '0' && !(await busy('edit')), `${label}: edit b0`, 90000);
    check((await count('add')) === 0, 'edit: no add before beat 1');
    await goBeat('edit', 1);
    check((await count('add')) === 1, `edit: one add at beat 1 (${await count('add')})`);
    const text1 = await evaluate(`${stage('edit')}.querySelector('.summary').textContent`);
    check(/\d+ of \d+ boxes that existed before the edit kept their position/.test(text1), `edit: the text counts the boxes that kept their place`);
    await goBeat('edit', 2);
    check((await count('add')) === 2, `edit: the refused add at beat 2 (${await count('add')})`);
    await until(async () => /refused/.test(await evaluate(`${stage('edit')}.querySelector('.summary').textContent`)), `${label}, edit: the refusal is shown as text`, 20000);
    pass(`${label}: edit: the refusal is shown as text`);
    await goBeat('edit', 0); await goBeat('edit', 1); await goBeat('edit', 2);
    check((await count('add')) === 2, `edit: scrolling back and forward sends no second add (${await count('add')})`);
    // drill-down: the expand request after b1, once.
    await load('drill-down'); await until(async () => (await beatOf('drill-down')) === '0' && !(await busy('drill-down')) && (await cameraOf('drill-down')).length > 0, `${label}: drill-down b0`, 90000);
    const discs0 = await drawingOf('drill-down');
    const overviews0 = await count('overview');
    await goBeat('drill-down', 1);
    await evaluate(`(() => { const b = document.getElementById('drill-down-b1').getBoundingClientRect(); scrollBy(0, b.height * 0.7 - (innerHeight / 2 - b.top)); })()`);
    try {
      await until(async () => (await evaluate(`${stage('drill-down')}.querySelector('svg.drawing:not([hidden])').dataset.drawing`)) === 'overview:1', `${label}: the opened container is drawn`, 40000);
    } catch (error) {
      throw Error(`${error.message}; state: ${await evaluate(`[...document.querySelectorAll('.stage[data-section=drill-down] svg.drawing')].map(s => s.dataset.drawing + (s.hidden ? ' hidden' : '')).join(', ') + ' beat=' + ${stage('drill-down')}.dataset.beat + ' busy=' + ${stage('drill-down')}.getAttribute('aria-busy') + ' y=' + scrollY + ' b1=' + Math.round(document.getElementById('drill-down-b1').getBoundingClientRect().top) + '/' + Math.round(document.getElementById('drill-down-b1').getBoundingClientRect().height) + ' ' + ${stage('drill-down')}.querySelector('.summary').textContent.slice(0, 80)`)}`);
    }
    check((await count('overview')) === overviews0 + 1, `drill-down: the expand request was sent once (${await count('overview') - overviews0})`);
    check((await drawingOf('drill-down')) !== discs0, 'drill-down: the discs after opening differ from those before');
    await goBeat('drill-down', 0);
    await until(async () => (await evaluate(`${stage('drill-down')}.querySelector('svg.drawing:not([hidden])').dataset.drawing`)) === 'overview:0', `${label}: the shut cut returns`, 30000);
    // The camera is the position's: the viewBox is left out of the comparison.
    const bare = text => text.replace(/ viewBox="[^"]*"/, '');
    const discsAgain = bare(await drawingOf('drill-down'));
    const where = [...discsAgain].findIndex((c, i) => c !== bare(discs0)[i]);
    check(discsAgain === bare(discs0), `drill-down: scrolling back restores the discs before${where < 0 ? '' : ` (differs at ${where}: ${JSON.stringify(bare(discs0).slice(Math.max(0, where - 50), where + 50))} then ${JSON.stringify(discsAgain.slice(Math.max(0, where - 50), where + 50))})`}`);
    // Going back brings the lenses section within one screen, which opens its first beat (`warm`, one overview request).
    check((await count('overview')) <= overviews0 + 2, `drill-down: going back sent no second expansion (${await count('overview') - overviews0} overview requests since the first beat)`);
    // query: sent at b0 or b1, the highlighted nodes are in view.
    await load('query'); await until(async () => (await beatOf('query')) === '0' && !(await busy('query')), `${label}: query b0`, 90000);
    await goBeat('query', 1);
    check((await count('query')) === 1, `query: one query (${await count('query')})`);
    const hits = await evaluate(`${stage('query')}.querySelectorAll('svg.drawing:not([hidden]) g.hit').length`);
    check(hits >= 2, `query: ${hits} nodes are highlighted`);
    // lens-expression: one session opened, and closed when the section is two screens away.
    const opened0 = (await stats()).opened, closed0 = (await stats()).closed;
    await load('lens-expression'); await until(async () => (await beatOf('lens-expression')) === '0' && !(await busy('lens-expression')), `${label}: lens b0`, 90000);
    await goBeat('lens-expression', 1);
    check(/stopped at its limit/.test(await evaluate(`${stage('lens-expression')}.querySelector('.summary').textContent`)), 'lens-expression: the summary names the limit');
    check((await stats()).opened - opened0 === 1, `lens-expression: one session opened (${(await stats()).opened - opened0})`);
    await evaluate(`scrollTo(0, 0)`);
    await until(async () => (await stats()).closed - closed0 >= 1, `${label}: the session closes when the section is far`, 30000);
    pass(`${label}: lens-expression: the session closed when the section was two screens away`);
    // partial: expanding once at b1, not at b0.
    await load('partial'); await until(async () => (await beatOf('partial')) === '0' && !(await busy('partial')), `${label}: partial b0`, 90000);
    check((await count('expandScope')) === 0, 'partial: no expansion at beat 0');
    await goBeat('partial', 1);
    // An expansion is one request per round of demand (the page answers the engine's block requests): at least one, and none more on the way back and forward.
    const expansions = await count('expandScope');
    check(expansions >= 1, `partial: the expansion at beat 1 (${expansions} requests, one per round of demand)`);
    await goBeat('partial', 0); await goBeat('partial', 1);
    check((await count('expandScope')) === expansions, 'partial: going back and forward sent no second expansion');
  } catch (error) {
    fail(`${label}, requests: ${error.message}`);
  }
  void problems;
}
