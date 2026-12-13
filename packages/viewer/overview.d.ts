/**
 * The result of the engine's `overview` operation (`Overview` in `@arqlet/contracts`, ADR 0018). Provisional. Arrays are
 * indexed by node, in input order. A viewer also takes one without labels, kinds and representation (each node is then
 * named by its id; rules and the level of detail do not apply). A request with `edgeData: true` also answers each edge's
 * kind (`edgeKinds[edgeKind[k]]`) and weight (`edgeWeight?.[k] ?? 1`) for edge `k` (`edges[2k]` to `edges[2k + 1]`),
 * for a host without the graph. A request with `containerStats: true` also answers, per container, its inner-edge share
 * and modularity term and the modularity per depth (`containerStats`); the viewer does not read them.
 */
export type OverviewResult = Omit<import('@arqlet/contracts').Overview, 'labels' | 'kinds' | 'kind' | 'representation'>
  & Partial<Pick<import('@arqlet/contracts').Overview, 'labels' | 'kinds' | 'kind' | 'representation'>>;

export interface OverviewModel {
  overview: OverviewResult;
  n: number;
  children: number[][];
  roots: number[];
  depth: Int32Array;
  /** The clusters that give the colours: the top level, or under a single root its children. */
  tops: number[];
  /** The colour cluster of every node (its ancestor among `tops`). */
  cluster: Int32Array;
  /** The number of leaves below every node (1 for a leaf). */
  leaves: Int32Array;
  /** The number of nodes below every node. */
  size: Int32Array;
  index: Map<string, number>;
  /** The result's edge ids (see `resolvedEdgeIds`, else the result's own `edgeIds` of a request with `edgeIds: true`), or null. */
  edgeIds: string[] | null;
  /** The outermost node of every node's chain: a node that is its parent's only child and has the same disc (overview
   * option `chains`) is drawn, named and picked with its parent. The node itself when it is in no chain. */
  chainTop: Int32Array;
  /** The bus lines by node index (`busLinesOf`), built at the first use. */
  busLines?: Map<number, import('@arqlet/contracts').OverviewBusLine>;
}

export interface OverviewView {
  centreX: number;
  centreY: number;
  /** CSS pixels per layout unit. */
  scale: number;
}

/** `edgeIds` (from `resolvedEdgeIds`, else the result's own `edgeIds`, #241) lets edges that leave a structured cluster
 * start at their border port, and names an excerpt's edges by their input ids. */
export function overviewModel(overview: OverviewResult, edgeIds?: string[] | null): OverviewModel;
/** The ids of a graph's resolved edges, in input order: the edges of its overview. */
export function resolvedEdgeIds(graph: InputGraph): string[];
/** The id prefix of the stand-ins for clusters outside a structured excerpt. */
export const BORDER_PREFIX: 'border:';
/** The id prefix of the clusters the overview adds for communities. */
export const COMMUNITY_PREFIX: 'community:';
/** A short name: the last part of a path-like id; `≈ <level>.<k>` for a community. */
/** The name of node `i`: its label from the data (`overview.labels`), else `displayName` of its id; the top of a chain
 * names the chain (`A › B`, a repeated name once). */
export function nameOf(model: OverviewModel, i: number): string;
export function displayName(id: string): string;
/** The nodes of node `i`'s chain from its top down (just `i` when it is in none). */
export function chainOf(model: OverviewModel, i: number): number[];
/** RGB in 0..1 for the n-th top-level cluster. */
export function clusterColour(rootOrdinal: number): [number, number, number];
/** Provisional (ADR 0034 section 17): RGB in 0..1 for value number `k` of an answer's `colors.values` (one hue per value). */
export function valueColour(k: number): [number, number, number];
/** The colour of a node that has no value of the `colorBy` partition. */
export const NO_VALUE_COLOUR: [number, number, number];
/** Floats per shape vertex and per line or triangle vertex of `overviewBuffers`. */
export const SHAPE_STRIDE: 11;
export const LINE_STRIDE: 6;

/** A structured cluster: the scene of its layered layout (the engine's `scene` operation on its excerpt). */
export interface StructuredCluster {
  scene: import('@arqlet/contracts').Scene;
}
/** Structured clusters by node index. */
export type Expanded = Map<number, StructuredCluster>;

