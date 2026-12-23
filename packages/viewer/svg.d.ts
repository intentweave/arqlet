import type {PlacedLabel, ResolvedPort, Scene, SceneNode, SceneOpenEnd} from '@arqlet/contracts';
import type {SceneColumnsLike} from './scene-columns.js';

/** Provisional (#338): formatted view content, not part of the engine's portable scene protocol. */
export interface NodePropertyLine { key: string; text: string }
export type PropertyScene = Omit<Scene, 'nodes'> & {nodes: Array<SceneNode & {propertyLines?: NodePropertyLine[]; propertyMode?: 'inside' | 'grow'}>};

export interface RenderSvgOptions {
  /** Provisional: the appearance (style.js): a sheet or a resolved style; default the dark theme's colours. */
  style?: import('./style.js').StyleSheet | import('./style.js').ResolvedStyle;
  /** Provisional (#1065): ids at full strength; every other node, container and route (one whose ends are not both listed) is drawn at the sheet's `dimOpacity` (default 0.25). An empty list dims everything. The sheet's `page.highlight` (a gradient where it has one) is the stroke of the listed nodes and of routes between two of them; with a multicolour sheet (#1071) the group colour and the edge colour, the sheet's widths and glow (a `filter` in `defs`, id `<idPrefix>-glow`). */
  highlight?: Iterable<string>;
  /** Provisional (#1065): a text whose drawn size (font size times `scale`) is below `minSize` is left out (leaf names, rows, glyph names, edge labels); a container's title below `containerMinSize` (default 0.6 times `minSize`). Names stay in the accessible name. */
  labels?: {minSize: number; containerMinSize?: number};
  /** Provisional (#1108): flowing routes: dashes that move along each route from its source to its target, in place of arrowheads (`{speed, dash}`: the base speed in units per second, capped, and the pattern; `true` for the defaults). Routes of a net (`trunks`) are not animated. Under `prefers-reduced-motion` (or `reducedMotion: true`) nothing moves: the dashes stand still and the arrowhead stays. The animation rules are embedded as a `<style>` element; under a strict content security policy, add `FLOW_CSS` (flow.js) to the page's style sheet. */
  flow?: boolean | {speed?: number; dash?: string};
  /** Provisional (#1108): overrides the `prefers-reduced-motion` media query for `flow`. */
  reducedMotion?: boolean;
  /** Compare with the previous drawing and keep unchanged elements (needs a real DOM). Default `false`. */
  keyed?: boolean;
  /** Document used to create elements; default `host.ownerDocument`. */
  document?: Document;
  /**
   * Provisional (#713): the width in scene units of `text` at `fontSize`, for cutting a leaf's label to its box (with an ellipsis; the
   * full label is in a `<title>`). Default: 7 units per character, so a default box of 180 fits 23 characters.
   */
  labelWidth?: (text: string, fontSize: number) => number;
  /** Scale of the drawn size against scene units. Default 1. */
  scale?: number;
  selected?: string | null;
  selectedRoute?: string | null;
  /** Ids of pinned nodes. */
  pinned?: Set<string>;
  /** Per node id, the axes whose size the user set. */
  sized?: Map<string, string[]>;
  onSelect?: (nodeId: string, event: Event) => void;
  onSelectRoute?: (routeId: string) => void;
  /** Collapse or expand; the click or key event is passed along (for example Shift on a `+N more` box). */
  onToggle?: (nodeId: string, event?: Event) => void;
  /**
   * Provisional (#1150): a press on the fold marker of a compartment of a node's rows (`row.compartment`). `folded` is the state
   * drawn; the host asks the engine to flip it (`measure` with `foldCompartments`). Without it the markers are drawn and take
   * no pointer events.
   */
  onCompartment?: (nodeId: string, compartment: string, folded: boolean, event: Event) => void;
  /**
   * Provisional (#448): a press on an open end of a scope session (`scene.openEnds`); without it open ends take no pointer
   * events. A host expands the scope there (`session.expandScope`).
   */
  onOpenEnd?: (end: SceneOpenEnd, event: Event) => void;
  /** Provisional (#984): what the pointer is over, `{nodeId}` or `{edgeId}` (a route's wide hit line), or `null` when it leaves. Not called for a container's frame. */
  onHover?: (target: {nodeId: string} | {edgeId: string} | null) => void;
  onPin?: (nodeId: string, pin: boolean) => void;
  onReset?: (nodeId: string, axis: string) => void;
  onNodeDragStart?: (node: SceneNode, event: PointerEvent, detail?: {fromPin: boolean}) => void;
  onResize?: (node: SceneNode, event: PointerEvent) => void;
  onPortDragStart?: (port: ResolvedPort, event: PointerEvent) => void;
  onLabelDragStart?: (label: PlacedLabel, event: PointerEvent) => void;
  /**
   * Provisional (path cut-out): marks a trace (from the engine's `trace` operation, `visible`): its nodes and routes in
   * amber, the other routes fainter; with `fade`, each node the fainter the farther it is from the path (`distance`).
   */
  trace?: {
    nodes?: Iterable<string>;
    routes?: Iterable<string>;
    distance?: Record<string, number> | Map<string, number>;
    fade?: boolean;
  } | null;
}

/**
 * Paints a scene into an `<svg>` element. Pure rendering: it never computes layout or changes the scene; interaction is
 * reported through the callbacks.
 */
/** Paints a scene, or the columns of one (`SceneColumnsLike`, ADR 0019 step 4: provisional), which are turned into the scene they stand for first. */
export function renderSvg(host: SVGSVGElement, scene: Scene | PropertyScene | SceneColumnsLike, options?: RenderSvgOptions): void;
