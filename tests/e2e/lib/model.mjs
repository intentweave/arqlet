// The harness's own model of the graph: what the final graph must be after any sequence of changes. It is applied by plain
// JavaScript (maps), independent of the engine, and every change is also written to PGlite as the rows a writer would write.
import {rng} from './rng.mjs';

const TIERS = ['core', 'service', 'adapter', 'tool'];
const MODULE_KINDS = ['module', 'legacy'];
const EDGE_KINDS = ['imports', 'tests'];

export class Model {
  constructor() {
    this.nodes = new Map(); // id -> {id, kind, label, parentId}
    this.edges = new Map(); // id -> {id, kind, source, target}
    this.nprops = new Map(); // id -> {key: value}
    this.eprops = new Map();
    this.counter = 0;
  }

  /** A generated code-dependency-like graph: packages hold modules; modules import modules (mostly inside the package). */
  static generate({modules, seed}) {
    const random = rng(seed);
    const model = new Model();
    const packages = Math.max(3, Math.round(modules / 40));
    for (let p = 0; p < packages; p++) model.nodes.set(`p${p}`, {id: `p${p}`, kind: 'package', label: `package ${p}`, parentId: null});
    const members = Array.from({length: packages}, () => []);
    for (let i = 0; i < modules; i++) {
      const p = random.int(packages);
      members[p].push(`m${i}`);
      model.nodes.set(`m${i}`, {id: `m${i}`, kind: 'module', label: `module ${i}`, parentId: `p${p}`});
      model.nprops.set(`m${i}`, {tier: random.pick(TIERS), loc: 20 + Math.floor(random() ** 3 * 4000), owner: `team-${random.int(40)}`});
    }
    let e = 0;
    for (let i = 0; i < modules; i++) {
      const parent = model.nodes.get(`m${i}`).parentId;
      for (let k = 1 + random.int(3); k > 0; k--) {
        const pool = random.chance(0.8) ? members[Number(parent.slice(1))] : null;
        const to = pool ? random.pick(pool) : `m${random.int(modules)}`;
        const id = `e${e++}`;
        // Cycles, self-loops and parallel edges happen by construction (`to` may be `m${i}` or repeat).
        model.edges.set(id, {id, kind: random.chance(0.06) ? 'tests' : 'imports', source: `m${i}`, target: to});
        model.eprops.set(id, {cost: 1 + random.int(5)});
      }
    }
    model.counter = e;
    return model;
  }

  modules() { return [...this.nodes.values()].filter(n => n.kind === 'module' || n.kind === 'legacy').map(n => n.id); }
  packages() { return [...this.nodes.values()].filter(n => n.kind === 'package').map(n => n.id); }

  /** The graph as an import takes it, in id order. */
  graph() {
    const byId = (a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);
    const nodes = [...this.nodes.values()].sort(byId).map(n => ({id: n.id, kind: n.kind, label: n.label, ...(n.parentId ? {parentId: n.parentId} : {})}));
    const edges = [...this.edges.values()].sort(byId).map(e => ({id: e.id, kind: e.kind, source: e.source, target: e.target}));
    return {nodes, edges};
  }

  /** The complete properties, as `diff` takes them and a first `payload` sets them. */
  properties() {
    const nodes = {};
    const edges = {};
    for (const [id, p] of this.nprops) if (this.nodes.has(id) && Object.keys(p).length) nodes[id] = p;
    for (const [id, p] of this.eprops) if (this.edges.has(id) && Object.keys(p).length) edges[id] = p;
    return {nodes, edges};
  }

  /** A hash-like key of the content, for `revisionKey`. */
  key() {
    let h = 2166136261 >>> 0;
    const mix = text => { for (let i = 0; i < text.length; i++) h = Math.imul(h ^ text.charCodeAt(i), 16777619) >>> 0; };
    mix(JSON.stringify(this.graph()));
    mix(JSON.stringify(this.properties()));
    return `k${h.toString(16)}-${this.nodes.size}-${this.edges.size}`;
  }