export interface OverviewBuffers {
  discs: Float32Array;
  edges: Float32Array;
  /** Bus connectors (`busLines`) as triangles, drawn under the discs. */
  buses: Float32Array;
  back: Float32Array;
  routes: Float32Array;
  arrows: Float32Array;
  front: Float32Array;
  /** Vertices per part. */
  count: {discs: number; edges: number; buses: number; back: number; routes: number; arrows: number; front: number};
}

/** The part of a structured cluster's scene its disc shows: the cluster's own box, or the whole scene. */
export function frameOf(model: OverviewModel, i: number, scene: import('@arqlet/contracts').Scene): import('@arqlet/contracts').Rect;
/** A route's part inside a frame and its border port; null when it does not cross the border. */
export function clipToFrame(
  points: [number, number][],
  frame: import('@arqlet/contracts').Rect,
  inward: boolean,
): {port: [number, number]; points: [number, number][]} | null;
/** Where a structured cluster's scene sits in its disc. */
export function placeScene(
  model: OverviewModel,
  i: number,
  scene: import('@arqlet/contracts').Scene,
  margin?: number,
): {scale: number; apply(p: [number, number]): [number, number]; invert(p: [number, number]): [number, number]};
/** For every node, the outermost structured or collapsed cluster it lies in, or -1. */
export function ownersOf(model: OverviewModel, expanded?: Expanded, collapsed?: Set<number>): Int32Array;
/** The outlines a disc can be drawn with (inscribed in its circle). */
export type Outline = 'circle' | 'square' | 'octagon' | 'diamond';
export const OUTLINES: Outline[];
/** Vertex data; clusters of `expanded` drawn structured, of `collapsed` as one disc with their edges bundled per pair;
 * `shapes` gives an outline per node kind (default: circle); `trace` (from `pathOf`) draws a path in amber. Provisional:
 * `tone: 'light'` with `galaxy` gives the ink variant for a light background: the colours are absorptions (1 - colour)
 * for a renderer that subtracts them from the background. */
export function overviewBuffers(
  model: OverviewModel,
  expanded?: Expanded,
  collapsed?: Set<number>,
  selected?: number,
  options?: {shapes?: Record<string, Outline>; trace?: OverviewPath | null; galaxy?: boolean; structured?: 'cluster' | 'scene'; style?: import('./style.js').StyleSheet | import('./style.js').ResolvedStyle | null; tone?: 'dark' | 'light'},
): OverviewBuffers;

/** Provisional: a path or neighbourhood in model indices (`pathOf`). */
export interface OverviewPath {
  /** The indices of its nodes. */
  nodes: Set<number>;
  /** Its edges, as indices into `overview.edges` (through the model's `edgeIds`). */
  edges: Set<number>;
  /** The clusters that hold its nodes. */
  clusters: Set<number>;
  nodeIds: Set<string>;
  edgeIds: Set<string>;
  /** Dim everything else. */
  fade: boolean;
}
/** Provisional: an `overviewTrace` / `overviewNeighbourhood` answer (`GraphTrace`, `GraphNeighbourhood`) as model indices. */
export function pathOf(model: OverviewModel, answer: {nodes: string[]; edges: string[]}, options?: {fade?: boolean}): OverviewPath;
/** Provisional: the decisions that open every cluster holding a node of the path (id → `organic`). */
export function revealPathDecisions(model: OverviewModel, path: OverviewPath): Map<string, Representation>;
/** The view that shows the discs of the nodes `indices` whole (the whole overview without any). */
export function viewOfNodes(model: OverviewModel, indices: Iterable<number>, width: number, height: number, margin?: number): OverviewView;

