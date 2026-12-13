/** The scroll offset that keeps the world point under `anchor` fixed when the scale changes. */
export function zoomAnchor(scroll: number, anchor: number, oldScale: number, newScale: number): number;
export interface NavigationOptions {
  /** `'modifier'`: zoom only on a wheel with ctrl or meta (a touchpad pinch); a plain wheel scrolls the viewport. Default `'always'`. */
  wheel?: 'always' | 'modifier';
  /** The smallest and the largest scale. Default `[0.02, 4]`. */
  limits?: [number, number];
  /** `+`, `-`, `0` zoom and the arrow keys pan while the focus is in the viewport. */
  keys?: boolean;
  /** Safari's `gesturestart` and `gesturechange` pinch. */
  gestures?: boolean;
  /** True for a press that must not start a pan (for example one on a focusable box). */
  skip?: (target: EventTarget | null) => boolean;
}
/** Wheel zoom at the pointer and drag panning for a scrolling viewport element. */
export function bindNavigation(viewport: HTMLElement, getScale: () => number, setScale: (scale: number) => void, options?: NavigationOptions): void;
