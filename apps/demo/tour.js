// Runs the tour's data (tour.json) through an engine. Shared by the page (an engine in a worker) and by smoke.mjs (the
// module in Node), so that both send the same requests. `run(request)` may return the answer or a promise of it.
// Provisional (ADR 0047).

/** The value at a dotted path (`2.snapshot.revision`, `0.overview.ids.length`). */
export function getPath(root, path) {
  let at = root;
  for (const part of String(path).split('.')) {
    if (at === null || at === undefined) return undefined;
    at = at[part];
  }
  return at;
}

// A request with its references filled in: {"$ref": "graph"} is the dataset, {"$ref": "N.path"} a field of answer N.
function resolve(value, answers, graph) {
  if (Array.isArray(value)) return value.map(v => resolve(v, answers, graph));
  if (value && typeof value === 'object') {
    // `{"$ref": "graph", "with": {...}, "omit": [...]}` is the dataset with some top-level keys set or left out (the options of one drawing of it).
    if (typeof value.$ref === 'string') {
      // `graph.graphs.calls` is one graph of a file that holds several (the dataset diagram-types).
      if (value.$ref !== 'graph' && !value.$ref.startsWith('graph.')) return getPath(answers, value.$ref);
      const {$ref: _ref, with: set, omit} = value;
      const whole = value.$ref === 'graph' ? graph : getPath(graph, value.$ref.slice('graph.'.length));
      return set || omit ? Object.fromEntries(Object.entries({...whole, ...set}).filter(([k]) => !omit?.includes(k))) : whole;
    }
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, resolve(v, answers, graph)]));
  }
  return value;
}

// The demand loop of a scope request on the whole dataset (as the playground's `scopeStore`): the engine names the blocks it
// needs, the page reads them from the dataset with `referenceBlocks`, and the request repeats with all blocks so far.
async function runScope(run, request, graph, maxRounds = 20, aux = run) {
  const {driver: _driver, ...body} = request;
  const revision = 1;
  const blocks = [];
  let round;
  let answer;
  for (let n = 1; n <= maxRounds; n++) {
    answer = await run({...body, revision, ...(blocks.length ? {blocks: [...blocks]} : {}), ...(round === undefined ? {} : {round})});
    if (answer.ok || answer.error !== 'demand') return {...answer, rounds: answer.rounds ?? n};
    const more = await aux({op: 'referenceBlocks', graph, revision, demands: answer.demand.blocks});
    if (!more.ok) return more;
    blocks.push(...more.blocks);
    round = answer.demand.round;
  }
  return {ok: false, error: 'demandRounds'};
}

/**
 * The answers of a step on `engine` = `{run, openSession}`. A step with `"session": true` (ADR 0047, follow-up built for #608) sends its
 * requests in one resident session: the first request gives the graph, the later ones leave it out, so the engine holds it between them.
 * `openSession()` answers `{run, close}` (sync or a promise). The session is closed afterwards, also when a request fails.
 */
export async function runStep(engine, step, graph, options) {
  if (!step.session) return runRequests(engine.run, step, graph, options);
  const session = await engine.openSession();
  try {
    return await runRequests(session.run, step, graph, {...options, aux: engine.run});
  } finally {
    await session.close();
  }
}

/** The answers of a step's requests, in order. A request that needs an answer that is not there fails with its own error. */
export async function runRequests(run, step, graph, {only, aux} = {}) {
  const answers = [];
  for (const i of step.requests.keys()) answers.push(only && !only.includes(i) ? null : await runOne(run, step, graph, answers, i, aux));
  return answers;
}

/** Request `i` of `step`, its references filled from `answers` (the answers so far, by index). */
export async function runOne(run, step, graph, answers, i, aux) {
  const request = step.requests[i];
  const body = resolve(request, answers, graph);
  return request.driver === 'scope' ? runScope(run, body, graph, 20, aux ?? run) : run(body);
}

/** The checks of a step that fail, as text; empty when all hold. */
export function checkStep(step, answers) {
  const failed = [];
  for (const check of step.checks ?? []) {
    const got = getPath(answers, check.at);
    if ('equals' in check && got !== check.equals) failed.push(`${step.id}: ${check.at} is ${JSON.stringify(got)}, expected ${JSON.stringify(check.equals)}`);
    if ('min' in check && !(got >= check.min)) failed.push(`${step.id}: ${check.at} is ${JSON.stringify(got)}, expected at least ${check.min}`);
  }
  return failed;
}

/**
 * What a scope answer draws: its members, its stubs, the edges between members, and the edges across the frontier, each with the
 * member end and the other end. The page draws from this and the smoke test checks it, so the picture and the text list agree.
 */
export function scopeModel(answer) {
  const members = answer.graph ? answer.graph.nodes.map(n => n.id) : answer.scene.nodes.map(n => n.id);
  return {
    members,
    stubs: answer.stubs.map(s => s.id),
    // The edges between members: those of the answer's graph, or (a scope opened with `open: true` answers with its scene) the scene's routes.
    inner: answer.graph ? answer.graph.edges.map(e => ({id: e.id, source: e.source, target: e.target})) : answer.scene.routes.map(r => ({id: r.id, source: r.source, target: r.target})),
    across: answer.boundary.map(b => ({id: b.edge, source: b.source, target: b.target, member: b.member, other: b.other})),
  };
}

/** The indices of the answers that request `i` of `step` refers to (`{"$ref": "N.path"}`), and those they refer to in turn, in order, with `i` last. */
export function closure(step, i, seen = new Set()) {
  if (seen.has(i)) return [];
  seen.add(i);
  const refs = [];
  const walk = v => {
    if (Array.isArray(v)) v.forEach(walk);
    else if (v && typeof v === 'object') { if (typeof v.$ref === 'string' && /^\d/.test(v.$ref)) refs.push(Number(v.$ref.split('.')[0])); else Object.values(v).forEach(walk); }
  };
  walk(step.requests[i]);
  // A scope step's later requests act on the session the earlier ones built: each needs all those before it.
  if (step.session) for (let k = 0; k < i; k++) refs.push(k);
  return [...new Set([...refs.flatMap(r => closure(step, r, seen)), i])].sort((a, b) => a - b);
}

/** The ids an answer draws (scene boxes, overview entries, scope members): what a beat's camera may name. */
export function drawnIds(answer) {
  if (!answer) return new Set();
  if (answer.scene) return new Set(answer.scene.nodes.map(n => n.id));
  if (answer.overview) return new Set(answer.overview.ids);
  return new Set();
}