/** How a container is shown; the engine's type (ADR 0018, addendum). */
export type {Representation} from '@arqlet/contracts';
import type {Representation} from '@arqlet/contracts';
export const REPRESENTATIONS: Representation[];
export interface RepresentationOptions {
  /** The user's decisions by node id; they come first. */
  decisions?: Map<string, Representation>;
  /** Rules of the data by node kind; they come second. */
  rules?: Record<string, Representation>;
  /** The automatic policy of the zoom; default true. */
  auto?: boolean;
  /** The most nodes below a structured cluster; default 300. */
  limit?: number;
  /** Clusters shown structured now (indices), for the hysteresis. */
  current?: Set<number>;
  /** The world point the user zooms at; only the cluster holding it is structured by the zoom. Default: the view's centre. */
  focus?: [number, number] | null;
  collapsePixels?: number;
  structureShare?: number;
  rulePixels?: number;
  /** The level of detail: clusters at `depth` (0: the top level) or deeper and of the `kinds` listed are collapsed, after
   * the user's decisions and the rules, before the zoom. The same value as an import's `levelOfDetail`. Default null. */
  levelOfDetail?: import('@arqlet/contracts').LevelOfDetail | null;
}
/** The representation of every container for a view (ADR 0018, addendum): user, then rules, then zoom. */
export function representationsOf(
  model: OverviewModel,
  view: OverviewView,
  width: number,
  height: number,
  options?: RepresentationOptions,
): {collapsed: Set<number>; structured: Set<number>};
/** The scene node under a world point inside a structured cluster; `node` null on no box; null outside all of them. */
export function pickExpanded(
  model: OverviewModel,
  expanded: Expanded,
  x: number,
  y: number,
): {cluster: number; node: import('@arqlet/contracts').SceneNode | null} | null;
export interface OverviewLabel {
  text: string;
  x: number;
  y: number;
  size: number;
  weight: number;
  kind: string;
  /** Provisional: a galaxy's tag colour (RGB in 0..1). */
  colour?: [number, number, number];
}
/** Texts to write over a view: cluster names and the labels of structured clusters, in CSS pixels; with `names` also the
 * names of nodes large enough on the screen (6 pixels across), with `details` their kind and links. */
export function labelsOf(
  model: OverviewModel,
  expanded: Expanded,
  view: OverviewView,
  width: number,
  height: number,
  options?: {minPixels?: number; limit?: number; collapsed?: Set<number>; lens?: OverviewLens | null; galaxy?: boolean;
    orbit?: {yaw: number; pitch: number; depth: number} | null; names?: boolean; details?: boolean},
): OverviewLabel[];
/** A fisheye lens in CSS pixels of the canvas: centre, radius and the enlargement in its middle (> 1). */
export interface OverviewLens {
  x: number;
  y: number;
  radius: number;
  magnification: number;
}
/** Where the lens shows a screen point, and its enlargement there: `[x, y, factor]` (the point and 1 outside it). */
export function lensAt(lens: OverviewLens | null, x: number, y: number): [number, number, number];
/** The screen point the lens shows at (`x`, `y`): the inverse of `lensAt`. */
export function lensInverse(lens: OverviewLens | null, x: number, y: number): [number, number];
/** The deepest node whose disc holds the world point, or -1; a collapsed cluster is picked as a whole. A bus drawn as a
 * line (`busLines`) is picked by its bar where no disc is, not by its disc. */
export function pickNode(model: OverviewModel, x: number, y: number, collapsed?: Set<number>): number;
/** Provisional (orbit): a world point's depth in [-1.15, 1.15], from a smooth field at the scale of the clusters. */
export function orbitDepth(x: number, y: number, extent: number): number;
/** Provisional (orbit): a world point drawn under the orbit, `[x, y, factor]` relative to the view's centre. */
export function orbitPoint(orbit: {yaw: number; pitch: number; depth: number} | null, view: OverviewView, extent: number, x: number, y: number): [number, number, number];
/** How many edges every node has (either end). */
export function degreesOf(model: OverviewModel): Int32Array;
/** Provisional: the overview's bus lines by the bus node's index. */
export function busLinesOf(model: OverviewModel): Map<number, import('@arqlet/contracts').OverviewBusLine>;
/** The view that shows node `i` (-1: everything) in a viewport of `width` × `height` CSS pixels. */
export function viewOf(model: OverviewModel, i: number, width: number, height: number, margin?: number): OverviewView;
export function subtreeOf(model: OverviewModel, i: number): string[];

/** A graph in Arqlet's input form, as far as a drill-down reads it. */
export interface InputGraph {
  nodes: {id: string; parentId?: string | null; [field: string]: unknown}[];
  edges: {id: string; source: string; target?: string | null; [field: string]: unknown}[];
  [field: string]: unknown;
}

/**
 * The excerpt a structured cluster lays out: the cluster as a top-level container with everything below it, its inner
 * edges, and its leaving edges (id and direction kept) to stand-ins for the clusters outside, so that they cross its box
 * at border ports. With `graph` null, the excerpt from the overview alone (`structuredExcerptOf`). `bundle` is that
 * excerpt's alone: an untyped caller passing `bundle: true` with a graph gets an error, not a silent no-op.
 */
