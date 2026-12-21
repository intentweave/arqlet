import type {Scene} from '@arqlet/contracts';
import type {RenderSvgOptions, PropertyScene} from './svg.js';
import type {SceneColumnsLike} from './scene-columns.js';

/**
 * Provisional (#295). Options of `sceneToSvg`: those of `renderSvg` that shape a drawing (`style`, `labelWidth`, `scale`,
 * `selected`, `selectedRoute`, `pinned`, `sized`). Callbacks (`on...`), `keyed`, `document` and `trace` are ignored: a file has no pointer.
 */
export interface SceneToSvgOptions extends Omit<RenderSvgOptions, 'keyed' | 'document' | 'trace'> {
  /** A `<title>` (the accessible name) and `role="img"`. Without it neither is written. */
  title?: string;
  /** A fill colour for a rectangle behind the drawing, over the whole view box; none by default (transparent). Provisional (#1065): `true` draws the `style`'s `page.surface` (a top-to-bottom gradient where it has a `surfaceGradient`); throws without page tokens. */
  background?: string | true;
  /** The id of the arrowhead marker (others are `<prefix>-1`, ...); default `lw-arrow`. Give each file of one HTML page its own. */
  idPrefix?: string;
}

/**
 * Provisional (#295): a scene (or the columns of one) as a standalone SVG document: `xmlns`, `viewBox`, `width` and `height`
 * (scaled by `scale`), the arrowhead markers in `<defs>`, all styles as attributes. The drawing is `renderSvg`'s, painted into
 * a minimal element tree; no DOM is needed, so it runs in Node, a worker or the browser. The same input gives the same string.
 * Throws for a scene of another schema version, as `renderSvg` does.
 */
export function sceneToSvg(scene: Scene | PropertyScene | SceneColumnsLike, options?: SceneToSvgOptions): string;
