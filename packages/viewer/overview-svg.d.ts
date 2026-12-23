import type {OverviewModel, OverviewResult, Expanded, Outline, OverviewPath} from './overview.js';
import type {StyleSheet, ResolvedStyle} from './style.js';

/** Provisional (#295). Options of `overviewToSvg`; `expanded`, `collapsed`, `selected`, `shapes`, `trace`, `style` and `structured` are those of `overviewBuffers`. */
export interface OverviewToSvgOptions {
  expanded?: Expanded;
  collapsed?: Set<number>;
  selected?: number;
  shapes?: Record<string, Outline>;
  trace?: OverviewPath | null;
  style?: StyleSheet | ResolvedStyle | null;
  structured?: 'cluster' | 'scene';
  /** Edge ids for a result given without a model (see `overviewModel`). */
  edgeIds?: string[] | null;
  /** The texts of `labelsOf` (cluster names), default true. */
  labels?: boolean;
  /** A `<title>` and `role="img"`. */
  title?: string;
  /** A fill colour for a rectangle behind the drawing. */
  background?: string;
  /** The nominal screen size in pixels the texts are chosen for (`labelsOf`) and the file's width and height; default 1000. */
  size?: number;
}

/**
 * Provisional (#295): the overview (a result or its model) as a standalone SVG document, no DOM: the discs, structured
 * clusters, edges, bundles and bus lines `overviewBuffers` draws, in layout units, the whole overview in the view box. The galaxy style
 * and the light-ink tone (GPU blends) are not drawn. The same input gives the same string.
 */
export function overviewToSvg(overview: OverviewResult | OverviewModel, options?: OverviewToSvgOptions): string;
