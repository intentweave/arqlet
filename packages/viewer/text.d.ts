import type {Scene} from '@arqlet/contracts';

/** Provisional (#985). Options of `sceneToText`. */
export interface SceneToTextOptions {
  /** Draw with `+ - | > < ^ v` (and `=`, `#` for bus bars, `~` for a cut label) instead of box-drawing characters. Default false. */
  ascii?: boolean;
  /** Rounded corners (`╭╮╰╯`) on boxes and route bends; ignored with `ascii`. Default false. */
  rounded?: boolean;
  /** World units per column. Default: 8, or the scene's track spacing (the smallest gap of parallel route lines, at least 4) where that is smaller, doubled until the drawing is at most 400 columns wide. */
  scale?: number;
  /** Row height over column width in world units (a character is about twice as tall as wide; 1.5 gives a box of 40 units four rows, so two ports on one side keep apart and off the frame). Default 1.5. */
  aspect?: number;
}

/**
 * Provisional (#985): a scene as text on a character grid, one string with a trailing newline. Boxes are frames with their label
 * (cut with `…`), containers frames with their title in the top border, routes lines that cross as `┼`, with an arrowhead
 * (`▶◀▲▼`) in the free cell before the target (a route that also stands for edges the other way has one at the start too), bus
 * bars `═` (flat) or `║` with their taps. No route character is drawn inside a box. Edge labels, ports, hulls, hub references
 * and open ends are not drawn. The same scene and options give the same string. Throws for a scene of another schema version.
 */
export function sceneToText(scene: Scene, options?: SceneToTextOptions): string;
