// The engine side of the try-it page (#986): turns an edit of the text (or of the JSON) into a `patch` of the graph the engine holds
// and keeps the drawing of the boxes the edit did not touch. Shared by the page (an engine in a worker) and by the tests (the module
// in Node), so that both send the same requests. No DOM. Every change goes through `dispatch` (the requests `import`, `patch`,
// `direction`, `strategy`, `shape`, `configure`, `toggle`, `scene`); no graph semantics are added here. Provisional (ADR 0047).

export const STRATEGIES = ['layered', 'organic', 'octilinear'];
const STRATEGY_OF = {layered: 'none', organic: 'organic', octilinear: 'octilinear'};
/** The most boxes the page lays out (a bounded view, as everywhere in the engine). */
export const NODE_LIMIT = 300;

/** The measured box of an edge text: the engine reads no font, so the page says how large the text is (7 units a character). */
export function measureText(text) {
  const lines = String(text).split('\n');
  return {text: String(text), width: Math.max(...lines.map(l => l.length)) * 7 + 16, height: lines.length * 16 + 6};
}
const labelSpecs = edgeLabels => Object.fromEntries(Object.entries(edgeLabels ?? {}).map(([id, text]) => [id, measureText(text)]));

// The graph as the engine takes it for this view: the page's options (strategy, direction) over the graph's own. A strategy other
// than layered needs a free direction (the engine refuses a ranked layout silently replaced by a stress placement).
export function effectiveGraph(graph, view = {}) {
  const strategy = view.strategy ?? 'layered';
  if (!(strategy in STRATEGY_OF)) throw Error(`unknown strategy "${strategy}"`);
  const direction = strategy === 'layered' ? (view.direction ?? graph.defaultDirection ?? 'tb') : 'auto';
  const out = {...graph, defaultDirection: direction};
  // The directions of containers are ranked-layout decisions too.
  if (strategy !== 'layered') delete out.containerDirections;
  if (strategy === 'layered') delete out.defaultStrategy; else out.defaultStrategy = STRATEGY_OF[strategy];
  return out;
}

const same = (a, b) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
// What a patch can say about a node or an edge; anything else that differs makes the edit a full import.
const nodeRest = n => { const {id, kind, label, parentId, shape, apex, points, ...rest} = n; return rest; };
const edgeRest = e => { const {id, kind, source, target, ...rest} = e; return rest; };
const graphRest = g => { const {nodes, edges, defaultDirection, defaultStrategy, containerDirections, ...rest} = g; return rest; };

/**
 * What changed from graph `a` to graph `b` (both in the engine's form), as `{patch, shapes, directions, strategy, direction}`:
 * `patch` a `GraphPatch` or null when nodes and edges are the same, `shapes` the nodes whose shape or corners changed (a
 * `shape` request each), `directions` the containers whose direction changed (container id to value or null). Returns null
 * when the difference is not one a patch can carry (ports, buses, other fields): a full import then.
 */
