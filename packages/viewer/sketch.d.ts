/** A point in scene coordinates. */
export interface SketchPoint { x: number; y: number }
/** The two strokes of a sketched line: `line` through the true points, `echo` beside it. */
export interface SketchStrokes { line: SketchPoint[]; echo: SketchPoint[] | null }
/** Provisional (#1000): what a resolved style asks for (`strokeStyle: 'sketch'`). */
export interface SketchLook { roughness: number; hatch: number }

/** Provisional (#1000): the farthest a drawn point is from the true route or outline, for a roughness (3 times it). */
export function sketchBand(roughness?: number): number;
/** The 32-bit seed of an element's strokes: FNV-1a of its id with a salt, mixed with `Math.imul`; the same on every platform. */
export function sketchSeed(id: string, salt?: number): number;
/** The two strokes of an open route: the first keeps both ends, the points between move by at most `roughness` on each axis; the second is offset and jittered again (twice that at most). `echo` is null for fewer than two points. */
export function sketchRoute(points: SketchPoint[], id: string, roughness?: number): SketchStrokes;
/** The points of a polyline element drawing a sketched route: the second stroke, then the first back and forth, so the element ends at the route's end. With `single` only the first stroke (a dashed route). */
export function sketchPoints(points: SketchPoint[], id: string, roughness?: number, single?: boolean): string;
/** The two strokes of a closed outline (points in order, not repeated at the end). */
export function sketchOutline(points: SketchPoint[], id: string, roughness?: number): {line: SketchPoint[]; echo: SketchPoint[]};
/** The corners of a (rounded) rectangle clockwise from the top right; a rounded corner is an arc of 5 points. */
export function rectOutline(rect: {x: number; y: number; width: number; height: number}, radius?: number): SketchPoint[];
/** The 32 points of a circle, from the right, clockwise on screen (a table: no trigonometry). */
export function circleOutline(cx: number, cy: number, radius: number): SketchPoint[];
/** Diagonal hatching inside a rectangle or a disc, 3 inside its outline, as `[x0, y0, x1, y1]` segments. */
export function sketchHatch(shape: {x: number; y: number; width: number; height: number} | {cx: number; cy: number; r: number}, id: string, roughness?: number, spacing?: number): [number, number, number, number][];
/** Path data (`M … L … Z`) for closed outlines. */
export function sketchPath(polygons: SketchPoint[][]): string;
/** Path data for hatch segments. */
export function hatchPath(segments: [number, number, number, number][]): string;
/** `{roughness, hatch}` of a resolved look whose `strokeStyle` is `'sketch'` (hatch: the spacing, 0 for none); else null. */
export function sketchOf(look: {strokeStyle?: string; roughness?: number; hatch?: boolean | number} | null | undefined): SketchLook | null;
/** The two strokes of a node's outline: `'rect'` (`{rect, radius}`), `'circle'` (`{cx, cy, r}`) or `'polygon'` (`{points}`). */
export function sketchShape(kind: 'rect' | 'circle' | 'polygon', geometry: {rect?: {x: number; y: number; width: number; height: number}; radius?: number; cx?: number; cy?: number; r?: number; points?: SketchPoint[]}, id: string, roughness?: number): {line: SketchPoint[]; echo: SketchPoint[]};
