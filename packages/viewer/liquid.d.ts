/** Provisional (#1097). A circle: centre and radius, in the overview's coordinates. */
export interface Disc {x: number; y: number; r: number}
export interface Point {x: number; y: number}

/** Distance between the circles, relative to the smaller radius, up to which a bridge is made. */
export const BRIDGE_REACH: number;
/** The neck's half width never exceeds this share of the smaller radius. */
export const NECK_CAP: number;
/** Share of the smaller radius per square root of the connection count. */
export const NECK_BASE: number;

/** Half width of the neck for `count` connections (square-root scale, capped, 0 for none). */
export function neckHalfWidth(count: number, rMin: number): number;

export interface Bridge {
  /** SVG path data, closed: two circle arcs and two cubic curves, tangent to both circles. */
  path: string;
  /** Half width of the shape at the middle of the curves. */
  neck: number;
  /** The two cubic curves `[P0, C1, C2, P3]`: first from disc `a` to disc `b` on the left of the axis, then from `b` back to `a`. */
  curves: [[Point, Point, Point, Point], [Point, Point, Point, Point]];
}

/** The bridge between two discs for `count` connections; `null` for no connection, overlapping or nested discs, or discs beyond `BRIDGE_REACH`. Touching discs are bridged. */
export function bridge(a: Disc, b: Disc, count: number): Bridge | null;
/** `n + 1` points along a cubic curve. */
export function sampleCurve(curve: [Point, Point, Point, Point], n: number): Point[];
/** Whether a disc of `others` (not `a`, `b`, a disc holding one of them or held by one) touches the bridge. */
export function bridgeBlocked(shape: Bridge, a: Disc, b: Disc, others: Disc[], margin?: number): boolean;

export interface LiquidEntry {
  /** Disc indices, `a < b`. */
  a: number;
  b: number;
  /** The pair's edges, summed by weight. */
  count: number;
  /** An edge goes from `a` to `b`. */
  forward: boolean;
  /** An edge goes from `b` to `a`. */
  backward: boolean;
  /** `bridge`: near and not blocked, drawn as a bridge. `faint`: every other connected pair, drawn as a thin faint line (no thick bands). */
  kind: 'bridge' | 'faint';
  bridge?: Bridge;
  /** For `faint`: the engine's route as flat x y pairs, from `a` to `b`; without it the line is straight. */
  route?: number[];
}

/** The drawing plan of an overview answer: one entry per connected pair, in order of first appearance (`edges`, `edgeWeight`, `routes.edges` of the answer). */
export function liquidPlan(overview: {
  x: ArrayLike<number>; y: ArrayLike<number>; r: ArrayLike<number>; edges: ArrayLike<number>; edgeWeight?: ArrayLike<number>;
  routes?: {edges?: {starts: ArrayLike<number>; points: ArrayLike<number>}};
}, options?: {margin?: number}): LiquidEntry[];
