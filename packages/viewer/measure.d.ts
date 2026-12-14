/** The size of a label's text as the engine takes it (`edgeLabels`, `portLabels`, `nodeText`). Provisional (#772). */
export interface LabelSize { text: string; width: number; height: number; anchor?: true }

export interface Measurer {
  /** How the width is measured: a 2D canvas, an SVG text element's `getBBox`, or the deterministic width table. */
  kind: 'canvas' | 'svg' | 'table';
  /** The width of one line of `text` at `fontSize`, in scene units. */
  width(text: string, fontSize: number): number;
}

/** The height of one line of label text; the viewer draws the lines of a label this far apart. */
export const LINE_HEIGHT: number;
/** The room between a label's box and its text (left, and above and below). */
export const LABEL_PAD_X: number;
export const LABEL_PAD_Y: number;

/**
 * A measurer: canvas text metrics in a browser, else SVG `getBBox`, else a deterministic width table (Node, workers without a
 * canvas). `kind` forces one; `document` defaults to `globalThis.document`; `font` is the CSS font family.
 */
export function createMeasurer(options?: {font?: string; kind?: 'canvas' | 'svg' | 'table'; document?: Document}): Measurer;

/** The size of a text of one or more lines (`\n` between them). `anchor: true` asks for an anchor (edge labels). */
export function measureText(text: string, measurer: Measurer, options?: {fontSize?: number; anchor?: boolean}): LabelSize;

/** A host's texts to the options the engine takes: `edgeLabels` (with anchors), `portLabels` and `nodeText`; empty parts are left out. */
export function measureLabels(
  texts?: {edges?: Record<string, string>; ports?: Record<string, string>; nodes?: Record<string, string>},
  measurer?: Measurer,
  options?: {fontSize?: number},
): {edgeLabels?: Record<string, LabelSize>; portLabels?: Record<string, LabelSize>; nodeText?: Record<string, LabelSize>};
