/** Provisional (ADR 0061, #1154): the notation profile format, its validator and `applyProfile`. No dependency. */
export const PROFILE_VERSION: 1;
export interface TextSize { width: number; height: number }
export interface LabelPart { field: string; before?: string; after?: string }
export type Shape = 'rect' | 'circle' | 'polygon' | 'triangle';
export type ArrowHead = 'triangle' | 'hollowTriangle' | 'open' | 'diamond' | 'filledDiamond' | 'circle' | 'none';
export type Direction = 'lr' | 'rl' | 'tb' | 'bt' | 'auto';

export interface CompartmentSpec {
  /** The key of the compartment's text in the model, and the row's id. */
  id: string;
  prefix?: string;
  /** The row carries `compartment: id`, so `measure` `foldCompartments` can fold it (#1150). */
  foldable?: boolean;
  /** Starts folded (`foldedCompartments`); only with `foldable`. */
  folded?: boolean;
}
/** Icons are not supported by the viewer or the engine; the validator refuses them. */
export interface NodeKindSpec {
  /** Shape fields written to nodes of this kind that have none. */
  shape?: Shape;
  /** With the shape `polygon` only. */
  points?: [number, number][];
  /** Fixed size `[width, height]` of a node of this kind (a pseudostate); not with `text`. */
  size?: [number, number];
  /** With `size`: width and height swap when the direction is `tb`. */
  bar?: boolean;
  /** Put the node in the first or last layer (`layerHints`). */
  layer?: 'first' | 'last';
  /** The kind is a lane container (`swimlanes`). */
  lane?: boolean;
  /** A leaf of this kind is sized from its label; with compartments, rows (title first). */
  text?: { minWidth?: number; minHeight?: number; pad?: number; compartments?: CompartmentSpec[] };
}
export interface EdgeKindSpec {
  /** The head at the target (`arrowHead`) and the one at the source (`arrowStart`). */
  head?: ArrowHead;
  tail?: ArrowHead;
  /** `solid`, `dashed`, `dotted` or a `stroke-dasharray`. */
  line?: 'solid' | 'dashed' | 'dotted' | (string & {});
  /** Every edge sets the main direction of the layout; `false` is not supported and refused. */
  setsDirection?: true;
  /** The parts of the label at the middle (`edgeLabels`) and at the ends (`edgeEndLabels`), from the model's texts of the edge. */
  label?: LabelPart[];
  endLabels?: { source?: LabelPart[]; target?: LabelPart[] };
}
/** A lens of the operation `lens` (ADR 0055): send it as `{op: 'lens', graph, lens}`. */
export interface LensSpec {
  grouping?: ({ by: 'kind' } | { by: 'query'; query: string } | { by: { relation: string; container?: 'source' | 'target' } })[];
  filter?: { nodeKinds?: string[]; edgeKinds?: string[]; nodes?: string[] };
  render: { strategy: 'layered' | 'pack' | 'overview' | 'organic'; as?: 'containers' | 'lanes' | 'bus' | 'scene'; busStyle?: 'bar' | 'trunk' | 'lines'; trunks?: 'off' | 'sourcePort'; members?: 'once' | 'perGroup' };
  subgraph?: { seeds: Record<string, unknown>; expand?: Record<string, unknown> };
}
/** A level of abstraction: the containers that start collapsed. */
export interface DrillDownLevel { id: string; levelOfDetail: { depth?: number; kinds?: string[]; nodes?: number; edges?: number } }
/** A style sheet for `createStyle` of `@arqlet/viewer/style.js`; unknown tokens and properties are refused. */
export interface ProfileStyle {
  theme?: Record<string, string>;
  rules?: { selector: string; style: Record<string, string | number | boolean> }[];
  palette?: string[];
  lineDrawing?: boolean;
  dimOpacity?: number;
  page?: Record<string, unknown>;
  font?: string;
}
export interface Profile {
  /** The format version (an integer; a reader refuses a higher one). */
  profile: number;
  name: string;
  title?: string;
  /** Keys of the host's model that hold node texts and edge texts by id (default `states`, `transitions`). */
  model?: { nodes?: string; edges?: string };
  nodeKinds?: Record<string, NodeKindSpec>;
  edgeKinds?: Record<string, EdgeKindSpec>;
  /** `direction` applies to a graph without one. `options` are engine options (`LAYOUT_OPTIONS` and a few objects), merged over the derived ones. */
  layout?: { direction?: Direction; options?: Record<string, unknown> };
  lenses?: Record<string, LensSpec>;
  drillDown?: DrillDownLevel[];
  style?: ProfileStyle;
}
/** A partial profile: what the host gives wins, per key and deeply; arrays are replaced. */
export type ProfileOverrides = DeepPartial<Profile>;
export type DeepPartial<T> = T extends readonly unknown[] ? T : T extends object ? { [K in keyof T]?: DeepPartial<T[K]> } : T;
export interface ProfileFault { path: string; message: string }
export class ProfileError extends Error {
  constructor(faults: ProfileFault[]);
  /** Every fault found. */
  readonly faults: ProfileFault[];
}
/** The engine options with a scalar value a profile may set. */
export const LAYOUT_OPTIONS: Readonly<Record<string, 'boolean' | 'number' | readonly (string | boolean)[]>>;
/** Checks a profile; returns it. Throws a `ProfileError` with every fault and its path. */
export function validateProfile(profile: unknown): Profile;
/** `over` merged into `base`, objects key by key, anything else replaced; no argument changes. */
export function mergeDeep<T>(base: T, over: unknown): T;
export interface GraphLike { defaultDirection?: string; nodes: { id: string; kind: string; label: string; parentId?: string | null; [k: string]: unknown }[]; edges: { id: string; kind?: string; [k: string]: unknown }[]; [k: string]: unknown }
export interface ApplyOptions {
  overrides?: ProfileOverrides;
  /** Texts by id: `model[profile.model.nodes][nodeId][compartmentId]` and `model[profile.model.edges][edgeId][field]`. */
  model?: Record<string, Record<string, Record<string, string | string[]>>>;
  measure?: (text: string) => TextSize;
  /** The host's direction; it wins over the graph's and the profile's. */
  direction?: Direction;
  /** The `id` of a level of `drillDown`. */
  level?: string;
  limit?: number;
}
/** The import request for `dispatch`, the style sheet and the lenses of a profile for a graph; overrides win. The graph is not changed. */
export function applyProfile(graph: GraphLike, profile: Profile, options?: ApplyOptions): {
  request: { op: 'import'; graph: GraphLike; limit: number; options: Record<string, unknown> };
  style: ProfileStyle;
  lenses: Record<string, LensSpec>;
  profile: Profile;
};
