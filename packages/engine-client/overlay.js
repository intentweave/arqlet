// Provisional (#650, ADR 0049 section 5a): `openOverlayWith(run, overlay, loadBlocks, init)` runs the demand loop of the stateless
// `openOverlay` operation on any engine function (`run(request) -> response`): the first demand names the top-level ids, opening a
// group (`init.expand`) demands that group's children only. `loadBlocks(demand, {round, revision})` answers blocks (a list, or
// `{ok, blocks}` as `referenceBlocks`). Nothing is kept between calls: pass `init.blocks` (the `blocks` of an earlier answer) to open
// another group without loading the top level again.
const DEFAULT_MAX_ROUNDS = 20;

export async function openOverlayWith(run, overlay, loadBlocks, {expand, blocks = [], maxRounds = DEFAULT_MAX_ROUNDS, maxDemand, revision = overlay?.revision, signal} = {}) {
  if (typeof run !== 'function') throw TypeError('run is a function: (request) => response');
  if (typeof loadBlocks !== 'function') throw TypeError('loadBlocks is a function: (demand) => blocks');
  if (!Number.isInteger(maxRounds) || maxRounds < 1) throw TypeError('maxRounds is a positive integer');
  const held = [...blocks];
  let round;
  for (let n = 1; n <= maxRounds; n++) {
    if (signal?.aborted) return {ok: false, error: 'cancelled'};
    const answer = await run({op: 'openOverlay', overlay, ...(expand?.length ? {expand} : {}), ...(held.length ? {blocks: held} : {}),
      ...(round === undefined ? {} : {round}), ...(maxDemand === undefined ? {} : {maxDemand}), ...(revision === undefined ? {} : {revision})});
    if (answer.ok) return {...answer, blocks: held};
    if (answer.error !== 'demand') return answer;
    if (n === maxRounds) return {ok: false, error: 'demandRounds', maxRounds, demand: answer.demand};
    let loaded;
    try {
      loaded = await loadBlocks(answer.demand, {round: answer.demand.round, ...(revision === undefined ? {} : {revision}), ...(signal ? {signal} : {})});
    } catch (error) {
      return {ok: false, error: `loadBlocks failed: ${error?.message ?? error}`, demand: answer.demand};
    }
    const more = Array.isArray(loaded) ? loaded : loaded?.blocks;
    if (!Array.isArray(more) || loaded?.ok === false) return {ok: false, error: loaded?.error ?? 'loadBlocks gave no blocks', demand: answer.demand};
    held.push(...more);
    round = answer.demand.round;
  }
}
