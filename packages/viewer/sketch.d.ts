/** A point in scene coordinates. */
export interface SketchPoint { x: number; y: number; /** Set on points that stay exactly where the true route is. */ exact?: true }
/** The two strokes of a sketched line: `line` through the true points, `echo` beside it. */
export interface SketchStrokes { line: SketchPoint[]; echo: SketchPoint[] | null }
/** Provisional (#1000): what a resolved style asks for (`strokeStyle: 'sketch'`). */
export interface SketchLook { roughness: number; hatch: number }

/** The largest roughness (10): anything above it, and Infinity, is drawn as this; negative values and NaN as 0 (no wobble); a value that is not a number as the default 1. */
export const MAX_ROUGHNESS: 10;
/** How far the chords of a sampled arc are from the true arc at most (0.25 units). */
export const SAMPLING_ERROR: 0.25;
/** Provisional (#1000): the farthest a drawn point, or the middle of a drawn stroke, is from the true route or outline: 3 times the roughness (clamped to 0..10) plus `SAMPLING_ERROR` for arcs plus 0.01 for the two decimals the drawing is written with. */
export function sketchBand(roughness?: number): number;
/** The 32-bit seed of an element's strokes: FNV-1a of its id with a salt, mixed with `Math.imul`; the same on every platform. */
export function sketchSeed(id: string, salt?: number): number;
/** The two strokes of an open route (`roughness` clamped to 0..10). The first keeps both ends and a stub on each end segment exactly (`exact: true`), so an arrowhead points the way the route does; the points between move by at most `roughness` on each axis. The second starts and ends where the route does, and between is offset and jittered again (twice that at most). `echo` is null for fewer than two points. */
export function sketchRoute(points: SketchPoint[], id: string, roughness?: number): SketchStrokes;
/** The points of a polyline element drawing a sketched route: the first stroke, the second back, the first again, so the element starts and ends where the route does, along its true first and last segments (its markers sit there). With `single` only the first stroke (a dashed route). */
export function sketchPoints(points: SketchPoint[], id: string, roughness?: number, single?: boolean): string;
/** The two strokes of a closed outline (points in order, not repeated at the end). */
export function sketchOutline(points: SketchPoint[], id: string, roughness?: number): {line: SketchPoint[]; echo: SketchPoint[]};
/** The corners of a (rounded) rectangle clockwise on screen, starting with the top right corner's arc at the top side; an arc is sampled so that its chords are at most `SAMPLING_ERROR` from the true arc. */
export function rectOutline(rect: {x: number; y: number; width: number; height: number}, radius?: number): SketchPoint[];
/** The points of a circle, from the top, clockwise on screen, sampled like the arcs of `rectOutline` (no trigonometry). */
export function circleOutline(cx: number, cy: number, radius: number): SketchPoint[];
/** Diagonal hatching inside a rectangle or a disc, 3 inside its outline, as `[x0, y0, x1, y1]` segments. */
export function sketchHatch(shape: {x: number; y: number; width: number; height: number} | {cx: number; cy: number; r: number}, id: string, roughness?: number, spacing?: number): [number, number, number, number][];
/** Path data (`M … L … Z`) for closed outlines. */
export function sketchPath(polygons: SketchPoint[][]): string;
/** Path data for hatch segments. */
export function hatchPath(segments: [number, number, number, number][]): string;
/** `{roughness, hatch}` of a resolved look whose `strokeStyle` is `'sketch'` (`roughness` clamped to 0..10, default 1: negative and NaN give 0, Infinity 10; hatch: the spacing, 0 for none); else null. */
export function sketchOf(look: {strokeStyle?: string; roughness?: number; hatch?: boolean | number} | null | undefined): SketchLook | null;
/** The two strokes of a node's outline: `'rect'` (`{rect, radius}`), `'circle'` (`{cx, cy, r}`) or `'polygon'` (`{points}`). */
export function sketchShape(kind: 'rect' | 'circle' | 'polygon', geometry: {rect?: {x: number; y: number; width: number; height: number}; radius?: number; cx?: number; cy?: number; r?: number; points?: SketchPoint[]}, id: string, roughness?: number): {line: SketchPoint[]; echo: SketchPoint[]};
/** The true outline of a node's shape (the points `sketchShape` jitters). */
export function shapeOutline(kind: 'rect' | 'circle' | 'polygon', geometry: {rect?: {x: number; y: number; width: number; height: number}; radius?: number; cx?: number; cy?: number; r?: number; points?: SketchPoint[]}): SketchPoint[];