export function diffGraphs(a, b) {
  if (!same(graphRest(a), graphRest(b))) return null;
  const old = new Map(a.nodes.map(n => [n.id, n]));
  const now = new Map(b.nodes.map(n => [n.id, n]));
  const changeNodes = [];
  const shapes = [];
  for (const n of b.nodes) {
    const o = old.get(n.id);
    if (!o) continue;
    if (!same(nodeRest(o), nodeRest(n)) || ((o.apex ?? 'right') !== (n.apex ?? 'right') && (n.shape === 'triangle' || o.shape === 'triangle'))) return null;
    const change = {id: n.id};
    if (o.kind !== n.kind) change.kind = n.kind;
    if (o.label !== n.label) change.label = n.label;
    if ((o.parentId ?? null) !== (n.parentId ?? null)) change.parentId = n.parentId ?? null;
    if (Object.keys(change).length > 1) changeNodes.push(change);
    if ((o.shape ?? 'rect') !== (n.shape ?? 'rect') || !same(o.points, n.points)) shapes.push(n);
  }
  // A removed node takes what it holds with it; only the topmost removed ones are named (a child moved out is changed first).
  const removed = a.nodes.filter(n => !now.has(n.id));
  const removedIds = new Set(removed.map(n => n.id));
  const movedOut = id => { const n = now.get(id); return n && (n.parentId ?? null) !== (old.get(id).parentId ?? null); };
  const topmost = n => { for (let at = old.get(n.id)?.parentId; at; at = old.get(at)?.parentId) if (removedIds.has(at) && !movedOut(at)) return false; return true; };
  const removeNodes = removed.filter(topmost).map(n => n.id);
  // Added nodes, a parent before its children.
  const added = b.nodes.filter(n => !old.has(n.id));
  const addedIds = new Set(added.map(n => n.id));
  const ordered = [];
  const put = n => {
    if (ordered.includes(n)) return;
    if (n.parentId && addedIds.has(n.parentId)) put(now.get(n.parentId));
    ordered.push(n);
  };
  added.forEach(put);

  const oldEdges = new Map(a.edges.map(e => [e.id, e]));
  const nowEdges = new Map(b.edges.map(e => [e.id, e]));
  const changeEdges = [];
  for (const e of b.edges) {
    const o = oldEdges.get(e.id);
    if (!o) continue;
    if (!same(edgeRest(o), edgeRest(e))) return null;
    const change = {id: e.id};
    for (const k of ['kind', 'source', 'target']) if (o[k] !== e[k]) change[k] = e[k];
    if (Object.keys(change).length > 1) changeEdges.push(change);
  }
  // An edge of a removed node goes with it; naming it again would be refused.
  const goes = e => removedIds.has(e.source) || (e.target !== null && removedIds.has(e.target));
  const removeEdges = a.edges.filter(e => !nowEdges.has(e.id) && !goes(e)).map(e => e.id);
  const edges = b.edges.filter(e => !oldEdges.has(e.id));

  const patch = {};
  if (ordered.length) patch.nodes = ordered;
  if (edges.length) patch.edges = edges;
  if (removeNodes.length) patch.removeNodes = removeNodes;
  if (removeEdges.length) patch.removeEdges = removeEdges;
  if (changeNodes.length) patch.changeNodes = changeNodes;
  if (changeEdges.length) patch.changeEdges = changeEdges;
  const directions = {};
  const ids = new Set([...Object.keys(a.containerDirections ?? {}), ...Object.keys(b.containerDirections ?? {})]);
  for (const id of ids) {
    if ((a.containerDirections?.[id] ?? null) !== (b.containerDirections?.[id] ?? null) && now.has(id)) directions[id] = b.containerDirections?.[id] ?? null;
  }
  return {patch: Object.keys(patch).length ? patch : null, shapes, directions,
    direction: a.defaultDirection !== b.defaultDirection ? b.defaultDirection : undefined,
    strategy: (a.defaultStrategy ?? 'none') !== (b.defaultStrategy ?? 'none') ? (b.defaultStrategy ?? 'none') : undefined};
}

const boxes = scene => new Map(scene.nodes.map(n => [n.id, n.bounds]));

/**
 * A live view over an engine. `run(request)` returns the answer or a promise of it. `update(input, view)` takes `input` =
 * `{graph, edgeLabels}` (the engine's graph form and the texts of edges by id) and `view` = `{strategy, direction}` and answers
 * `{ok, via, scene, snapshot, kept, moved, ...}`; `via` is `import` (the first render, or after a refusal or a difference no patch
 * carries) or `patch`. Updates run one at a time, in order; one that a newer update overtook before it started is not run and
 * answers `{stale: true}`, and one overtaken while it ran answers `{stale: true}` too, with its work kept (the next update diffs
 * against it). `toggle(id)` collapses or expands a container. Provisional.
 */
