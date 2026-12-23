/** Provisional: the named colours of the appearance, for every part a renderer draws and for the states. */
export interface StyleTheme {
  frameFill: string; frameStroke: string; title: string;
  leafFill: string; leafStroke: string; text: string; row: string;
  selectedFill: string; selectedStroke: string; invalid: string;
  route: string; activeRoute: string; arrow: string;
  bus: string; busText: string; hubFill: string; hubStroke: string;
  portSource: string; portTarget: string; crossing: string; labelFill: string; labelText: string;
  junctionFill: string; junctionStroke: string;
  pin: string; control: string; controlIcon: string; hover: string; trace: string;
}
/** What a rule sets on a node: colours may be CSS colours, a token (`$route`) or `auto` (categorical by kind). */
/** `radius`: the corner radius, a number or `'pill'` (half the shorter side). */
export interface NodeStyle { fill?: string; stroke?: string; strokeWidth?: number; text?: string; dash?: string; radius?: number | 'pill'; /** `'dot'`: a station dot of `glyphSize` (default 7) instead of the box, the name outside. Provisional `'tick'`: a stub of `glyphSize` (default 9) and `strokeWidth` (default 4) in `stroke`, across the station's line (`orientGlyphs`), the name beyond its tip. Provisional `'pill'`: a pill `glyphSize` thick (default 11) and 2.4 times as long, `fill` with a `strokeWidth` border (default 3), across the station's lines, the name beyond its end. */ glyph?: 'dot' | 'tick' | 'pill'; glyphSize?: number;
  /** Provisional (#1007): on a circle node, a second disc in `stroke`, this many units inside the outline (and its border): a final state, the ringed disc. */ ring?: number;
  /** Provisional (#1000): `'sketch'` draws the outline twice, a little differently, with a jitter seeded from the node's id (sketch.js; boxes, discs, triangles and polygons; not glyphs). */ strokeStyle?: 'sketch' | 'plain';
  /** Provisional: the size of the jitter in units, 0 to 10 (default 1; larger values and Infinity are 10, negative values and NaN 0, no wobble); a drawn point is at most `sketchBand(roughness)` (3 times that plus 0.26) from the true outline. */ roughness?: number;
  /** Provisional: hatching inside a sketched box or disc: `true` (strokes 7 apart) or the spacing. */ hatch?: boolean | number }
/** What a rule sets on an edge (route). `width` and `opacity` replace the weight-based defaults; `arrow: 'none'` draws no arrowhead. */
/** Provisional (#1152): the shape of a route's end. `triangle` is filled (the default), `hollowTriangle` and `diamond` are outlines (the route ends at their base), `open` is two strokes, `filledDiamond` and `circle` are filled, `none` draws no head. */
export type ArrowShape = 'triangle' | 'hollowTriangle' | 'open' | 'diamond' | 'filledDiamond' | 'circle' | 'none';
/** Provisional (#1152): a line style by name (`solid`, `dashed` 6 4, `dotted` 1.5 3.5), or a `stroke-dasharray` as a string. */
export type DashStyle = 'solid' | 'dashed' | 'dotted' | (string & {});
export interface EdgeStyle { stroke?: string; /** The colour of the heads; `'none'` draws no head at either end. */ arrow?: string; /** Provisional (#1152): the shape at the target (the route's last point). Default `'triangle'`. */ arrowHead?: ArrowShape; /** Provisional (#1152): the shape at the source (the first point); default none (the head's shape where a collapsed route also runs back). */ arrowStart?: ArrowShape; width?: number; /** Provisional (#1003): `'weight'` sets `width` from the route's weight (and `backWeight`) on a logarithmic scale, 1.6 for one to at most 9, unless `width` is set. */ widthBy?: 'weight'; /** Provisional: `'none'` leaves out the count the viewer writes at the middle of a route of weight above 1, for a host that gives the engine `edgeLabels` for it. */ count?: 'none'; opacity?: number; dash?: DashStyle;
  /** Provisional (#1000): `'sketch'` draws the route twice (once when dashed), its ends and arrowhead where the route's are. */ strokeStyle?: 'sketch' | 'plain';
  /** Provisional: the size of the jitter in units, 0 to 10 (default 1; larger values and Infinity are 10, negative values and NaN 0, no wobble); a drawn point stays within `sketchBand(roughness)` of the route. */ roughness?: number }
/**
 * A rule: a selector over an element's data and its properties. Selectors: `node`, `container`, `leaf`, `edge` or `*`,
 * then any of `[key=value]` (for example `[kind=module]`, `[shape=circle]`), `[key]` (the field is set) and `#id`.
 * Later rules win. With `bind(scene)` the fields `bus` (edges and nodes on one bus), `buses` and `interchange` (nodes on
 * several buses) come from the scene's explicit buses. Colours: CSS, `$token`, `auto` (by kind) or `auto(field)`.
 */
