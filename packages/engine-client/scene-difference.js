// Provisional (ADR 0023, D1): applies the answer of the engine's operation `sceneDifference` to the scene a render-only
// client holds. Pure: no DOM, no engine.

const KEYS = {nodes: ['id'], routes: ['id'], ports: ['id'], labels: ['kind', 'id'], crossings: ['edgeId', 'containerId', 'ordinal']};

const sameVersion = (a, b) => !!a && !!b && a.revision === b.revision && a.layoutVersion === b.layoutVersion && a.digest === b.digest;
const show = v => (v ? `revision ${v.revision}, layout version ${v.layoutVersion}, digest ${v.digest}` : 'none');

function applyList(name, list, change) {
  const fields = KEYS[name];
  // The key as the engine names it in `removed`: the field itself, or the fields as an array.
  const keyOf = item => JSON.stringify(fields.length === 1 ? item[fields[0]] : fields.map(f => item[f]));
  const removed = new Set((change.removed ?? []).map(k => JSON.stringify(k)));
  const changed = new Map((change.changed ?? []).map(item => [keyOf(item), item]));
  const added = change.added ?? [];
  const current = item => changed.get(keyOf(item)) ?? item;
  if (!change.order) return [...list.filter(item => !removed.has(keyOf(item))).map(current), ...added];
  const out = [];
  let next = 0;
  for (const entry of change.order) {
    if (Array.isArray(entry)) {
      const [start, count] = entry;
      for (let i = start; i < start + count; i++) out.push(current(list[i]));
    } else {
      for (let i = 0; i < entry; i++) out.push(added[next++]);
    }
  }
  return out;
}

/**
 * What the client holds after `answer`: `{scene, version}`. A whole answer (`scene`) replaces whatever was held; a
 * difference is applied to `held` (not changed itself; unchanged elements are shared). Throws on a refused answer and on an
 * answer to another version than the one held (a difference, or the whole scene sent in its place, which names `from`):
 * a stale answer is never applied.
 */
export function applySceneDifference(held, answer) {
  if (answer?.ok !== true) throw Error(answer?.error ?? 'Not an answer of sceneDifference.');
  if (answer.scene && !answer.from) return {scene: answer.scene, version: answer.to};
  if (!sameVersion(held?.version, answer.from)) {
    throw Error(`The difference is from another version of the scene (${show(answer.from)}) than the one held (${show(held?.version)}); ask for the whole scene.`);
  }
  if (answer.scene) return {scene: answer.scene, version: answer.to};
  const {lists = {}, set = {}, unset = []} = answer.difference;
  const next = {...held.scene, ...set};
  for (const name of unset) delete next[name];
  for (const [name, change] of Object.entries(lists)) next[name] = applyList(name, held.scene[name], change);
  // The engine writes a scene's fields in the order of their names; so does this.
  const scene = Object.fromEntries(Object.keys(next).sort().map(name => [name, next[name]]));
  return {scene, version: answer.to};
}
