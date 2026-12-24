/** Provisional (ADR 0061, #1154): notation profiles as data. No dependency. */
export const PROFILE_VERSION: 1;
export interface TextSize { width: number; height: number }
export interface LabelPart { field: string; before?: string; after?: string }
export interface NodeKindSpec {
  /** Shape fields written to nodes of this kind that have none. */
  shape?: 'rect' | 'circle' | 'polygon' | 'triangle';
  points?: [number, number][];
  /** Fixed size `[width, height]` of a node of this kind (a pseudostate). */
  size?: [number, number];
  /** A bar across the flow: width and height swap when the direction is `tb`. */
  bar?: boolean;
  /** Put the node in the first or last layer (`layerHints`). */
  layer?: 'first' | 'last';
  /** The kind is a lane container (`swimlanes`). */
  lane?: boolean;
  /** A leaf of this kind is sized from its label; with compartments, rows (title first). */
  text?: { minWidth?: number; minHeight?: number; pad?: number; compartments?: { id: string; prefix?: string; /** The row carries `compartment: id`, so `measure` `foldCompartments` can fold it (#1150, provisional). */ foldable?: boolean }[] };
}
export interface Profile {
  /** The format version (an integer; a reader refuses a higher one). */
  profile: number;
  name: string;
  title?: string;
  /** Keys of the host's model that hold node texts and edge texts by id (default `states`, `transitions`). */
  model?: { nodes?: string; edges?: string };
  nodeKinds?: Record<string, NodeKindSpec>;
  edgeKinds?: Record<string, { label?: LabelPart[] }>;
  /** `options` are plain engine options, merged over the derived ones. */
  layout?: { options?: Record<string, unknown> };
  /** A style sheet for `createStyle` of `@arqlet/viewer/style.js`. */
  style?: Record<string, unknown>;
}
export type ProfileOverrides = { [K in keyof Profile]?: Profile[K] extends object ? Partial<Profile[K]> | Record<string, unknown> : Profile[K] } & Record<string, unknown>;
export const PROFILES: Readonly<{ 'state-machine': Readonly<Profile> } & Record<string, Readonly<Profile>>>;
export class ProfileError extends Error {}
/** Checks a profile; returns it. Throws a `ProfileError` with the path of the first fault. */
export function validateProfile(profile: unknown): Profile;
/** `over` merged into `base`, objects key by key, anything else replaced; no argument changes. */
export function mergeDeep<T>(base: T, over: unknown): T;
export interface GraphLike { defaultDirection?: string; nodes: { id: string; kind: string; label: string; parentId?: string | null; [k: string]: unknown }[]; edges: { id: string; kind?: string; [k: string]: unknown }[]; [k: string]: unknown }
export interface ApplyOptions {
  overrides?: ProfileOverrides;
  /** Texts by id: `model[profile.model.nodes][nodeId][compartmentId]` and `model[profile.model.edges][edgeId][field]`. */
  model?: Record<string, Record<string, Record<string, string>>>;
  measure?: (text: string) => TextSize;
  direction?: string;
  limit?: number;
}
/** The import request for `dispatch` and the style sheet of a profile for a graph; overrides win. The graph is not changed. */
export function applyProfile(graph: GraphLike, profile: Profile, options?: ApplyOptions): {
  request: { op: 'import'; graph: GraphLike; limit: number; options: Record<string, unknown> };
  style: Record<string, unknown>;
  profile: Profile;
};