export function structuredExcerpt(
  graph: InputGraph,
  model: OverviewModel,
  id: string,
  options?: {direction?: FlowDirection | null},
): StructuredExcerpt;
export function structuredExcerpt(
  graph: null | undefined,
  model: OverviewModel,
  id: string,
  options?: ExcerptOfOptions,
): StructuredExcerptOf;

export interface StructuredExcerpt {
  graph: InputGraph;
  /** The layout options to import the excerpt with (`isolatedGrid`: unconnected children in a grid, not one row). */
  options: {isolatedGrid: boolean};
  /** The edges that leave the cluster (before any bundling). */
  leaving: number;
  /** The edges inside the cluster. */
  inner: number;
  standIns: number;
}

/** The id prefix of the edges of an excerpt from the overview alone: `edge:` + the edge's index `k` in `overview.edges`. */
export const EXCERPT_EDGE_PREFIX: 'edge:';

export interface ExcerptOfOptions {
  direction?: FlowDirection | null;
  /** One edge per inner node, stand-in, direction and kind, weighted by the edges it stands for. Default false.
   * With `edgeIds` a bundled edge keeps only the first input edge's id (`ExcerptEdge.id`), so an `overviewTrace` or
   * `overviewNeighbourhood` path cannot be mapped onto the other edges of the bundle: do not bundle where paths are mapped. */
  bundle?: boolean;
}

/** A node of an excerpt from the overview alone: only what the answer carries. */
export type ExcerptNode = {
  id: string;
  /** From the answer's `kinds`/`kind` (`node` without them); `community` for a cluster the overview added, `border`
   * for a stand-in. */
  kind: string;
  /** From the answer's `labels` (without them `displayName` of the id); for added clusters and stand-ins `displayName`
   * of the id, as `structuredExcerpt` names them. */
  label: string;
  parentId: string | null;
};

/** An edge of an excerpt from the overview alone. */
export type ExcerptEdge = {
  /** The input id of the overview edge (of the first one, bundled) when the model has edge ids (`edgeIds: true` in the
   * request, #241); else `EXCERPT_EDGE_PREFIX` + its index, which an `overviewTrace` answer cannot be mapped onto. */
  id: string;
  /** From the answer's edge data (`edgeKinds[edgeKind[k]]`); `''` without it. */
  kind: string;
  source: string;
  target: string;
  /** How many edges it stands for, when more than one (`edgeWeight`, summed when bundled). */
  weight?: number;
};

export interface StructuredExcerptOf extends StructuredExcerpt {
  graph: {nodes: ExcerptNode[]; edges: ExcerptEdge[]; defaultDirection?: FlowDirection};
  /** Whether the answer had edge data (`edgeData: true`); without it every edge has the kind `''` and counts once. */
  edgeData: boolean;
  /** Whether the edges are named by their input ids (the model has `edgeIds`); else `EXCERPT_EDGE_PREFIX` + index. */
  edgeIds: boolean;
}

/**
 * Provisional (#209): the excerpt of `structuredExcerpt` from the overview answer alone, without the input graph (the
 * overview computed on a server). The same rule and, where both run, the same graph up to `weight: 1` and `shape`,
 * except: edges are named by their input ids when the model has them, else `EXCERPT_EDGE_PREFIX` + their overview index, their kinds and weights come from the answer's edge data, and nodes
 * carry only `id`, `kind`, `label` and `parentId`.
 */
export function structuredExcerptOf(model: OverviewModel, id: string, options?: ExcerptOfOptions): StructuredExcerptOf;

export type FlowDirection = 'lr' | 'rl' | 'tb' | 'bt';
/** The flow for a structured cluster that faces its neighbours, or null when there is no clear side. */
export function flowDirectionOf(model: OverviewModel, i: number): FlowDirection | null;

/** Provisional (ADR 0025 O4): the scene view's view that shows a structured cluster's scene where the overview's `view` shows it. */
export function sceneViewOf(model: OverviewModel, i: number, scene: import('@arqlet/contracts').Scene, view: OverviewView): {centreX: number; centreY: number; scale: number};
/** Provisional (ADR 0025 O4): the overview's view that shows the cluster's scene where the scene view's `view` shows it. */
export function overviewViewOf(model: OverviewModel, i: number, scene: import('@arqlet/contracts').Scene, view: {centreX: number; centreY: number; scale: number}): OverviewView;
