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
    try {
      await until(async () => (await beatOf(id)) === String(k) && !(await busy(id)), `${label}, ${id}: beat ${k} is shown`, 90000);
    } catch (error) {
      throw Error(`${error.message}; state: beat ${await beatOf(id)}, busy ${await busy(id)}, y ${await evaluate('scrollY')}, summary "${(await evaluate(`${stage(id)}.querySelector('.summary').textContent`)).slice(0, 120)}"`);
    }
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
  // Every box drawn lies inside the visible stage (the svg's own rectangle, which the viewBox fills at its aspect ratio): the camera of a beat with `camera.all`
  // shows its whole drawing. Tolerance of 2 px for stroke widths and rounding.
  const outside = id => evaluate(`JSON.stringify((() => { const s = document.querySelector('.stage[data-section=${JSON.stringify(id)}] svg.drawing:not([hidden])'); if (!s) return ['no drawing'];
    const v = s.getBoundingClientRect(), tol = 2, out = [];
    for (const g of s.querySelectorAll('g[data-node-id]')) { const r = g.getBoundingClientRect(); if (r.width === 0 && r.height === 0) continue;
      if (r.left < v.left - tol || r.top < v.top - tol || r.right > v.right + tol || r.bottom > v.bottom + tol) out.push(g.dataset.nodeId + ' ' + [r.left - v.left, r.top - v.top, v.right - r.right, v.bottom - r.bottom].map(Math.round).join('/')); }
    return out; })())`).then(JSON.parse);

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

  // The hero (9.10): the camera of the first section goes from the whole object to the group Orders and back, and the drawing is the one of the tone.
  try {
    await load('top');
    await until(async () => (await beatOf('top')) === '0' && (await cameraOf('top')).length > 0, `${label}, top: the first beat is drawn`, 90000);
    await sleep(300);
    await goBeat('top', 0); await sleep(400);
    const whole = await cameraOf('top');
    await goBeat('top', 1); await sleep(400);
    const near = await cameraOf('top');
    const [, , w0, h0] = whole.split(' ').map(Number), [, , w1, h1] = near.split(' ').map(Number);
    check(w1 * h1 < w0 * h0 / 2, `top: beat 1 zooms into Orders (${whole} then ${near})`);
    const shown = await evaluate(`JSON.stringify([...document.querySelectorAll('#top svg.hero-svg')].filter(v => v.getClientRects().length).map(v => v.dataset.sheet + ':' + v.getAttribute('viewBox')))`).then(JSON.parse);
    check(shown.length === 1 && shown[0].endsWith(near), `top: one hero drawing shows, with the camera's view box (${shown})`);
    await goBeat('top', 0); await sleep(400);
    check((await cameraOf('top')) === whole, 'top: back at the first beat the camera is the whole object again');
  } catch (error) { check(false, `top: ${error.message}`); }

  for (const step of tour.steps.filter(x => !['galaxy', 'force'].includes(x.view?.type)).filter(x => !process.env.WALK_ONLY || process.env.WALK_ONLY.split(',').includes(x.id))) { // WALK_ONLY=a,b: only those sections' beats (while developing)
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
      // The overview drawings (#1089): the discs come after the routes in the document (drawn over them), each route has a colour of its own
      // (not the one grey) and is thicker than a hairline, and a route of the engine is a path with curves (no polyline).
      const ov = await evaluate(`JSON.stringify((() => { const s = document.querySelector('#${id} svg.drawing:not([hidden])'), g = s?.querySelector('g.overview-edges'); if (!g) return null;
        const kids = [...g.children], strokes = new Set(kids.map(k => k.getAttribute('stroke')));
        return {routes: kids.length, curved: kids.filter(k => /Q/.test(k.getAttribute('d') ?? '')).length, colours: strokes.size, width: Number(g.getAttribute('stroke-width')), discsAfter: [...s.children].indexOf(s.querySelector('circle.disc')) > [...s.children].indexOf(g), thin: Number(s.querySelector('circle.disc')?.getAttribute('stroke-width')) }; })())`).then(JSON.parse);
      if (ov) check(ov.discsAfter && ov.width > ov.thin && (ov.routes === 0 || ov.colours >= 2), `${id}: overview routes under the discs, coloured per source (${ov.colours} colours), thicker than the disc outline (${ov.width} > ${ov.thin}), ${ov.curved} of ${ov.routes} rounded`);
      // The liquid style (#1097): a toggle (default off: the rounded routes of #1090 are drawn), and with it on bridges for neighbouring pairs and faint lines for the rest,
      // under the discs, no arrows, and no bridge's outline enters a disc that is not one of its two ends, holds one of them or lies inside one of them.
      const toggle = await evaluate(`!!document.querySelector('#${id} .style-toggle')`);
      if (toggle) {
        const state = () => evaluate(`JSON.stringify((() => { const s = document.querySelector('#${id} svg.drawing:not([hidden])'), g = s?.querySelector('g.overview-liquid'); const bs = [...document.querySelectorAll('#${id} .style-toggle button')];
          return {routes: !!s?.querySelector('g.overview-edges'), liquid: !!g, pressed: bs.map(b => b.getAttribute('aria-pressed')), active: document.activeElement?.dataset?.style ?? null, swap: !!s?.classList.contains('swap')}; })())`).then(JSON.parse);
        const off = await state();
        check(off.liquid && !off.routes && off.pressed.join() === 'false,true,false', `${id}: the liquid style is the default on load (${JSON.stringify(off)})`);
        await evaluate(`document.querySelector('#${id} .style-toggle button[data-style=rounded]').click()`);
        await sleep(200);
        const rounded = await state();
        check(rounded.routes && !rounded.liquid && rounded.pressed.join() === 'true,false,false', `${id}: the toggle still gives the rounded routes (${JSON.stringify(rounded)})`);
        // By keyboard: focus the liquid button and press Enter.
        await evaluate(`document.querySelector('#${id} .style-toggle button[data-style=liquid]').focus()`);
        await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r'});
        await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
        await sleep(reduced ? 100 : 300);
        const on = await state();
        check(on.liquid && !on.routes && on.pressed.join() === 'false,true,false' && on.active === 'liquid', `${id}: Enter on the focused toggle switches to the liquid style (${JSON.stringify(on)})`);
        if (reduced) check(!on.swap, `${id}: reduced motion: the switch is instant (no fade class)`);
      }
      const lq = await evaluate(`JSON.stringify((() => { const s = document.querySelector('#${id} svg.drawing:not([hidden])'), g = s?.querySelector('g.overview-liquid'); if (!g) return null;
        const discs = new Map([...s.querySelectorAll('circle.disc')].map(c => [c.dataset.nodeId, {x: +c.getAttribute('cx'), y: +c.getAttribute('cy'), r: +c.getAttribute('r')}]));
        const holds = (o, i) => Math.hypot(o.x - i.x, o.y - i.y) + i.r <= o.r + 1e-6;
        let kinds = {bridge: 0, faint: 0}, crossing = 0, missing = 0, thin = 0;
        for (const p of g.children) {
          kinds[p.dataset.kind] = (kinds[p.dataset.kind] ?? 0) + 1;
          const a = discs.get(p.dataset.a), b = discs.get(p.dataset.b);
          if (!a || !b) { missing++; continue; }
          if (p.dataset.kind === 'faint') { if (p.getAttribute('stroke-width') === '1' && p.getAttribute('vector-effect') === 'non-scaling-stroke' && Number(p.getAttribute('stroke').split(',')[3]?.replace(')', '')) <= 0.35) thin++; continue; }
          const total = p.getTotalLength();
          for (let i = 0; i <= 120; i++) {
            const q = p.getPointAtLength(total * i / 120);
            for (const [id, o] of discs) if (o !== a && o !== b && !holds(o, a) && !holds(o, b) && !holds(a, o) && !holds(b, o) && Math.hypot(q.x - o.x, q.y - o.y) < o.r - 1e-6) crossing++;
          }
        }
        return {pairs: g.children.length, kinds, crossing, missing, thin, arrows: s.querySelectorAll('g.overview-arrows').length, discsAfter: [...s.children].indexOf(s.querySelector('circle.disc')) > [...s.children].indexOf(g)}; })())`).then(JSON.parse);
      if (lq) check(lq.discsAfter && lq.crossing === 0 && lq.missing === 0 && lq.kinds.bridge >= 1 && lq.thin === lq.kinds.faint && lq.arrows === 0, `${id}: liquid style: ${JSON.stringify(lq.kinds)} (${lq.thin} faint lines, 1 px, low opacity), ${lq.crossing} bridge points inside a third disc, no arrows, under the discs`);
      if (toggle) {
        await evaluate(`document.querySelector('#${id} .style-toggle button[data-style=rounded]').click()`);
        await sleep(200);
        const back = await evaluate(`!!document.querySelector('#${id} svg.drawing:not([hidden]) g.overview-edges') && !document.querySelector('#${id} svg.drawing:not([hidden]) g.overview-liquid')`);
        check(back, `${id}: the toggle back gives the rounded routes again`);
        await evaluate(`document.querySelector('#${id} .style-toggle button[data-style=liquid]').click()`);
        await sleep(200);
        // Flowing edges (#1108): the faint lines of the liquid style flow from the source to the target (the dashes move, a CSS animation), or with reduced motion stand
        // still (no animation, static dashes, a small arrowhead for the direction). Only the pairs with one direction flow.
        // The walk waits up to 3 s for the first movement: a loaded runner may draw no frame within 250 ms.
        const fl = await evaluate(`(async () => JSON.stringify(await (async () => { const s = document.querySelector('#${id} svg.drawing:not([hidden])'); const ps = [...s.querySelectorAll('g.overview-liquid path.faint, g.overview-liquid line.faint')];
          const flowing = ps.filter(p => p.classList.contains('lw-flow')), dashed = ps.filter(p => p.getAttribute('stroke-dasharray')), arrows = ps.filter(p => p.getAttribute('marker-end')), oneWay = ps.length, both = ps.filter(p => p.dataset.way === 'both'), pairs = new Set(both.map(p => [p.dataset.a, p.dataset.b].join()));
          const a = flowing[0]; const off = () => a ? getComputedStyle(a).strokeDashoffset : null; const o1 = off(); for (let i = 0; i < ${reduced ? 1 : 12} && off() === o1; i++) await new Promise(r => setTimeout(r, 250)); const o2 = off();
          return {oneWay, bothLines: both.length, bothPairs: pairs.size, bothFrom: new Set(both.map(p => p.dataset.a + '|' + p.dataset.b + '|' + p.dataset.from)).size, total: ps.length, flowing: flowing.length, dashed: dashed.length, arrows: arrows.length, animated: flowing.filter(p => getComputedStyle(p).animationName === 'lw-flow' && p.getAnimations().length > 0).length, moved: o1 !== o2, anyAnimation: ps.filter(p => p.getAnimations().length > 0).length}; })()))()`).then(JSON.parse);
        if (reduced) check(fl.total > 0 && fl.flowing === 0 && fl.anyAnimation === 0 && fl.dashed === fl.oneWay && fl.dashed === fl.arrows && !fl.moved, `${id}: reduced motion: the faint lines stand still (no animation), ${fl.dashed} static dashed lines with an arrowhead (${JSON.stringify(fl)})`);
        else check(fl.flowing === fl.oneWay && fl.animated === fl.flowing && (fl.flowing === 0 || fl.moved) && fl.arrows === 0, `${id}: the faint lines flow: ${fl.flowing} of ${fl.total} animated, the dash offset moves (${JSON.stringify(fl)})`);
        // Pairs with edges both ways (decision of 2026-12-22): two lines each, one per direction, from different sources.
        check(fl.bothPairs > 0 && fl.bothLines === 2 * fl.bothPairs && fl.bothFrom === fl.bothLines, `${id}: ${fl.bothPairs} faint pairs with edges both ways are drawn as ${fl.bothLines} lines, one per direction`);
        // Hierarchical bundling (#1109): the third choice, by keyboard (focus, Enter), one strand per edge from its source disc to its target disc, in the colour of the
        // source, 1.5 px, under the discs, flowing like the faint lines (or still with an arrowhead), and Space on the first button goes back to the rounded routes.
        await evaluate(`document.querySelector('#${id} .style-toggle button[data-style=bundled]').focus()`);
        await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13, text: '\r'});
        await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Enter', code: 'Enter', windowsVirtualKeyCode: 13});
        await sleep(reduced ? 150 : 400);
        const bd = await evaluate(`(async () => JSON.stringify(await (async () => { const s = document.querySelector('#${id} svg.drawing:not([hidden])'), g = s?.querySelector('g.overview-bundled'); if (!g) return null;
          const discs = new Map([...s.querySelectorAll('circle.disc')].map(c => [c.dataset.nodeId, {x: +c.getAttribute('cx'), y: +c.getAttribute('cy'), r: +c.getAttribute('r')}]));
          const ps = [...g.children]; let onSource = 0, onTarget = 0, trimmed = 0, missing = 0, finite = 0; const both = [];
          for (const p of ps) { const a = discs.get(p.dataset.source), b = discs.get(p.dataset.target); if (!a || !b) { missing++; continue; }
            const n = p.getTotalLength(), q0 = p.getPointAtLength(0), q1 = p.getPointAtLength(n);
            if (Math.abs(Math.hypot(q0.x - a.x, q0.y - a.y) - a.r) < 0.01 * a.r + 0.01) onSource++; if (Math.abs(Math.hypot(q1.x - b.x, q1.y - b.y) - b.r) < 0.01 * b.r + 0.01) onTarget++; if (p.dataset.trimmed === 'true') trimmed++; if (p.dataset.bothWays === 'true') both.push(p); if (Number.isFinite(n) && n > 0) finite++; }
          const flowing = ps.filter(p => p.classList.contains('lw-flow')), o = () => flowing[0] ? getComputedStyle(flowing[0]).strokeDashoffset : null; const o1 = o(); for (let i = 0; i < ${reduced ? 1 : 12} && o() === o1; i++) await new Promise(r => setTimeout(r, 250));
          const bs = [...document.querySelectorAll('#${id} .style-toggle button')];
          const bothSplit = both.filter(p => both.some(q => q !== p && q.dataset.source === p.dataset.target && q.dataset.target === p.dataset.source && q.getAttribute('d') !== p.getAttribute('d'))).length;
          return {strands: ps.length, onSource, onTarget, trimmed, bothWays: both.length, bothSplit, missing, finite, colours: new Set(ps.map(p => p.getAttribute('stroke'))).size, width: g.getAttribute('stroke-width'), opacity: Number(ps[0]?.getAttribute('stroke').split(',')[3]?.replace(')', '')),
            discsAfter: [...s.children].indexOf(s.querySelector('circle.disc')) > [...s.children].indexOf(g), others: s.querySelectorAll('g.overview-edges, g.overview-liquid').length,
            flowing: flowing.length, animated: flowing.filter(p => p.getAnimations().length > 0).length, moved: o() !== o1, arrows: ps.filter(p => p.getAttribute('marker-end')).length, anyAnimation: ps.filter(p => p.getAnimations().length > 0).length,
            pressed: bs.map(b => b.getAttribute('aria-pressed')), active: document.activeElement?.dataset?.style ?? null, text: /Connections \\(\\d+ edges, each from its source to its target\\)/.test(document.querySelector('#${id} .text').textContent)}; })()))()`).then(JSON.parse);
        check(bd && bd.pressed.join() === 'false,false,true' && bd.active === 'bundled' && bd.others === 0, `${id}: Enter on the focused third button switches to the bundled style (${JSON.stringify(bd)})`);
        check(bd && bd.strands > 0 && bd.missing === 0 && bd.trimmed > 0 && bd.onSource >= bd.trimmed && bd.onTarget >= bd.trimmed && bd.bothWays > 0 && bd.bothSplit === bd.bothWays && bd.finite === bd.strands && bd.colours >= 2 && bd.width === '1.5' && bd.opacity > 0.2 && bd.opacity < 0.8 && bd.discsAfter && bd.text,
          `${id}: bundled: ${bd?.strands} strands, ${bd?.trimmed} cut at the boundaries of their source and target discs (${bd?.onSource} start, ${bd?.onTarget} end on a boundary), ${bd?.bothWays} strands of pairs with edges both ways (${bd?.bothSplit} with their own offset partner), ${bd?.colours} source colours, 1.5 px, opacity ${bd?.opacity}, under the discs, directions in words in the text view`);
        if (reduced) check(bd && bd.flowing === 0 && bd.anyAnimation === 0 && bd.arrows === bd.strands && !bd.moved, `${id}: reduced motion: the strands stand still, each with an arrowhead`);
        else check(bd && bd.flowing === bd.strands && bd.animated === bd.strands && bd.moved && bd.arrows === 0, `${id}: the strands flow (${bd?.animated} animated, the dash offset moves)`);
        await evaluate(`document.querySelector('#${id} .style-toggle button[data-style=rounded]').focus()`);
        await send('Input.dispatchKeyEvent', {type: 'keyDown', key: ' ', code: 'Space', windowsVirtualKeyCode: 32, text: ' '});
        await send('Input.dispatchKeyEvent', {type: 'keyUp', key: ' ', code: 'Space', windowsVirtualKeyCode: 32});
        await sleep(200);
        check(await evaluate(`!!document.querySelector('#${id} svg.drawing:not([hidden]) g.overview-edges') && !document.querySelector('#${id} svg.drawing:not([hidden]) g.overview-bundled')`), `${id}: Space on the first button gives the rounded routes again`);
        await evaluate(`document.querySelector('#${id} .style-toggle button[data-style=liquid]').click()`);
        await sleep(200);
      }
      // The first beat as the caption's middle shows it: the camera is a function of the position, so the same position gives the same camera.
      await goBeat(id, 0);
      await sleep(200);
      const first = {camera: await cameraOf(id), drawing: await drawingOf(id)};
      keyframes[id] = [first.camera];
      if (step.beats[0].camera?.all) { const o = await outside(id); check(o.length === 0, `${id}, beat 0: the whole drawing is inside the stage${o.length ? ` (${o.length} boxes outside: ${o.slice(0, 4).join(', ')})` : ''}`); }
      await shot(`section-${id}-b0`);
      // The beats in order, then back to the first: the same camera and the same drawing as the first visit.
      const afterBeat = [];
      for (let k = 1; k < step.beats.length; k++) {
        await goBeat(id, k);
        await sleep(200);
        afterBeat.push({camera: await cameraOf(id), drawing: await drawingOf(id)});
        keyframes[id].push(afterBeat.at(-1).camera);
        if (step.beats[k].camera?.all) { const o = await outside(id); check(o.length === 0, `${id}, beat ${k}: the whole drawing is inside the stage${o.length ? ` (${o.length} boxes outside: ${o.slice(0, 4).join(', ')})` : ''}`); }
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


  // --- The look (ADR 0047, 9.8): tones alternate down the page, each section has the sheet of its tone, text keeps 4.5:1 on its surface.
  try {
    const looks = JSON.parse(await evaluate(`JSON.stringify([...document.querySelectorAll('[data-tone]')].map(e => [e.id || e.tagName.toLowerCase(), e.dataset.tone, e.dataset.sheet]))`));
    const sections = looks.filter(([id]) => !['header', 'footer'].includes(id));
    check(sections.length === tour.steps.length + 3, `look: ${sections.length} sections have a tone`);
    check(looks.every(([, tone], i) => i === 0 || tone !== looks[i - 1][1]) || sections.every(([, tone], i) => i === 0 || tone !== sections[i - 1][1]), `look: tones alternate (${sections.map(x => x[1][0]).join('')})`);
    check(sections.every(([id, tone, sheet]) => tone === 'light' ? /^(signal|signalBold|monoLight)$/.test(sheet) : /^(volt|voltBold|tide|monoDark)$/.test(sheet)), `look: light sections use signal or mono, dark ones volt, tide or mono (${sections.map(x => x[2]).join(' ')})`);
    check(sections.find(([id]) => id === 'query')[2].startsWith('mono'), 'look: the query section uses the monochrome sheet');
    const low = JSON.parse(await evaluate(`(() => {
      const parse = c => { const m = /rgba?\\(([^)]+)\\)/.exec(c) ?? /color\\(srgb ([^)]+)\\)/.exec(c); const v = m[1].split(/[ ,\\/]+/).map(Number); return m[0].startsWith('color(') ? v.slice(0, 3).map(x => x * 255) : v.slice(0, 3); };
      const lum = c => { const [r, g, b] = c.map(x => { x /= 255; return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4; }); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
      const out = [];
      for (const section of document.querySelectorAll('[data-tone]')) {
        const bg = parse(getComputedStyle(section).backgroundColor);
        for (const e of section.querySelectorAll('.caption, .summary, .limits, h2, h1, p.lede, .note, footer p, #about li, summary, button')) {
          if (e.offsetParent === null && e.tagName !== 'H1') continue;
          const [a, b] = [lum(parse(getComputedStyle(e).color)), lum(bg)].sort((x, y) => y - x);
          const r = (a + 0.05) / (b + 0.05);
          if (r < 4.5) out.push((section.id || section.tagName) + ' ' + e.tagName + '.' + e.className + ' ' + r.toFixed(2));
        }
      }
      return JSON.stringify(out.slice(0, 8));
    })()`));
    check(low.length === 0, `look: text on every section's surface is at least 4.5:1${low.length ? ` (${low.join('; ')})` : ''}`);
  } catch (error) {
    fail(`${label}, look: ${error.message}`);
  }

  // --- Transitions (ADR 0047, 9.8, 3): between two beats of one section the drawing is an intermediate scene, a function of the position;
  // with reduced motion it is never one, only the two scenes of the beats.
  // The request that the first transition of each section needs, and how many of it the page has sent when beat 1 is prefetched.
  const ahead = {strategies: ['import', 2], grouping: ['toggle', 1], swimlanes: ['import', 2], edit: ['add', 1], 'drill-down': ['toggle', 2], partial: ['expandScope', 1]};
  for (const id of Object.keys(ahead)) {
    try {
      await load(id); await until(async () => (await beatOf(id)) === '0' && !(await busy(id)), `${label}: ${id} b0`, 90000);
      const [op, prefetched] = ahead[id];
      await until(async () => (await count(op)) >= prefetched, `${label}: ${id}: the answer for beat 1 is prefetched`, 90000);
      // The request being sent is not its answer: wait for the page's own signal that the answers of beat 0's prefetch are in.
      await until(async () => evaluate(`${stage(id)}.dataset.ahead === '0'`), `${label}: ${id}: the answers of the prefetch are in`, 90000);
      // The engine may still be answering the prefetch (one request per round of demand): wait until the count of requests holds still.
      for (let was = -1, now = 0; was !== now;) { was = now; await sleep(1200); now = (await stats()).requests.length; }
      const at = progress => evaluate(`(() => { const b = document.getElementById(${JSON.stringify(`${id}-b0`)}).getBoundingClientRect(); scrollTo(0, scrollY + b.top + ${progress} * b.height - innerHeight / 2); })()`);
      const visible = () => evaluate(`JSON.stringify([...${stage(id)}.querySelectorAll('svg.drawing:not([hidden])')].map(s => [s.dataset.drawing, s.dataset.glide ?? '', s.querySelectorAll('g[data-node-id]').length, s.getAttribute('viewBox')]))`).then(JSON.parse);
      const sent = await count(op); let during = sent;
      await at(0.8); await sleep(400);
      let now = await visible(); during = await count(op);
      if (reduced) {
        check(now.length === 1 && now[0][0] !== 'transition', `${id}: reduced motion draws no intermediate scene between the beats (${now[0]?.[0]})`);
      } else {
        check(now.length === 1 && now[0][0] === 'transition' && /^0>1@0\.\d+$/.test(now[0][1]), `${id}: halfway between beats 0 and 1 the drawing is an intermediate scene (${now[0]?.[1]})`);
        const first = now[0];
        // No edge is a diagonal while it moves (#1089): every segment of every route in the frame is horizontal or vertical.
        const diagonals = await evaluate(`[...${stage(id)}.querySelectorAll('svg.drawing.transition polyline[data-route-id]')].filter(l => l.getAttribute('points').trim().split(/\\s+/).map(p => p.split(',').map(Number)).some((p, i, all) => i && Math.abs(p[0] - all[i - 1][0]) > 0.01 && Math.abs(p[1] - all[i - 1][1]) > 0.01)).length`);
        const routesIn = await evaluate(`${stage(id)}.querySelectorAll('svg.drawing.transition polyline[data-route-id]').length`);
        check(routesIn > 0 && diagonals === 0, `${id}: no route is a diagonal while it moves (${diagonals} of ${routesIn})`);
        // The frame keeps the camera's viewBox: a new intermediate scene never shows the whole drawing for a moment.
        for (const p of [0.82, 0.85]) {
          await at(p); await sleep(250);
          const [box, cam] = await evaluate(`JSON.stringify([${stage(id)}.querySelector('svg.drawing.transition:not([hidden])')?.getAttribute('viewBox'), ${stage(id)}.dataset.camera])`).then(JSON.parse);
          check(box && box === cam, `${id}: at ${p} the frame shows the camera's box (${box} against ${cam})`);
        }
        await at(0.9); await sleep(300);
        const later = (await visible())[0];
        check(later[1] !== first[1] && later[3] !== first[3], `${id}: the frame and the camera change with the position (${first[1]} to ${later[1]})`);
        await at(0.8); await sleep(300);
        check((await visible())[0][1] === first[1], `${id}: the same position gives the same frame (scrolling back plays it in reverse)`);
        // Counted before the scroll back toward the section above, which may start that section's own prefetch (swimlanes follows grouping).
        during = await count(op);
        await shot(`transition-${id}`);
        await at(0.2); await sleep(400);
        const rest = await visible();
        check(rest.length === 1 && rest[0][0] !== 'transition', `${id}: at rest before the window the drawing is beat 0's (${rest[0]?.[0]})`);
      }
      check(during === sent, `${id}: no ${op} request during the transition (the answer of beat 1 was prefetched; ${sent} before, ${during} after)`);
    } catch (error) {
      fail(`${label}, ${id} transition: ${error.message}`);
    }
  }

  // --- The diagram types (section 13): each beat draws its preset (the state machine's ringed final state, back transitions and regions; the call graph's back calls dashed and its calls of several widths, the rule graph's findings in red and grey
  // with the label at the conflict, the cause-effect graph's constraint bracket and the decision table below it), and the table is there only in the last beat.
  if (!process.env.WALK_ONLY || process.env.WALK_ONLY.split(',').includes('diagram-types')) try {
    const id = 'diagram-types';
    await load(id); await until(async () => (await beatOf(id)) === '0' && !(await busy(id)) && (await cameraOf(id)).length > 0, `${label}: ${id} b0`, 90000);
    const drawn = () => evaluate(`JSON.stringify((() => {
      const s = document.querySelector('#${id} svg.drawing:not([hidden])'); if (!s) return null;
      const lines = [...s.querySelectorAll('polyline[data-route-id]')], dashed = lines.filter(l => l.getAttribute('stroke-dasharray')), widths = new Set(lines.map(l => l.getAttribute('stroke-width')));
      const table = document.querySelector('#${id} .diagram-table'), t = table?.querySelector('table.lw-decision-table');
      const strokes = lines.map(l => l.getAttribute('stroke'));
      return {preset: s.dataset.preset, lines: lines.length, dashed: dashed.length, widths: widths.size, red: strokes.filter(c => c === '#e5484d').length, labels: [...s.querySelectorAll('text')].map(x => x.textContent).filter(x => x === 'two writers'),
        tableShown: !!table && !table.hidden && !!t && t.getClientRects().length > 0, rows: t?.querySelectorAll('tr').length ?? 0, columns: t?.querySelectorAll('tr:first-child th[data-column]').length ?? 0, circles: s.querySelectorAll('ellipse, circle').length,
        constraint: dashed.filter(l => l.dataset.routeId === 'k1').length, text: document.querySelector('#${id} .text').textContent.length}; })())`).then(JSON.parse);
    await goBeat(id, 0);
    await until(async () => (await drawn())?.preset === 'callGraph', `${label}: callGraph is drawn`, 30000); await sleep(200);
    const calls = await drawn();
    check(calls.preset === 'callGraph' && calls.dashed >= 2 && calls.widths >= 3 && !calls.tableShown, `${id}, beat 0: the call graph's back calls are dashed (${calls.dashed} of ${calls.lines}) and its calls have ${calls.widths} widths, no table`);
    // The meta information of the functions: every box has its three rows (name, parameters, namespace and async and calls), the async ones their blue border, each count is written once, and the drawing is inside the stage.
    const meta = await evaluate(`JSON.stringify((() => {
      const s = document.querySelector('#${id} svg.drawing:not([hidden])'), t = [...s.querySelectorAll('text')].map(x => x.textContent);
      return {rows: t.filter(x => /^[a-z]+ · (sync|async) · \\d+ calls?$/.test(x)).length, params: t.filter(x => /^\\(.*: .*\\)$/.test(x)).length, asyncRows: t.filter(x => / · async · /.test(x)).length,
        blue: [...s.querySelectorAll('rect')].filter(r => r.getAttribute('stroke') === '#7aa7d9').length, c240: t.filter(x => x === '240').length, c900: t.filter(x => x === '900').length}; })())`).then(JSON.parse);
    check(meta.rows === 11 && meta.params === 11 && meta.asyncRows === 3 && meta.blue === 3 && meta.c240 === 1 && meta.c900 === 2, `${id}, beat 0: every function shows its parameters, namespace, sync or async and calls (${JSON.stringify(meta)}), the async ones with a blue border, each count once`);
    check((await outside(id)).length === 0, `${id}, beat 0: the call graph is inside the stage`);
    await shot('diagram-types-calls');
    await goBeat(id, 1);
    await until(async () => (await drawn())?.preset === 'ruleDependencies', `${label}: ruleDependencies is drawn`, 30000); await sleep(200);
    const rules = await drawn();
    check(rules.preset === 'ruleDependencies' && rules.red >= 2 && rules.labels.length === 2 && !rules.tableShown, `${id}, beat 1: the findings are drawn (${rules.red} conflict lines, ${rules.labels.length} labels "${rules.labels[0]}"), no table ${JSON.stringify(rules)}`);
    await shot('diagram-types-rules');
    await goBeat(id, 2);
    await until(async () => (await drawn())?.preset === 'causeEffect', `${label}: causeEffect is drawn`, 30000); await sleep(200);
    const ce = await drawn();
    check(ce.preset === 'causeEffect' && ce.tableShown && ce.rows === 8 && ce.columns === 6 && ce.constraint === 1 && ce.circles >= 4, `${id}, beat 2: the cause-effect graph with its constraint bracket and the decision table (${ce.rows} rows, ${ce.columns} combinations, ${ce.circles} gates)`);
    const inside = await evaluate(`(() => { const v = document.querySelector('#${id} .view').getBoundingClientRect(), t = document.querySelector('#${id} .diagram-table').getBoundingClientRect(); return t.top >= v.bottom - 1 && t.bottom <= innerHeight + 1; })()`);
    check(inside, `${id}, beat 2: the table lies below the drawing and inside the window`);
    check((await outside(id)).length === 0, `${id}, beat 2: the whole drawing is inside the stage beside the table`);
    await shot('diagram-types-cause-effect');
    await goBeat(id, 3);
    await until(async () => (await drawn())?.preset === 'stateMachine', `${label}: stateMachine is drawn`, 30000); await sleep(200);
    // The state machine: the preset, the final state's ring (two concentric discs), the back transitions dashed, the regions' names and the transition labels, no table, inside the stage.
    const sm = await evaluate(`JSON.stringify((() => {
      const s = document.querySelector('#${id} svg.drawing:not([hidden])'), t = [...s.querySelectorAll('text')].map(x => x.textContent), circles = [...s.querySelectorAll('circle')];
      const rings = circles.filter(c => circles.some(d => d !== c && d.getAttribute('cx') === c.getAttribute('cx') && d.getAttribute('cy') === c.getAttribute('cy') && Number(d.getAttribute('r')) < Number(c.getAttribute('r'))));
      return {preset: s.dataset.preset, dashed: [...s.querySelectorAll('polyline[data-route-id]')].filter(l => l.getAttribute('stroke-dasharray')).length, rings: rings.length,
        regions: ['Payment', 'Fulfilment'].filter(x => t.includes(x)).length, labels: ['edit / recalculate', 'revise', 'packed / printLabel', 'cancel [not shipped]', '[approved]'].filter(x => t.includes(x)).length,
        rows: t.filter(x => /^(entry|do|exit) \\/ /.test(x)).length, history: ['H', 'H*'].filter(x => t.includes(x)).length}; })())`).then(JSON.parse);
    check(sm.preset === 'stateMachine' && sm.rings === 1 && sm.dashed >= 2 && sm.regions === 2 && sm.labels === 5 && sm.rows === 12 && sm.history === 2, `${id}, beat 3: the state machine with its preset (${JSON.stringify(sm)})`);
    check(!(await drawn()).tableShown, `${id}, beat 3: no table`);
    check((await outside(id)).length === 0, `${id}, beat 3: the whole drawing is inside the stage`);
    await shot('diagram-types-state-machine');
    // Beat 4 (#1150, provisional): the entry of Capture is folded by the engine's measure request; a click on its marker unfolds it, a second one folds it again; only that box changes.
    await goBeat(id, 4);
    const marker = `#${id} svg.drawing:not([hidden]) text.lw-compartment-marker[data-compartment-node=capture][data-compartment=entry]`;
    const foldState = () => evaluate(`JSON.stringify((() => {
      const s = document.querySelector('#${id} svg.drawing:not([hidden])'), m = s?.querySelector('text.lw-compartment-marker[data-compartment-node=capture][data-compartment=entry]'), t = s ? [...s.querySelectorAll('text')].map(x => x.textContent) : [];
      const box = s?.querySelector('g[data-node-id=capture] rect')?.getBoundingClientRect();
      return {folded: m?.dataset.folded, header: t.includes('entry (2)'), first: t.includes('entry / chargeCard'), second: t.includes('entry / recordCharge'), rows: t.filter(x => /^(entry|do|exit) \\/ /.test(x)).length, height: box?.height, marker: m?.getAttribute('pointer-events'), label: m?.getAttribute('aria-label'), done: document.querySelector('#${id} .stage').dataset.folded ?? ''}; })())`).then(JSON.parse);
    await until(async () => (await foldState()).folded === 'true', `${label}: the entry of Capture is folded by the beat`, 30000); await sleep(200);
    const folded = await foldState();
    check(folded.header && !folded.first && !folded.second && folded.rows === 10 && folded.marker === 'all' && /^Unfold entry of Capture/.test(folded.label), `${id}, beat 4: the entry of Capture is one header row "entry (2)" and the marker can be pressed (${JSON.stringify(folded)})`);
    await shot('diagram-types-fold');
    await evaluate(`document.querySelector('${marker}').dispatchEvent(new MouseEvent('click', {bubbles: true}))`);
    await until(async () => (await foldState()).done === 'capture:entry:false', `${label}: the click unfolds the entry`, 30000); await sleep(200);
    const open = await foldState();
    check(open.folded === 'false' && open.first && open.second && !open.header && open.rows === 12 && open.height > folded.height, `${id}, beat 4: a click unfolds it through the engine, the box is larger again (${folded.height} to ${open.height}) and has both rows`);
    await evaluate(`document.querySelector('${marker}').dispatchEvent(new MouseEvent('click', {bubbles: true}))`);
    await until(async () => (await foldState()).done === 'capture:entry:true', `${label}: the second click folds the entry`, 30000); await sleep(200);
    const again = await foldState();
    check(again.folded === 'true' && again.header && again.height === folded.height, `${id}, beat 4: the second click folds it again to the same size`);
    check((await outside(id)).length === 0, `${id}, beat 4: the whole drawing is inside the stage`);
    await goBeat(id, 3); await sleep(300);
    check((await drawn())?.preset === 'stateMachine' && !(await foldState()).done, `${id}: leaving the beat shows the beat's own drawing again`);
    await goBeat(id, 1); await sleep(300);
    check(!(await drawn()).tableShown, `${id}: the table goes away with the beat`);
    check(ce.text > 0, `${id}: the text view lists the combinations`);
  } catch (error) { fail(`${label}, diagram-types: ${error.message}`); }

  // --- The organic beat of `strategies` (#1107, #1110): the groups are soft hulls under the edges and boxes, every member lies inside its hull (the corners of its box,
  // by the browser's own hit test), no frame is drawn there, and the edges are curves (the sampled curve has diagonal segments, the orthogonal routes of the other beats have none).
  try {
    await load('strategies'); await until(async () => (await beatOf('strategies')) === '0' && !(await busy('strategies')) && (await cameraOf('strategies')).length > 0, `${label}: strategies b0`, 90000);
    const drawn = () => evaluate(`JSON.stringify((() => {
      const s = document.querySelector('#strategies svg.drawing:not([hidden])'); if (!s) return null;
      const diagonal = [...s.querySelectorAll('polyline[data-route-id]')].filter(l => l.getAttribute('points').trim().split(/\\s+/).map(p => p.split(',').map(Number)).some((p, i, all) => i && Math.abs(p[0] - all[i - 1][0]) > 0.5 && Math.abs(p[1] - all[i - 1][1]) > 0.5)).length;
      const hulls = [...s.querySelectorAll('path.bubble-hull')];
      const layer = s.querySelector('g.bubble-hulls');
      const members = hulls.map(h => (h.dataset.members || '').split(' ').filter(Boolean));
      const missed = [];
      hulls.forEach((h, k) => { for (const id of members[k]) { const r = s.querySelector('g[data-node-id="' + CSS.escape(id) + '"] rect'); if (!r) { missed.push(id + ' (no box)'); continue; }
        const b = r.getBBox(); for (const [x, y] of [[b.x, b.y], [b.x + b.width, b.y], [b.x, b.y + b.height], [b.x + b.width, b.y + b.height]]) if (!h.isPointInFill(new DOMPoint(x, y))) { missed.push(h.dataset.hullId + ':' + id); break; } } });
      const first = [...s.children].find(c => !['defs', 'title', 'desc'].includes(c.localName));
      const frames = [...s.querySelectorAll('[data-container-id]:not(text):not(.lw-header)')].filter(f => f.getAttribute('stroke') !== 'none').length;
      // Hulls of different top-level groups do not overlap (the outline of one, sampled along its length, is not inside the other); the title boxes do not intersect and each lies inside its own hull.
      const top = hulls.filter(h => h.dataset.depth === '0'); let overlaps = 0;
      for (const a of top) for (const b of top) if (a !== b) { const n = a.getTotalLength(); let hit = false; for (let d = 0; d < n && !hit; d += 5) { const p = a.getPointAtLength(d); if (b.isPointInFill(new DOMPoint(p.x, p.y))) hit = true; } if (hit) overlaps++; }
      const titles = [...s.querySelectorAll('text[data-container-id][data-title-free]')].map(t => ({id: t.dataset.containerId, box: t.getBBox(), free: t.dataset.titleFree === 'true'}));
      let titleHits = 0, titleOut = 0;
      for (let i = 0; i < titles.length; i++) { const a = titles[i].box; const h = hulls.find(x => x.dataset.hullId === titles[i].id);
        if (h && ![[a.x, a.y], [a.x + a.width, a.y], [a.x, a.y + a.height], [a.x + a.width, a.y + a.height]].every(([x, y]) => h.isPointInFill(new DOMPoint(x, y)))) titleOut++;
        for (let j = i + 1; j < titles.length; j++) { const b = titles[j].box; if (a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height) titleHits++; } }
      return {routes: s.querySelectorAll('polyline[data-route-id]').length, diagonal, hulls: hulls.length, missed, under: layer === first, frames, overlaps, topHulls: top.length, titles: titles.length, titleHits, titleOut, titlesFree: titles.filter(t => t.free).length,
        outside: hulls.reduce((a, h) => a + Number(h.dataset.outside), 0), strays: hulls.reduce((a, h) => a + Number(h.dataset.strays), 0), summary: document.querySelector('#strategies .summary').textContent};
    })())`).then(JSON.parse);
    const layered = await drawn();
    check(layered && layered.hulls === 0 && layered.frames >= 6 && layered.diagonal === 0, `strategies b0: layered keeps its frames and orthogonal routes (${layered?.frames} frames, ${layered?.diagonal} routes with a diagonal)`);
    await goBeat('strategies', 1); await sleep(400);
    const organic = await drawn();
    check(organic.hulls >= 6 && organic.frames === 0 && organic.under, `strategies b1: ${organic.hulls} hulls replace the frames, under the edges and boxes (${organic.frames} frames drawn)`);
    check(organic.missed.length === 0 && organic.outside === 0, `strategies b1: every member box lies inside its hull (${organic.missed.slice(0, 4).join(', ') || 'none missed'})`);
    check(organic.strays <= 3, `strategies b1: boxes of other groups inside a hull are few (${organic.strays})`);
    check(organic.diagonal >= organic.routes * 0.4, `strategies b1: the edges are curves (${organic.diagonal} of ${organic.routes} routes have a diagonal segment)`);
    check(/soft hull/.test(organic.summary), 'strategies b1: the summary says what the hulls are');
    check(organic.topHulls >= 4 && organic.overlaps === 0, `strategies b1: ${organic.overlaps} overlaps between the ${organic.topHulls} top-level hulls`);
    check(organic.titles >= 8 && organic.titleHits === 0 && organic.titleOut === 0 && organic.titlesFree === organic.titles, `strategies b1: ${organic.titles} titles, ${organic.titleHits} intersecting pairs, ${organic.titleOut} not inside their hull, ${organic.titlesFree} in free space`);
    check(!/hull/i.test(layered.summary), `strategies b0: the summary does not describe hulls ("${layered.summary.slice(0, 80)}")`);
    await goBeat('strategies', 2); await sleep(400);
    const octi = await drawn();
    check(octi.hulls === 0 && octi.frames >= 6, `strategies b2: octilinear keeps its frames (${octi.frames})`);
    check(!/hull/i.test(octi.summary) && /octilinear/i.test(octi.summary), `strategies b2: the summary matches the octilinear drawing, not the hulls ("${octi.summary.slice(0, 120)}")`);
    await shot('strategies-octilinear');
    // The metro beat (same scene, the viewer's metro preset): thicker lines than the octilinear beat, the same routes and boxes, no new request, the colours from the theme's variables.
    const lines = () => evaluate(`JSON.stringify((() => { const s = document.querySelector('#strategies svg.drawing:not([hidden])'); const r = [...s.querySelectorAll('polyline[data-route-id]')];
      return {routes: r.length, nodes: s.querySelectorAll('g[data-node-id]').length, width: Math.min(...r.map(l => parseFloat(getComputedStyle(l).strokeWidth) || 0)), strokes: [...new Set(r.map(l => getComputedStyle(l).stroke))].length}; })())`).then(JSON.parse);
    const flat = await lines(); const sentBefore = (await stats()).requests.length;
    await goBeat('strategies', 3); await sleep(400);
    const metro = await lines();
    check(metro.routes === flat.routes && metro.nodes === flat.nodes, `strategies b3: the metro beat draws the octilinear scene (${metro.routes} routes and ${metro.nodes} boxes against ${flat.routes} and ${flat.nodes})`);
    check(metro.width >= 4 && metro.width > flat.width, `strategies b3: the metro lines are thicker (${metro.width} against ${flat.width})`);
    check(metro.strokes >= 2, `strategies b3: the metro lines have a colour for each kind of edge (${metro.strokes})`);
    check((await stats()).requests.length === sentBefore, 'strategies b3: the metro style sends no request');
    await shot('strategies-metro');
    await goBeat('strategies', 1); await sleep(400);
    await shot('strategies-organic');
  } catch (error) {
    fail(`${label}, strategies hulls: ${error.message}`);
  }

  // --- The three read beats at the end of `drill-down` (#1058): details of one node, peek into a folded group, reveal of a hidden node. Each draws what its caption says,
  // sends its one request, and sits beside no transition (the scenes of the beats are unrelated).
  try {
    const id = 'drill-down', last = tour.steps.find(x => x.id === id).beats.length - 1;
    await load(id); await until(async () => (await beatOf(id)) === '0' && !(await busy(id)), `${label}: ${id} b0`, 90000);
    const ids = () => evaluate(`JSON.stringify([...${stage(id)}.querySelectorAll('svg.drawing:not([hidden]) g[data-node-id]')].map(g => g.dataset.nodeId + (g.classList.contains('hit') ? '!' : '')))`).then(JSON.parse);
    const summaryOf = () => evaluate(`${stage(id)}.querySelector('.summary').textContent`);
    const textOf = () => evaluate(`document.querySelector('#${id} .text').textContent`);
    check(last === 5, `${id}: six beats (${last + 1})`);
    await goBeat(id, 3); await sleep(300);
    const d = await ids(), ds = await summaryOf();
    check(d.includes('checkout!') && d.filter(x => x.endsWith('!')).length === 1 && !d.includes('pricing'), `${id} b3: the box Checkout is the one highlighted, and Pricing is not drawn on its own (${d.length} boxes)`);
    check(/Details of Pricing/.test(ds) && /shown as the box checkout/.test(ds) && /1 incoming and 3 outgoing/.test(ds) && /no properties/.test(ds) && /orders inside checkout/.test(ds), `${id} b3: the summary reports the engine's details answer ("${ds.slice(-230)}")`);
    check(/Details of pricing: \{/.test(await textOf()), `${id} b3: the text view carries the answer`);
    await shot('drill-down-details');
    await goBeat(id, 4); await sleep(300);
    const p = await ids();
    check(p.length === 6 && ['catalog-svc', 'search', 'index', 'media', 'prices', 'reviews'].every(x => p.includes(x)), `${id} b4: peek draws the six children of Catalog on their own (${p.join(' ')})`);
    await shot('drill-down-peek');
    await goBeat(id, 5); await sleep(300);
    const r = await ids();
    const open = await evaluate(`JSON.stringify([...${stage(id)}.querySelectorAll('svg.drawing:not([hidden]) [data-container-id]')].map(g => g.dataset.containerId).filter((v, i, all) => all.indexOf(v) === i))`).then(JSON.parse);
    check(r.length === 8 && r.includes('ledger') && r.includes('platform') && r.includes('rest:money') && r.includes('rest:payments') && !r.includes('charge') && open.includes('money') && open.includes('payments'), `${id} b5: reveal draws Ledger inside the open Billing and Payments, the rest of each in one box, the other groups folded (${r.join(' ')}; open ${open.join(' ')})`);
    await shot('drill-down-reveal');
    check((await count('details')) === 1 && (await count('peek')) === 1 && (await count('reveal')) === 1, `${id}: one details, one peek and one reveal (${await count('details')}, ${await count('peek')}, ${await count('reveal')})`);
    for (const k of [3, 4, 5, 2, 5]) await goBeat(id, k);
    check((await count('details')) === 1 && (await count('peek')) === 1 && (await count('reveal')) === 1, `${id}: scrolling through the beats again sends no further read or reveal`);
    // No intermediate scene between beats 2 and 3, 3 and 4, 4 and 5: the drawing is the beat's own.
    for (const from of [2, 3, 4]) {
      await goBeat(id, from);
      await evaluate(`(() => { const b = document.getElementById(${JSON.stringify(`${id}-b${from}`)}).getBoundingClientRect(); scrollTo(0, scrollY + b.top + 0.85 * b.height - innerHeight / 2); })()`);
      await sleep(400);
      const shown = await evaluate(`JSON.stringify([...${stage(id)}.querySelectorAll('svg.drawing:not([hidden])')].map(s => s.dataset.drawing))`).then(JSON.parse);
      check(shown.length === 1 && shown[0] !== 'transition', `${id}: no intermediate scene between unrelated beats ${from} and ${from + 1} (${shown})`);
    }
  } catch (error) {
    fail(`${label}, drill-down read beats: ${error.message}`);
  }

  // --- The galaxy section (#1058, ADR 0025): a WebGL drawing whose camera (centre, zoom, orbit yaw and pitch) is a function of the scroll position. The same position gives the
  // same camera; with reduced motion there is no orbit and the camera stays on a keyframe. Without WebGL the page draws a static SVG.
  try {
    const id = 'galaxy', step = tour.steps.find(x => x.id === id);
    await load(id); await until(async () => (await beatOf(id)) === '0' && !(await busy(id)) && (await cameraOf(id)).length > 0, `${label}: galaxy b0`, 90000);
    await sleep(500);
    const mode = await evaluate(`${stage(id)}.dataset.mode`);
    check(mode === 'webgl', `galaxy: the WebGL view is drawn (mode ${mode}; ${(await evaluate(`${stage(id)}.querySelector('.summary').textContent`)).slice(0, 200)})`);
    if (mode === 'webgl') {
      const sizes = await evaluate(`JSON.stringify((() => { const c = document.querySelector('#${id} canvas.galaxy'), r = c.getBoundingClientRect(); return [c.width > 100, r.width > 200, r.height > 200, c.getAttribute('role'), !!c.getAttribute('aria-label'), getComputedStyle(document.querySelector('#${id} svg.drawing')).display]; })())`).then(JSON.parse);
      check(sizes[0] && sizes[1] && sizes[2] && sizes[3] === 'img' && sizes[4] && sizes[5] === 'none', `galaxy: the canvas has a size, a role and a label, and the static svg is hidden (${sizes})`);
      check(/Discs \(\d+\)/.test(await evaluate(`document.querySelector('#${id} .text').textContent`)), 'galaxy: the text view lists the discs');
      check(await evaluate(`/WebGL/.test(${stage(id)}.querySelector('.summary').textContent) && /nodes/.test(${stage(id)}.querySelector('.summary').textContent)`), 'galaxy: the summary says what is drawn');
      const cameras = [];
      const goTo = async (k, progress) => {
        await evaluate(`(() => { const b = document.getElementById(${JSON.stringify(`${id}-b${k}`)}).getBoundingClientRect(); scrollTo(0, scrollY + b.top + ${progress} * b.height - innerHeight / 2); })()`);
        await sleep(450);
        return cameraOf(id);
      };
      for (let k = 0; k < step.beats.length; k++) { await goBeat(id, k); await sleep(250); cameras.push(await cameraOf(id)); await shot(`galaxy-b${k}`); }
      const nums = c => c.replace(' still', '').split(' ').map(Number);
      if (reduced) {
        check(cameras.every(c => c.endsWith(' still') && nums(c)[3] === 0 && nums(c)[4] === 0), `galaxy: reduced motion has no orbit (${cameras.join(' | ')})`);
        check(new Set(cameras).size === cameras.length, 'galaxy: reduced motion: the camera differs from beat to beat');
        await goBeat(id, 0);
        const caption = `document.getElementById(${JSON.stringify(`${id}-b0`)})`;
        await evaluate(`${caption}.scrollIntoView({block: 'start'}); scrollBy(0, ${caption}.getBoundingClientRect().height * 0.9)`);
        await sleep(300);
        check(cameras.includes(await cameraOf(id)), 'galaxy: reduced motion keeps the camera on a keyframe between the beats');
      } else {
        check(cameras.every(c => !c.endsWith(' still')) && new Set(cameras).size === cameras.length, `galaxy: the camera differs from beat to beat (${cameras.join(' | ')})`);
        check(nums(cameras[1])[3] !== 0 && nums(cameras[0])[3] === 0, 'galaxy: the orbit turns from beat 0 to beat 1');
        const a = await goTo(0, 0.85), b = await goTo(0, 0.95), a2 = await goTo(0, 0.85), b2 = await goTo(0, 0.95);
        check(a !== b && a === a2 && b === b2, `galaxy: the camera changes with the position and the same position gives the same camera (${a} | ${b})`);
        const mid = await goTo(2, 0.8), mid2 = await goTo(2, 0.8);
        check(mid === mid2 && nums(mid)[2] > nums(a)[2], `galaxy: the tour moves in (zoom ${nums(a)[2]} to ${nums(mid)[2]}) and the same position repeats`);
      }
      await evaluate(`document.querySelector('#${id} canvas.galaxy').focus()`);
      await send('Input.dispatchKeyEvent', {type: 'keyDown', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
      await send('Input.dispatchKeyEvent', {type: 'keyUp', key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27});
      check(await evaluate(`document.activeElement === document.querySelector('#${id} h2')`), 'galaxy: Escape in the canvas returns the focus to the heading');
    }
    // Without WebGL: the context is refused before the page loads; the page draws the same answer as a static SVG and says so.
    const hide = await send('Page.addScriptToEvaluateOnNewDocument', {source: `(() => { const g = HTMLCanvasElement.prototype.getContext; HTMLCanvasElement.prototype.getContext = function (type, ...rest) { return /webgl/.test(type) ? null : g.call(this, type, ...rest); }; })()`});
    try {
      await load(id); await until(async () => (await beatOf(id)) === '0' && !(await busy(id)) && (await cameraOf(id)).length > 0, `${label}: galaxy b0 without WebGL`, 90000);
      await sleep(300);
      const none = await evaluate(`JSON.stringify((() => { const s = document.querySelector('#${id} svg.drawing:not([hidden])'); return {mode: ${stage(id)}.dataset.mode, canvases: document.querySelectorAll('#${id} canvas').length, discs: s ? s.querySelectorAll('circle.disc').length : 0, summary: ${stage(id)}.querySelector('.summary').textContent}; })())`).then(JSON.parse);
      check(none.mode === 'svg' && none.canvases === 0 && none.discs >= 100 && /WebGL is not available/.test(none.summary) && /static SVG/.test(none.summary), `galaxy without WebGL: a static SVG of ${none.discs} discs, and the summary says so ("${none.summary.slice(0, 90)}")`);
      await shot('galaxy-no-webgl');
      await goBeat(id, 3); await sleep(200);
      check((await cameraOf(id)) === 'static' && (await evaluate(`document.querySelectorAll('#${id} svg.drawing:not([hidden]) circle.disc').length`)) === none.discs, 'galaxy without WebGL: the camera is static and the drawing stays');
    } finally { await send('Page.removeScriptToEvaluateOnNewDocument', {identifier: hide.identifier}); }
  } catch (error) {
    fail(`${label}, galaxy: ${error.message}`);
  }

  // --- The force section (#888, ADR 0060): frames of the simulation arrive and the drawing changes, it cools and the boxes then hold still, a drag pins a box and reheats the
  // simulation, the keyboard does the same, Reset restores the first drawing, nothing runs while the section is off screen, and with reduced motion there are no frames.
  try {
    const id = 'force';
    const simCount = async () => (await stats()).requests.filter(o => o === 'simulate').length;
    const data = key => evaluate(`${stage(id)}.dataset[${JSON.stringify(key)}] ?? ''`);
    const positions = () => evaluate(`JSON.stringify([...document.querySelectorAll('#${id} g.force-box')].map(g => g.getAttribute('transform')))`).then(JSON.parse);
    const centre = nodeId => evaluate(`JSON.stringify((() => { const r = document.querySelector('#${id} g.force-box[data-node-id=${JSON.stringify(nodeId)}] rect').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; })())`).then(JSON.parse);
    const moveOf = (a, b) => a.map((t, k) => t === b[k] ? 0 : 1).reduce((x, y) => x + y, 0);
    const toBeat = k => evaluate(`document.getElementById(${JSON.stringify(`${id}-b${k}`)}).scrollIntoView({block: 'center', behavior: 'instant'})`);
    const settled = () => until(async () => (await data('mode')) === 'settled' && !(await busy(id)), `${label}: force settles`, 60000);
    const drawn = () => evaluate(`document.querySelector('#${id} svg.drawing').dataset.drawn`);
    await load(id); await until(async () => (await beatOf(id)) === '0' && !(await busy(id)) && (await cameraOf(id)).length > 0, `${label}: force b0`, 90000);
    await sleep(300);
    const first = await positions();
    check(first.length === 40 && first.every(t => /^translate\(/.test(t)), `force: the first drawing has ${first.length} boxes`);
    check((await evaluate(`document.querySelectorAll('#${id} line.force-line').length`)) >= 50 && (await evaluate(`document.querySelectorAll('#${id} polyline').length`)) === 0 && (await drawn()) === 'settled', 'force: the first drawing is the engine\'s placement with straight lines only');
    check(await evaluate(`/Press Play/.test(${stage(id)}.querySelector('.summary').textContent) && document.querySelectorAll('#${id} .text table tbody tr').length === 40 && document.querySelector('#${id} svg.drawing').getAttribute('role') === 'group'`), 'force: the summary, the text view (a row for each box) and the role of the drawing');
    check((await simCount()) === 0, 'force: no simulation request before the visitor or the beat asks for one');
    await shot('force-b0');
    // Beat 1: the page scatters the boxes and asks for frames.
    await toBeat(1);
    if (!reduced) {
      await until(async () => Number(await data('frames')) >= 4, `${label}: force frames arrive`, 30000);
      check((await data('mode')) === 'running', 'force: the simulation runs at beat 1');
      const a = await positions(); await sleep(120); const b = await positions();
      check(moveOf(a, b) >= 5 && (await drawn()) === 'frame' && (await evaluate(`document.querySelectorAll('#${id} line.force-line').length`)) >= 50, `force: the drawing changes from frame to frame (${moveOf(a, b)} boxes moved in 120 ms) and the lines of the frames are drawn`);
      const alpha = Number(await data('alpha'));
      check(alpha > 0 && alpha < 1 && (await data('simState')) === 'running', `force: alpha falls while it runs (${alpha})`);
      await shot('force-running');
    } else {
      await until(async () => (await data('mode')) === 'settled', `${label}: force settles at once (reduced motion)`, 60000);
      check(Number(await data('frames')) <= 1, `force: reduced motion draws no frames (${await data('frames')})`);
    }
    await settled();
    const rested = await positions();
    check(moveOf(first, rested) >= 20 && (await drawn()) === 'settled' && (await evaluate(`document.querySelectorAll('#${id} polyline').length`)) === 0, `force: the simulation cooled and the engine's finish is drawn, with straight lines only (${moveOf(first, rested)} boxes differ from the first drawing)`);
    check(/Settled after \d+ steps/.test(await evaluate(`${stage(id)}.querySelector('.summary').textContent`)) && (await data('simState')) === 'none', 'force: the summary reports the finish');
    const n1 = await simCount(); await sleep(700); const still = await positions();
    check(moveOf(rested, still) === 0 && (await simCount()) === n1, 'force: once cooled the boxes hold still and no request is sent');
    await shot('force-settled');
    // A drag with the mouse: the box follows the pointer, the simulation heats up, the other boxes move, and after release it cools and settles.
    await toBeat(2); await sleep(300);
    const box = 'gateway', [x0, y0] = await centre(box);
    await send('Input.dispatchMouseEvent', {type: 'mousePressed', x: x0, y: y0, button: 'left', buttons: 1, clickCount: 1});
    for (let k = 1; k <= 8; k++) { await send('Input.dispatchMouseEvent', {type: 'mouseMoved', x: x0 + k * 14, y: y0 + k * 9, button: 'left', buttons: 1}); await sleep(40); }
    await sleep(reduced ? 100 : 300);
    const [x1, y1] = await centre(box);
    check(Math.hypot(x1 - (x0 + 112), y1 - (y0 + 72)) < 25, `force: the held box is at the pointer (${Math.round(x1 - x0)}, ${Math.round(y1 - y0)} from its start)`);
    const mid = await positions();
    if (!reduced) {
      check((await data('mode')) === 'running' && Number(await data('alpha')) >= 0.2, `force: dragging reheats the simulation (alpha ${await data('alpha')})`);
      await sleep(400);
      check(moveOf(mid, await positions()) >= 3, 'force: the other boxes move around the held one');
      await shot('force-drag');
    }
    await send('Input.dispatchMouseEvent', {type: 'mouseReleased', x: x0 + 112, y: y0 + 72, button: 'left', buttons: 0, clickCount: 1});
    await settled();
    const [x2, y2] = await centre(box);
    check(Math.hypot(x2 - x0, y2 - y0) > 40, `force: after the drag the box settled elsewhere (${Math.round(x2 - x0)}, ${Math.round(y2 - y0)})`);
    const after = await positions(); await sleep(500);
    check(moveOf(after, await positions()) === 0, 'force: after the drag the drawing holds still again');
    await shot('force-after-drag');
    // The keyboard: a focused box moves with the arrow keys.
    const key = async (name, code) => { for (const type of ['keyDown', 'keyUp']) await send('Input.dispatchKeyEvent', {type, key: name, code: name, windowsVirtualKeyCode: code}); };
    await evaluate(`document.querySelector('#${id} g.force-box[data-node-id="cart"]').focus()`);
    const [kx] = await centre('cart');
    for (let k = 0; k < 3; k++) { await key('ArrowRight', 39); await sleep(60); }
    await sleep(200);
    const [kx1] = await centre('cart');
    check(kx1 - kx > 20, `force: arrow keys move the focused box (${Math.round(kx1 - kx)} px to the right)`);
    check(reduced || (await data('mode')) === 'running', 'force: a key press heats the simulation up');
    await settled();
    check((await evaluate(`document.activeElement?.dataset?.nodeId`)) === 'cart', 'force: the focus stays on the box');
    // Touch: the same drag by a finger.
    try {
      await send('Emulation.setTouchEmulationEnabled', {enabled: true, maxTouchPoints: 1});
      const [tx, ty] = await centre('pricing');
      await send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x: tx, y: ty}]});
      for (let k = 1; k <= 6; k++) { await send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: tx - k * 12, y: ty + k * 8}]}); await sleep(40); }
      await sleep(150);
      const [tx1, ty1] = await centre('pricing');
      await send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
      check(Math.hypot(tx1 - (tx - 72), ty1 - (ty + 48)) < 30, `force: a touch drag moves a box (${Math.round(tx1 - tx)}, ${Math.round(ty1 - ty)})`);
      await settled();
    } finally { await send('Emulation.setTouchEmulationEnabled', {enabled: false}); }
    // Reset restores the first drawing; a reset during a run leaves no frame of the old run on screen.
    await evaluate(`document.querySelector('#${id} button[data-force="reset"]').click()`);
    await until(async () => (await data('mode')) === 'idle' && !(await busy(id)), `${label}: force resets`, 60000);
    check(moveOf(first, await positions()) === 0, 'force: Reset restores the first drawing');
    await evaluate(`document.querySelector('#${id} button[data-force="play"]').click()`);
    await until(async () => (await data('mode')) === 'running', `${label}: force plays again`, 30000);
    await evaluate(`document.querySelector('#${id} button[data-force="reset"]').click()`);
    await until(async () => (await data('mode')) === 'idle' && !(await busy(id)), `${label}: force resets during a run`, 60000);
    await sleep(500);
    check(moveOf(first, await positions()) === 0 && (await data('simState')) === 'none', 'force: a reset during a run drops the answers of the old run (the first drawing stays)');
    // Not running while scrolled away: play, scroll to the top, and the count of requests stops; back, and it goes on.
    if (!reduced) {
      await evaluate(`document.querySelector('#${id} button[data-force="play"]').click()`);
      await until(async () => Number(await data('frames')) >= 2 && (await data('mode')) === 'running', `${label}: force runs before leaving`, 30000);
      await evaluate(`scrollTo({top: 0, behavior: 'instant'})`); await sleep(400);
      const c1 = await simCount(); await sleep(800);
      const c2 = await simCount();
      check(c2 === c1 && (await data('mode')) === 'running', `force: nothing is requested while the section is off screen (${c1} then ${c2})`);
      await toBeat(1);
      await settled();
      check((await simCount()) > c2, 'force: the simulation goes on when the section is back');
    }
  } catch (error) {
    fail(`${label}, force: ${error.message}`);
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
    const warmOps = [...(next.warm ?? [0]), ...(next.beats[0].prefetch ?? [])].map(i => next.requests[i].op);
    const added = after.requests.slice(before.requests.length);
    // Only the kinds of request of that warm-up (which section is near when decides how often: a section is warmed once, so the count is bounded by two screens).
    check(added.length <= 2 * warmOps.length && added.every(o => warmOps.includes(o)), `import: no request at b1, b2 or back besides the next section's warm-up (${added.join(' ')} sent; the next section warms ${warmOps.join(' ')})`);
    const mine = op => 1 + warmOps.filter(o => o === op).length;
    check((await count('import')) <= mine('import') && (await count('scene')) <= mine('scene') + 1, `import: its own import and scene, at most the next section's (${await count('import')} imports, ${await count('scene')} scenes in all)`);
    // edit: no add before b1, one at b1, the refused one at b2, none on the way back and forward again.
    await load('edit'); await until(async () => (await beatOf('edit')) === '0' && !(await busy('edit')), `${label}: edit b0`, 90000);
    // The add is prefetched while beat 0 is on screen (ADR 0047 9.3, one beat ahead) so that the transition to beat 1 has both ends; its box is drawn at beat 1 only.
    const boxesIn = id => evaluate(`${stage(id)}.querySelectorAll('svg.drawing:not([hidden]) g[data-node-id]').length`);
    await until(async () => (await boxesIn('edit')) > 0, `${label}: edit b0 is drawn`, 30000);
    const boxesAt0 = await boxesIn('edit');
    await goBeat('edit', 1);
    check((await count('add')) === 1, `edit: one add by beat 1 (${await count('add')})`);
    check((await evaluate(`${stage('edit')}.querySelectorAll('svg.drawing:not([hidden]) g[data-node-id]').length`)) === boxesAt0 + 1, `edit: beat 1 draws one box more than beat 0 (${boxesAt0})`);
    const text1 = await evaluate(`${stage('edit')}.querySelector('.summary').textContent`);
    check(/\d+ of \d+ boxes that existed before the edit kept their position/.test(text1), `edit: the text counts the boxes that kept their place`);
    await goBeat('edit', 2);
    check((await count('add')) === 2, `edit: the refused add at beat 2 (${await count('add')})`);
    await until(async () => /refused/.test(await evaluate(`${stage('edit')}.querySelector('.summary').textContent`)), `${label}, edit: the refusal is shown as text`, 20000);
    pass(`${label}: edit: the refusal is shown as text`);
    await goBeat('edit', 0); await goBeat('edit', 1); await goBeat('edit', 2);
    check((await count('add')) === 2, `edit: scrolling back and forward sends no second add (${await count('add')})`);
    // drill-down: the two toggles are prefetched while beat 0 is on screen, none is sent again on the way through, and the boxes fold and open.
    await load('drill-down'); await until(async () => (await beatOf('drill-down')) === '0' && !(await busy('drill-down')) && (await cameraOf('drill-down')).length > 0, `${label}: drill-down b0`, 90000);
    await until(async () => (await boxesIn('drill-down')) > 0, `${label}: drill-down b0 is drawn`, 30000);
    const whole = await boxesIn('drill-down'), whole0 = await drawingOf('drill-down');
    await until(async () => (await count('toggle')) >= 2, `${label}: drill-down: both toggles are prefetched`, 90000);
    for (let was = -1, now = 0; was !== now;) { was = now; await sleep(1200); now = (await stats()).requests.length; }
    const toggles = await count('toggle');
    await goBeat('drill-down', 1);
    const opened = await boxesIn('drill-down');
    await goBeat('drill-down', 2);
    const folded = await boxesIn('drill-down');
    check(whole > opened && opened > folded && folded === 6, `drill-down: boxes ${whole} whole, ${opened} with Orders open, ${folded} folded`);
    await goBeat('drill-down', 0);
    // The camera is the position's: the viewBox is left out of the comparison.
    const bare = text => text.replace(/ viewBox="[^"]*"/, '');
    const wholeAgain = bare(await drawingOf('drill-down'));
    const where = [...wholeAgain].findIndex((c, i) => c !== bare(whole0)[i]);
    check(wholeAgain === bare(whole0), `drill-down: scrolling back restores the whole drawing${where < 0 ? '' : ` (differs at ${where})`}`);
    check((await count('toggle')) === toggles, `drill-down: folding, opening and scrolling back sent no further toggle (${await count('toggle') - toggles})`);
    // query: sent at b0 or b1, the highlighted nodes are in view.
    await load('query'); await until(async () => (await beatOf('query')) === '0' && !(await busy('query')), `${label}: query b0`, 90000);
    await goBeat('query', 1);
    check((await count('query')) === 1, `query: one query (${await count('query')})`);
    const hits = await evaluate(`${stage('query')}.querySelectorAll('svg.drawing:not([hidden]) g.hit').length`);
    check(hits >= 2, `query: ${hits} nodes are highlighted`);
    // lens-expression: one session opened, and closed when the section is two screens away.
    // The counts of a page start at 0 (the sessions the page before this load had opened do not count).
    const opened0 = 0, closed0 = 0;
    await load('lens-expression'); await until(async () => (await beatOf('lens-expression')) === '0' && !(await busy('lens-expression')), `${label}: lens b0`, 90000);
    await goBeat('lens-expression', 1);
    check(/stopped at its limit/.test(await evaluate(`${stage('lens-expression')}.querySelector('.summary').textContent`)), 'lens-expression: the summary names the limit');
    // Its own session, and at most the next section's (partial opens its session when it comes within one screen, at the end of this one).
    check([1, 2].includes((await stats()).opened - opened0), `lens-expression: its session opened, and at most the next section's (${(await stats()).opened - opened0})`);
    await evaluate(`scrollTo(0, 0)`);
    await until(async () => (await stats()).closed - closed0 >= 1, `${label}: the session closes when the section is far`, 30000);
    pass(`${label}: lens-expression: the session closed when the section was two screens away`);
    // partial: expanding once at b1, not at b0.
    await load('partial'); await until(async () => (await beatOf('partial')) === '0' && !(await busy('partial')), `${label}: partial b0`, 90000);
    await until(async () => (await boxesIn('partial')) > 0, `${label}: partial b0 is drawn`, 30000);
    const membersAt0 = await boxesIn('partial');
    await goBeat('partial', 1);
    // An expansion is one request per round of demand (the page answers the engine's block requests): at least one, and none more on the way back and forward.
    const expansions = await count('expandScope');
    check(expansions >= 1, `partial: the expansion by beat 1 (${expansions} requests, one per round of demand)`);
    check((await evaluate(`${stage('partial')}.querySelectorAll('svg.drawing:not([hidden]) g[data-node-id]').length`)) > membersAt0, 'partial: beat 1 draws more boxes than beat 0');
    await goBeat('partial', 0); await goBeat('partial', 1);
    check((await count('expandScope')) === expansions, 'partial: going back and forward sent no second expansion');
  } catch (error) {
    fail(`${label}, requests: ${error.message}`);
  }
  void problems;
}