export function createLiveView(run, {limit = NODE_LIMIT, collapsed = []} = {}) {
  let state = null; // {snapshot, graph, edgeLabels, scene}
  let wanted = new Set(collapsed);
  let latest = 0;
  let chain = Promise.resolve();
  const stats = {imports: 0, patches: 0, requests: 0};

  const send = async request => {
    stats.requests++;
    const answer = await run(request);
    if (!answer.ok) throw Object.assign(Error(answer.error ?? 'the engine refused the request'), {refused: true, answer});
    return answer;
  };
  const edit = (snapshot, body) => send({snapshot, expectedRevision: snapshot.revision, expectedLayoutVersion: snapshot.layoutVersion, ...body});

  async function fresh(graph, edgeLabels) {
    stats.imports++;
    let {snapshot} = await send({op: 'import', graph, limit, options: {edgeLabels: labelSpecs(edgeLabels)}});
    // The containers the visitor had collapsed stay collapsed where they still exist.
    const groups = new Set(graph.nodes.filter(n => graph.nodes.some(c => c.parentId === n.id)).map(n => n.id));
    const open = new Set(snapshot.collapsedIds ?? []);
    for (const id of wanted) if (groups.has(id) && !open.has(id)) ({snapshot} = await edit(snapshot, {op: 'toggle', nodeId: id}));
    return snapshot;
  }

  async function apply(input, view) {
    const graph = effectiveGraph(input.graph, view);
    const edgeLabels = input.edgeLabels ?? {};
    if (graph.nodes.length > limit) throw Object.assign(Error(`this page lays out at most ${limit} boxes at once; the graph has ${graph.nodes.length}`), {limitExceeded: true});
    const before = state?.scene ? boxes(state.scene) : new Map();
    let via = 'import';
    let refusal = null;
    let snapshot;
    const diff = state ? diffGraphs(state.graph, graph) : null;
    if (diff) {
      try {
        snapshot = state.snapshot;
        if (diff.patch) ({snapshot} = await edit(snapshot, {op: 'patch', patch: diff.patch}));
        for (const n of diff.shapes) ({snapshot} = await edit(snapshot, {op: 'shape', nodeId: n.id, shape: n.shape ?? 'rect', apex: n.apex ?? null, points: n.points ?? null}));
        if (diff.direction !== undefined) ({snapshot} = await edit(snapshot, {op: 'direction', nodeId: null, direction: diff.direction}));
        if (diff.strategy !== undefined) ({snapshot} = await edit(snapshot, {op: 'strategy', nodeId: null, strategy: diff.strategy}));
        for (const [nodeId, direction] of Object.entries(diff.directions)) ({snapshot} = await edit(snapshot, {op: 'direction', nodeId, direction}));
        if (!same(state.edgeLabels, edgeLabels)) ({snapshot} = await edit(snapshot, {op: 'configure', options: {edgeLabels: labelSpecs(edgeLabels)}}));
        via = 'patch';
        stats.patches++;
      } catch (error) {
        if (!error.refused) throw error;
        refusal = error.message;
      }
    }
    if (via !== 'patch') snapshot = await fresh(graph, edgeLabels);
    const {scene} = await send({op: 'scene', snapshot});
    wanted = new Set(snapshot.collapsedIds ?? []);
    const now = boxes(scene);
    let kept = 0;
    let moved = 0;
    for (const [id, b] of now) {
      const o = before.get(id);
      if (!o) continue;
      if (o.x === b.x && o.y === b.y && o.width === b.width && o.height === b.height) kept++; else moved++;
    }
    state = {snapshot, graph, edgeLabels: {...edgeLabels}, scene};
    return {ok: true, via, ...(refusal ? {refusal} : {}), scene, snapshot, revision: snapshot.revision, kept, moved, added: [...now.keys()].filter(id => !before.has(id)).length};
  }

  const guard = fn => async () => {
    try { return await fn(); } catch (error) {
      if (error.limitExceeded || error.refused) return {ok: false, error: error.message};
      throw error;
    }
  };

  return {
    stats,
    /** The scene on screen (the last answered), or null. */
    get scene() { return state?.scene ?? null; },
    update(input, view = {}) {
      const ticket = ++latest;
      const job = chain.then(async () => {
        if (ticket !== latest) return {stale: true};
        const answer = await guard(() => apply(input, view))();
        return ticket === latest ? answer : {...answer, stale: true};
      });
      chain = job.catch(() => {});
      return job;
    },
    toggle(nodeId) {
      const ticket = latest;
      const job = chain.then(guard(async () => {
        if (!state) return {ok: false, error: 'nothing is drawn yet'};
        const {snapshot} = await edit(state.snapshot, {op: 'toggle', nodeId});
        const {scene} = await send({op: 'scene', snapshot});
        wanted = new Set(snapshot.collapsedIds ?? []);
        state = {...state, snapshot, scene};
        return {ok: true, via: 'toggle', scene, snapshot, revision: snapshot.revision, kept: 0, moved: 0, ...(ticket !== latest ? {stale: true} : {})};
      }));
      chain = job.catch(() => {});
      return job;
    },
    /** The ids of the containers that are collapsed. */
    get collapsed() { return [...wanted]; },
  };
}
