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
    if (typeof value.$ref === 'string') return value.$ref === 'graph' ? graph : getPath(answers, value.$ref);
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, resolve(v, answers, graph)]));
  }
  return value;
}

// The demand loop of a scope request on the whole dataset (as the playground's `scopeStore`): the engine names the blocks it
// needs, the page reads them from the dataset with `referenceBlocks`, and the request repeats with all blocks so far.
async function runScope(run, request, graph, maxRounds = 20) {
  const {driver: _driver, ...body} = request;
  const revision = 1;
  const blocks = [];
  let round;
  let answer;
  for (let n = 1; n <= maxRounds; n++) {
    answer = await run({...body, revision, ...(blocks.length ? {blocks: [...blocks]} : {}), ...(round === undefined ? {} : {round})});
    if (answer.ok || answer.error !== 'demand') return {...answer, rounds: answer.rounds ?? n};
    const more = await run({op: 'referenceBlocks', graph, revision, demands: answer.demand.blocks});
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
    return await runRequests(session.run, step, graph, options);
  } finally {
    await session.close();
  }
}

/** The answers of a step's requests, in order. A request that needs an answer that is not there fails with its own error. */
export async function runRequests(run, step, graph, {only} = {}) {
  const answers = [];
  for (const [i, request] of step.requests.entries()) {
    if (only && !only.includes(i)) { answers.push(null); continue; }
    const body = resolve(request, answers, graph);
    answers.push(request.driver === 'scope' ? await runScope(run, body, graph) : await run(body));
  }
  return answers;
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
  return {
    members: answer.graph.nodes.map(n => n.id),
    stubs: answer.stubs.map(s => s.id),
    inner: answer.graph.edges.map(e => ({id: e.id, source: e.source, target: e.target})),
    across: answer.boundary.map(b => ({id: b.edge, source: b.source, target: b.target, member: b.member, other: b.other})),
  };
}