export interface StyleRule { selector: string; style: NodeStyle & EdgeStyle }
/** A style sheet: tokens over the default theme, rules, and the colours of `auto`. All parts optional. */
export interface StyleSheet { theme?: Partial<StyleTheme>; rules?: StyleRule[]; palette?: string[];
  /** Provisional (#1065): no fills (leaves and containers), hairlines that keep one pixel at any scale (`vector-effect: non-scaling-stroke`); arrowheads stay filled. In `renderSvg` and `sceneToSvg`; the GPU layers do not read it. */ lineDrawing?: boolean;
  /** Provisional (#1065): the opacity of dimmed elements: those outside `highlight` and, when set, `faded` nodes (the default of a highlight without it is 0.25; without it `faded` does not dim in `renderSvg`). */ dimOpacity?: number;
  /** Provisional (#1065): the page tokens of a theme sheet (`themeSheet`): the highlight colour and gradient `renderSvg` uses, the surface `sceneToSvg` draws as background. */ page?: PageTokens;
  /** Provisional (#1000): a CSS font-family hint for every text (for example a handwriting font with the host's font after it, `"'Caveat', system-ui, sans-serif"`). Without it the host's font. No font is shipped. */ font?: string }
/** Provisional (#1065): colours are `#rgb`, `#rrggbb` or `rgb()` in the input and `#rrggbb` in a sheet's `page`. */
export interface GradientTokens { from: string; to: string }
/** Provisional (#1065): what a page has: `surface`, `ink`, `accent` (a shade in a monochrome sheet), `highlight` (stroke of highlighted nodes and routes), `hair` (frame strokes, default a shade), `invalid` (default the accent), `gradient` (the highlight's, across the scene), `surfaceGradient` (the background of a file, top to bottom). Multicolour (#1071, provisional): `groups` (each container takes the next colour and its leaves follow it, in order of appearance; frames and highlighted nodes are drawn in it, ports in the ink), `edge` (highlighted routes and arrowheads), `strokes` (widths of frames, highlighted nodes, highlighted routes; unset: as before), `glow` (a soft glow filter on highlighted nodes and routes), `labelWeight` (font weight of labels). */
export interface PageTokens { surface: string; ink: string; accent: string; highlight: string; hair?: string; invalid?: string; gradient?: GradientTokens; surfaceGradient?: GradientTokens;
  groups?: string[]; edge?: string; strokes?: {frame?: number; node?: number; route?: number}; glow?: boolean; labelWeight?: number }
/** A resolved style (from `createStyle`). */
export interface ResolvedStyle {
  readonly resolved: true;
  readonly lineDrawing: boolean;
  readonly dimOpacity: number | undefined;
  readonly page: PageTokens | undefined;
  readonly theme: StyleTheme;
  /** No rules and the default theme. */
  readonly isDefault: boolean;
  /** The sheet's font-family hint. */
  readonly font?: string;
  node(node: {id: string; kind?: string; shape?: string; container?: boolean; [key: string]: unknown}): NodeStyle;
  edge(route: {id: string; kind?: string; [key: string]: unknown}): EdgeStyle;
  /** `node` and `edge` for the elements of `scene`, with the fields it derives (bus, buses, interchange). */
  bind(scene: {buses?: string[][]; routes?: {id: string; source: string; target: string}[]}): {node: ResolvedStyle['node']; edge: ResolvedStyle['edge']};
}

export const DEFAULT_THEME: Readonly<StyleTheme>;
export const PALETTE: readonly string[];
/** The categorical colour of a kind (stable for a kind across views). */
export function autoColour(kind: string | null | undefined, palette?: readonly string[]): string;
/** Provisional: resolves a sheet (a resolved style is returned as it is). */
export function createStyle(sheet?: StyleSheet | ResolvedStyle | null): ResolvedStyle;
/** The theme tokens set as CSS custom properties (`--arqlet-leaf-fill`, …) on or above `element`. */
export function themeFromCss(element: Element, view?: Window): Partial<StyleTheme>;
/** Built-in sheets: `default`, `byKind` (routes and leaf outlines by kind), `metro` (buses as metro lines, stations,
 * interchanges; light), `light` (needs a light background), `sketch` (provisional, #1000: hand-drawn strokes, deterministic per
 * element; light), `callGraph` (provisional, #1003: functions as pills, width by call count, back edges dashed), `ruleDependencies` (provisional, #1008: rules, business objects with fields, `reads` and `writes` edges; see `findingsOverlay`), `causeEffect` (provisional, #1006: causes, gates, effects, `flow`, `negated` and `constraint` edges; see cause-effect.js), `stateMachine` (provisional, #1007: states, regions, pseudostates, transitions, back edges dashed; see state-machine.js). */
