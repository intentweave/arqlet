// Provisional (#650, ADR 0049 section 5a): `openOverlayWith(run, overlay, loadBlocks, init)` runs the demand loop of the stateless
// `openOverlay` operation on any engine function (`run(request) -> response`): the first demand names the top-level ids, opening a
// group (`init.expand`) demands that group's children only. `loadBlocks(demand, {round, revision})` answers blocks (a list, or
// `{ok, blocks}` as `referenceBlocks`). Nothing is kept between calls: pass `init.blocks` (the `blocks` of an earlier answer) to open
// another group without loading the top level again.
const DEFAULT_MAX_ROUNDS = 20;

export async function openOverlayWith(run, overlay, loadBlocks, {expand, blocks = [], maxRounds = DEFAULT_MAX_ROUNDS, maxDemand, revision = overlay?.revision, signal, realEdges, withPayload, payload, graph} = {}) {
  if (typeof run !== 'function') throw TypeError('run is a function: (request) => response');
  if (typeof loadBlocks !== 'function') throw TypeError('loadBlocks is a function: (demand) => blocks');
  if (!Number.isInteger(maxRounds) || maxRounds < 1) throw TypeError('maxRounds is a positive integer');
  const held = [...blocks];
  let round;
  for (let n = 1; n <= maxRounds; n++) {
    if (signal?.aborted) return {ok: false, error: 'cancelled'};
    const answer = await run({op: 'openOverlay', overlay, ...(expand?.length ? {expand} : {}), ...(held.length ? {blocks: held} : {}),
      ...(round === undefined ? {} : {round}), ...(maxDemand === undefined ? {} : {maxDemand}), ...(revision === undefined ? {} : {revision}),
      ...(realEdges ? {realEdges: true} : {}), ...(withPayload ? {withPayload: true} : {}), ...(payload ? {payload} : {}), ...(graph ? {graph} : {})});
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

// Provisional (#836): the session form. The engine session holds the overlay and the blocks, so only the blocks a demand loads travel.
// `first` is the request that starts the loop: `{op: 'openOverlay', open: true, overlay}` (hold an overlay), `{op: 'openOverlay'}`
// (continue on the held one) or `{op: 'refreshOverlay', overlay}`; the rest of the request (`expand`, `realEdges`, `withPayload`,
// `revision`) is part of it. After the first round the loop continues with `openOverlay` and the new blocks only.
export async function overlaySessionWith(run, first, loadBlocks, {maxRounds = DEFAULT_MAX_ROUNDS, signal} = {}) {
  if (typeof run !== 'function') throw TypeError('run is a function: (request) => response');
  if (typeof loadBlocks !== 'function') throw TypeError('loadBlocks is a function: (demand) => blocks');
  let request = first, round, revision = first.revision ?? first.overlay?.revision;
  for (let n = 1; n <= maxRounds; n++) {
    if (signal?.aborted) return {ok: false, error: 'cancelled'};
    const answer = await run(round === undefined ? request : {...request, round});
    if (answer.ok || answer.error !== 'demand') return answer;
    if (n === maxRounds) return {ok: false, error: 'demandRounds', maxRounds, demand: answer.demand};
    let loaded;
    try {
      loaded = await loadBlocks(answer.demand, {round: answer.demand.round, ...(revision === undefined ? {} : {revision}), ...(signal ? {signal} : {})});
    } catch (error) {
      return {ok: false, error: `loadBlocks failed: ${error?.message ?? error}`, demand: answer.demand};
    }
    const more = Array.isArray(loaded) ? loaded : loaded?.blocks;
    if (!Array.isArray(more) || loaded?.ok === false) return {ok: false, error: loaded?.error ?? 'loadBlocks gave no blocks', demand: answer.demand};
    const {overlay: _overlay, open: _open, ...rest} = first;
    request = {...rest, op: 'openOverlay', blocks: more};
    round = answer.demand.round;
  }
}

// Provisional (#836): an overlay delivered to a session in pieces of `pageSize` items (nodes, then links). The engine states the cursor
// after each piece and the loop sends it back; a refusal (`cursor`, `stale`, `overlay`) ends the delivery and is returned as it is.
// The last answer has `done: true` (and `refreshed` when the overlay replaced a held one).
export async function deliverOverlay(run, overlay, {pageSize = 1000, signal} = {}) {
  if (typeof run !== 'function') throw TypeError('run is a function: (request) => response');
  if (!Number.isInteger(pageSize) || pageSize < 1) throw TypeError('pageSize is a positive integer');
  const items = [...overlay.nodes.map(item => ['nodes', item]), ...(overlay.links ?? []).map(item => ['links', item])];
  let cursor = 0, answer;
  do {
    if (signal?.aborted) return {ok: false, error: 'cancelled'};
    const part = items.slice(cursor, cursor + pageSize);
    const end = cursor + part.length >= items.length;
    answer = await run({op: 'overlayPiece', revision: overlay.revision, cursor,
      nodes: part.filter(([k]) => k === 'nodes').map(([, i]) => i), ...(overlay.links ? {links: part.filter(([k]) => k === 'links').map(([, i]) => i)} : {}),
      ...(end ? {done: true} : {})});
    if (!answer.ok) return answer;
    cursor = answer.cursor;
  } while (!answer.done);
  return answer;
}