  pgRow(id) {
    const n = this.nodes.get(id);
    return {id, kind: n.kind, label: n.label, parentId: n.parentId, props: this.nprops.get(id) ?? {}};
  }

  pgEdge(id) {
    const e = this.edges.get(id);
    return {id, source: e.source, target: e.target, kind: e.kind, props: this.eprops.get(id) ?? {}};
  }

  /**
   * One random change. Returns the engine's three forms of it (`patch`, `payload`) and the rows to write to PGlite (`pg`, the
   * argument of `publish`); the model itself is changed. An id is never reused, so content of a removed element cannot come back.
   */
  step(random) {
    const modules = this.modules();
    const touched = new Set(); // node ids whose row is rewritten in PGlite
    const touchedEdges = new Set();
    const patch = {};
    const payload = {};
    const deleteNodes = [];
    const deleteEdges = [];
    const setNode = (id, props) => { this.nprops.set(id, {...(this.nprops.get(id) ?? {}), ...props}); ((payload.set ??= {}).nodes ??= {})[id] = {...(payload.set.nodes[id] ?? {}), ...props}; touched.add(id); };
    const choose = random.pick(['addModules', 'addModules', 'addEdges', 'addEdges', 'removeEdges', 'removeModules', 'relabel', 'recategorize', 'move', 'retarget', 'setProps', 'setProps', 'unsetProps']);
    const some = (list, k) => Array.from({length: Math.min(k, list.length)}, () => random.pick(list));
    const unique = list => [...new Set(list)];
    const live = () => this.modules();
    switch (choose) {
      case 'addModules': {
        const packages = this.packages();
        for (let k = 1 + random.int(5); k > 0; k--) {
          const id = `x${this.counter++}`;
          const node = {id, kind: 'module', label: `module ${id}`, parentId: random.pick(packages)};
          this.nodes.set(id, node);
          (patch.nodes ??= []).push({id, kind: node.kind, label: node.label, parentId: node.parentId});
          setNode(id, {tier: random.pick(TIERS), loc: 20 + random.int(4000), owner: `team-${random.int(40)}`});
          const pool = live();
          for (let j = random.int(3); j > 0; j--) {
            const edge = {id: `y${this.counter++}`, kind: random.pick(EDGE_KINDS), source: random.chance(0.5) ? id : random.pick(pool), target: random.chance(0.5) ? id : random.pick(pool)};
            this.edges.set(edge.id, edge);
            (patch.edges ??= []).push(edge);
            this.eprops.set(edge.id, {cost: 1 + random.int(5)});
            ((payload.set ??= {}).edges ??= {})[edge.id] = {cost: this.eprops.get(edge.id).cost};
            touchedEdges.add(edge.id);
          }
        }
        break;
      }
      case 'addEdges':
        for (let k = 1 + random.int(8); k > 0; k--) {
          const edge = {id: `y${this.counter++}`, kind: random.pick(EDGE_KINDS), source: random.pick(modules), target: random.pick(modules)};
          this.edges.set(edge.id, edge);
          (patch.edges ??= []).push(edge);
          this.eprops.set(edge.id, {cost: 1 + random.int(5)});
          ((payload.set ??= {}).edges ??= {})[edge.id] = {cost: this.eprops.get(edge.id).cost};
          touchedEdges.add(edge.id);
        }
        break;
      case 'removeEdges': {
        const ids = unique(some([...this.edges.keys()], 1 + random.int(8)));
        for (const id of ids) { this.edges.delete(id); this.eprops.delete(id); deleteEdges.push(id); }
        patch.removeEdges = ids;
        break;
      }
      case 'removeModules': {
        const ids = unique(some(modules, 1 + random.int(4)));
        const gone = new Set(ids);
        for (const id of ids) { this.nodes.delete(id); this.nprops.delete(id); deleteNodes.push(id); }
        for (const [id, e] of [...this.edges]) if (gone.has(e.source) || gone.has(e.target)) { this.edges.delete(id); this.eprops.delete(id); deleteEdges.push(id); }
        patch.removeNodes = ids;
        break;
      }
      case 'relabel':
        for (const id of unique(some(modules, 1 + random.int(5)))) {
          const label = `${this.nodes.get(id).label.replace(/ \(r\d+\)$/, '')} (r${random.int(100)})`;
          this.nodes.get(id).label = label;
          (patch.changeNodes ??= []).push({id, label});
          touched.add(id);
        }
        break;
      case 'recategorize':
        for (const id of unique(some(modules, 1 + random.int(5)))) {
          const kind = random.pick(MODULE_KINDS);
          this.nodes.get(id).kind = kind;
          (patch.changeNodes ??= []).push({id, kind});
          touched.add(id);
        }
        break;
      case 'move': {
        const packages = this.packages();
        for (const id of unique(some(modules, 1 + random.int(5)))) {
          const parentId = random.pick(packages);
          this.nodes.get(id).parentId = parentId;
          (patch.changeNodes ??= []).push({id, parentId});
          touched.add(id);
        }
        break;
      }
      case 'retarget':
        for (const id of unique(some([...this.edges.keys()], 1 + random.int(6)))) {
          const edge = this.edges.get(id);
          const change = random.chance(0.5) ? {kind: random.pick(EDGE_KINDS)} : {target: random.pick(modules)};
          Object.assign(edge, change);
          (patch.changeEdges ??= []).push({id, ...change});
          touchedEdges.add(id);
        }
        break;
      case 'setProps':
        for (const id of unique(some(modules, 1 + random.int(6)))) {
          setNode(id, random.chance(0.5) ? {tier: random.pick(TIERS)} : {loc: 20 + random.int(4000), owner: `team-${random.int(40)}`});
        }
        break;
      case 'unsetProps':
        for (const id of unique(some(modules, 1 + random.int(4)))) {
          const key = random.pick(['loc', 'owner', 'tier']);
          const props = {...(this.nprops.get(id) ?? {})};
          delete props[key];
          this.nprops.set(id, props);
          (((payload.unset ??= {}).nodes ??= {})[id] ??= []).push(key);
          touched.add(id);
        }
        break;
    }
    // A node's own content can be both set and unset in one step only through different keys; the order is unset after set,
    // which for distinct keys is the same as the model's.
    for (const [id, keys] of Object.entries(payload.unset?.nodes ?? {})) payload.unset.nodes[id] = unique(keys);
    const pg = {
      nodes: [...touched].filter(id => this.nodes.has(id)).map(id => this.pgRow(id)),
      edges: [...touchedEdges].filter(id => this.edges.has(id)).map(id => this.pgEdge(id)),
      deleteNodes,
      deleteEdges,
    };
    return {what: choose, patch, payload: Object.keys(payload).length ? payload : null, pg};
  }
}

/** PGlite's rows as a model-shaped snapshot, to check that the writer and the model agree. */
export async function dumpPg(db, source) {
  const nodes = await db.query('SELECT id, kind, label, parent_id, props FROM nodes WHERE source = $1 ORDER BY id', [source]);
  const edges = await db.query('SELECT id, src, dst, kind, props FROM edges WHERE source = $1 ORDER BY id', [source]);
  return {
    graph: {
      nodes: nodes.map(n => ({id: n.id, kind: n.kind, label: n.label, ...(n.parent_id ? {parentId: n.parent_id} : {})})),
      edges: edges.map(e => ({id: e.id, kind: e.kind, source: e.src, target: e.dst})),
    },
    properties: {
      nodes: Object.fromEntries(nodes.filter(n => Object.keys(n.props).length).map(n => [n.id, n.props])),
      edges: Object.fromEntries(edges.filter(e => Object.keys(e.props).length).map(e => [e.id, e.props])),
    },
  };
}

/** The model as `generate.mjs`'s `load` takes it. */
export function pgGraph(model) {
  return {nodes: [...model.nodes.keys()].map(id => model.pgRow(id)), edges: [...model.edges.keys()].map(id => model.pgEdge(id))};
}