export const STYLE_PRESETS: Readonly<Record<'default' | 'byKind' | 'metro' | 'light' | 'sketch' | 'callGraph' | 'ruleDependencies' | 'causeEffect' | 'stateMachine', StyleSheet>>;

/** Provisional (#771): the outline of a `triangle` (by `apex`, default `right`) or `polygon` node (`points` in unit space over the
 * box) as absolute points; `null` for any other node. */
export function outlineOf(node: {shape?: string; apex?: 'right' | 'left' | 'up' | 'down'; points?: [number, number][]; bounds?: {x: number; y: number; width: number; height: number}}, bounds?: {x: number; y: number; width: number; height: number}): {x: number; y: number}[] | null;

/** Provisional: a glyph's geometry. A dot: middle, radius and where its name goes. A tick: from the middle along the unit
 * normal (`nx`, `ny`) to (`x2`, `y2`), `width` wide. A pill: `length` along the normal and `thickness` across, centred,
 * a border `width` wide, its end at (`x2`, `y2`). A tick's or pill's name at (`labelX`, `labelY`) with canvas `align`
 * and `baseline`. */
export interface Glyph { kind: 'dot' | 'tick' | 'pill'; cx: number; cy: number; r: number; labelX: number; labelY: number;
  length?: number; thickness?: number; width?: number; nx?: number; ny?: number; x2?: number; y2?: number; align?: 'left' | 'right' | 'center'; baseline?: 'middle' | 'top' | 'bottom' }
/** Provisional: a node's glyph (`glyph: 'dot'`, `'tick'` or `'pill'`); null for a box. Ticks and pills point up until
 * `orientGlyphs`. */
export function glyphOf(look: NodeStyle | null | undefined, bounds: {x: number; y: number; width: number; height: number}): Glyph | null;
/** Provisional: turns every tick and pill in `glyphs` (node id → glyph) across the lines of its routes (those of an
 * explicit bus first; with more than two, their main axis), to the side where fewer lines leave (on a tie, right of the
 * line, or up when it runs across); in place, returns `glyphs`. */
export function orientGlyphs(glyphs: Map<string, Glyph>, scene: {routes?: {id: string; source: string; target: string; points: {x: number; y: number}[]}[]; buses?: string[][]}): Map<string, Glyph>;
/** The points a route is drawn with when an end is a glyph (to the dot's middle). */
export function routeToGlyphs(points: {x: number; y: number}[], sourceGlyph: {cx: number; cy: number} | null | undefined, targetGlyph: {cx: number; cy: number} | null | undefined): {x: number; y: number}[];

/** Provisional (#1065): the WCAG contrast ratio of two colours (1 to 21); text needs at least 4.5. */
export function contrastRatio(a: string, b: string): number;
/** Provisional (#1065): a sheet from page tokens: every theme token set (surfaces for the fills, ink for the text, shades between for the strokes), the tokens kept as `page`. Throws on a colour it cannot read. */
export function themeSheet(page: PageTokens): StyleSheet & {page: PageTokens; theme: StyleTheme};
/** Provisional (#1065): the monochrome light and dark pair (greys only; the highlight is the ink). Frozen. Switch on `lineDrawing` with `{...MONO_DARK, lineDrawing: true}`. */
export const MONO_LIGHT: Readonly<StyleSheet & {page: PageTokens; theme: StyleTheme}>;
export const MONO_DARK: Readonly<StyleSheet & {page: PageTokens; theme: StyleTheme}>;
/** Provisional (#1065): two candidate colour sheets of our own for the owner to choose from on the built page: `tide` (dark: sea green on deep teal slate) and `clay` (light: clay red to ochre on warm paper); multicolour (#1071): `volt` (dark, violet to lime, with glow) and `signal` (light, cobalt to vermilion), each also as `voltBold` and `signalBold` (frames 4, nodes 4, routes 3.5). */
export const CANDIDATE_SHEETS: Readonly<Record<'tide' | 'clay' | 'volt' | 'voltBold' | 'signal' | 'signalBold', Readonly<StyleSheet & {page: PageTokens; theme: StyleTheme}>>>;
/** Provisional (#1065): a sheet from the CSS custom properties `--arqlet-surface`, `-ink`, `-accent`, `-highlight`, `-hair`, `-invalid`, `-gradient-from`/`-to`, `-surface-gradient-from`/`-to` and every theme token (`themeFromCss`, which wins) on or above `element`; what is missing comes from the monochrome sheet of `mode` (default `'dark'`). `lineDrawing` and `dimOpacity` are options, not CSS. */
export function sheetFromCss(element: Element, options?: {mode?: 'dark' | 'light'; lineDrawing?: boolean; dimOpacity?: number}, view?: Window): StyleSheet;
