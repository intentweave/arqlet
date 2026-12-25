# @arqlet/viewer

Rendering helpers for Arqlet scenes. The engine computes all geometry; these modules only draw or map it.

- `svg.js`: `renderSvg(svgElement, scene, options)`;
- `svg-export.js` (provisional, #295): `sceneToSvg(scene, {style, scale, title, background, idPrefix})`, the same drawing as `renderSvg` as a standalone SVG string (`xmlns`, `viewBox`, markers inside), without a DOM: in Node, a worker or the browser. `node tools/graph-to-svg.mjs GRAPH.json` in the repository lays out a graph file and writes it as SVG. Callbacks and `trace` are not part of a file;
- `overview-svg.js` (provisional, #295): `overviewToSvg(overview, {expanded, collapsed, selected, shapes, trace, style, structured, labels, title, background, size})`, the cluster overview as a standalone SVG string without a DOM: the vertex data of `overviewBuffers` (discs, structured clusters, edges, bundles, bus lines, arrowheads) written as shapes in layout units, the whole overview in the view box, and the cluster names of `labelsOf` at a nominal `size` pixels. The galaxy style and the light-ink tone are not drawn. Not part of the scene file's `sceneToSvg`; imports `overview.js`.
- `text.js` (provisional, #985): `sceneToText(scene, {ascii, rounded, scale, aspect})`, a scene as text on a character grid, for a terminal, a log, an issue or an LLM: boxes with box-drawing characters and their label (cut with `…`), containers as frames with the title in the top border, routes as `─│` with corners and `┼` at crossings, an arrowhead (`▶◀▲▼`) in the free cell before the target (logical direction kept), bus bars as `═`/`║` with their taps. `ascii: true` draws with `+ - | > < ^ v` instead. `scale` is world units per column (default 8, or the track spacing where smaller; a row is `aspect` (1.5) times as tall). No route character is drawn inside a box; edge labels, ports, hulls, hub references and open ends are not drawn. Deterministic, no DOM. Tests `text.test.mjs` (golden files `golden/text-*.txt`).
- `react-flow.js`: `toReactFlow(scene, {overlayNode?})`, nodes and edges for React Flow (no React dependency); bus bars
  and taps, junction dots and hub-reference stubs come back as overlays in flow coordinates (`busLines`, `junctions`,
  `hubRefs`), or, with `overlayNode`, as one inert node of type `arqletOverlay` that a host's node type draws;
- `navigation.js`: wheel zoom at the pointer and drag panning; options for a touchpad pinch (`wheel: 'modifier'`), Safari gestures, keys and presses that must not pan;
- `scene.js`, `routes.js`: schema check, path data and route details;
- `liquid.js` (provisional, #1097): the liquid style for an overview. `bridge(a, b, count)` is the closed shape that joins two discs (two arcs and two cubic curves, tangent to both circles, neck width on a capped square-root scale of the connection count; `null` when the discs are far apart, overlap or hold one another), and `liquidPlan(overview)` makes one entry per connected pair: a bridge for discs that are near each other with nothing in the way, and for every other connected pair a `faint` entry (the page draws a thin, faint line along the engine's `edgeRoutes: "detour"` route, or straight). There are no thick bands. It draws nothing: the page draws the paths.
- `bundle.js` (provisional, #1109): hierarchical edge bundling for an overview. `bundleEdges(overview, {beta})` makes one smooth path per edge, from the source disc up the container hierarchy to the lowest common ancestor and down to the target, as a cubic B-spline through the discs' centres (so edges that share ancestors share a strand); `beta` in [0, 1] is the strength (0 is a straight line, default 0.85). `bundlePath`, `treePath`, `straighten`, `splineSegments` are the parts. It draws nothing: the page draws the paths. Strands start and end on the discs' boundaries (`trim`, default on), and a pair with edges both ways has one offset strand per direction (`bothWays`, `separation`).
- `flow.js` (provisional, #1108): flowing edges, an animated direction without arrowheads. `flowAttributes({weight, speed, dash})` gives a line's class, dash pattern and animation duration (speed capped); `FLOW_CSS` holds the rules, which stop the motion under `prefers-reduced-motion`. `renderSvg(host, scene, {flow: true})` uses it for the routes (no arrowhead; with reduced motion static dashes and the arrowhead stay).
- `bubble-hulls.js` (provisional, #1107): soft group hulls for organic drawings. `bubbleHulls({boxes, groups, guides?, options?})` returns one hull per group: a closed, smooth outline (and holes where a non-member is surrounded) around every member box, `path` as SVG path data for `fill-rule="evenodd"`, and the checks the tests run (`outside`: members not wholly inside, always empty; `nonMembers`: boxes of other groups whose centre is inside, avoided and minimised). Members far apart stay one connected hull: a neck, found by a cheapest-path search over the grid that goes round the boxes of others and follows the edges between members (`guides`, the routes), joins the pieces. The math is our own (a field over a grid thresholded with marching squares, the distance blurred and the outline corner-cut); no third-party code. It draws nothing: the page draws the paths in the sheet's group colours under the edges and boxes. Hulls of unrelated groups do not overlap (`hullOverlaps` counts), and `titlePlacements` puts each hull's title in free space at the top of its own hull.
- `hover-path.js` (provisional): the path before and after a hovered node or line from the scene alone (`hoverPath`, pure), its drawing over a `renderSvg` drawing (`markHoverPath`), and the engine's full path laid over the scene (`foldedPath`);
- `scene-view.js`: a scene for large views (provisional, ADR 0025): `await openSceneView(element, scene, options)` draws
  it on the GPU from afar (WebGPU, else WebGL 2: `scene-gpu.js`, `scene-gl.js`) and with `renderSvg` up close, switching
  by the elements in view and their size on screen; `bindSceneNavigation(element, view)` adds wheel zoom and panning;
  `scene-buffers.js` is its pure part (buffers, index, picking, the switch rule); a host may replace the SVG near layer
  with its own (`near`; `reactFlowViewport` for React Flow, see `examples/react-flow`);
- `zoom-viewer.js`, `zoom-handover.js`: the overview and the scene views of its clusters as one zoomable view
  (provisional, ADR 0025 O4, #306): `createZoomViewer(canvas, {overview, candidates, sceneFor(clusterId) → scene, near,
  backend, ...})` (or `await openZoomViewer(canvas, options)` for the best backend) draws the overview, hands over to the
  scene view of a structured cluster when its disc covers the view (GPU from afar, SVG or your own near layer up close),
  hands back on zoom-out, and has one navigation (wheel, drag, pinch, keys), `pause()`/`resume()` and `destroy()`. It asks
  `sceneFor` for scenes and caches them per `revision`; a scene for an older revision is discarded and reported
  (`onStale`); a missing scene is asked once per revision until `invalidate(id)`; `setOverview` clears the cache and drops an open scene view with `onLeave(id, {reason: 'replaced'})`. Events: `onEnter`, `onLeave`, `onSelect`, `onHover`, `onView`. The decisions (`coverage`, `enterDecision`,
  `leaveDecision`, `drawersOf`, `isStale`, `zoomAt`, `pinchView`, `keyView`) are pure functions in `zoom-handover.js`, for
  a host that draws in a worker. A React Flow host passes its near layer as `near: {layer}`;
- `scene-transition.js` (provisional, #1064): `sceneTransition(from, to, {align, routes, ease}).at(t)` is an ordinary scene between two scenes (matched by id; entering children grow out of, leaving ones fold into, their nearest visible ancestor, with an `opacity` field; straight edges while moving (`routes: "orthogonal"`: only horizontal and vertical segments), the engine's routes at `t = 0` and `1`), drawn by `renderSvg` or `sceneToSvg`. A pure function of `t`: no clock, no state; reduced motion is never asking for `0 < t < 1`. `align` (`"shared"` default, `{anchor: id}`, `"none"`) fits `to` onto `from` by translation and one uniform scale, so `at(1)` and `.to` are the aligned `to`. A frame is a drawing, not a contract value;
- `style.js`: the appearance for every renderer (provisional, ADR 0026): `createStyle({theme, rules})`, for example
  `{rules: [{selector: 'edge[kind=import]', style: {stroke: '#e6a560', dash: '4 2'}}, {selector: 'leaf', style: {stroke: 'auto'}}]}`;
  pass it as `style` to `renderSvg`, the scene view or `toReactFlow`; theme colours may come from CSS custom properties
  (`--arqlet-leaf-fill`, `themeFromCss`);
- `style.js` themes (provisional, #1065, ADR 0047 section 9.8): the sheets `MONO_LIGHT` and `MONO_DARK` (greys only), `CANDIDATE_SHEETS.tide` and `.clay` (two colour proposals, to be chosen on the built page), the multicolour `.volt` (dark) and `.signal` (light) with `.voltBold` and `.signalBold` (#1071: a colour per container, an edge colour, stroke widths, optional glow, label weight; the page tokens `groups`, `edge`, `strokes`, `glow`, `labelWeight`), `themeSheet({surface, ink, accent, highlight, hair?, invalid?, gradient?, surfaceGradient?, groups?, edge?, strokes?, glow?, labelWeight?})` for a palette of your own, and `sheetFromCss(element, {mode, lineDrawing, dimOpacity})`, which reads `--arqlet-surface`, `--arqlet-ink`, `--arqlet-accent`, `--arqlet-highlight` (and the gradients, `hair`, `invalid`, every theme token) into a sheet. `contrastRatio(a, b)` is the WCAG measure the tests use (at least 4.5 for text on every built-in sheet). Looks that need a switch are options of the sheet or of `renderSvg` (SVG and `sceneToSvg` only; the GPU layers do not read them): `lineDrawing` (sheet: no fills, one-pixel hairlines that do not scale, filled arrowheads), `dimOpacity` (sheet: also dims `faded` nodes), `highlight: ids` (full strength for the ids and routes between two of them, the rest at `dimOpacity`, default 0.25; the sheet's highlight colour or gradient on the strokes), `labels: {minSize}` (texts below that drawn size, font size times `scale`, are left out; container titles at 0.6 of it), and the `opacity` of nodes and routes of `sceneTransition` frames. `sceneToSvg(scene, {style, background: true})` draws the sheet's surface. Without these, the drawing is byte-identical to before.
- `findings.js` (provisional, #1008): `findingsOverlay(scene, findings, {base})` lays a list of findings `{kind, elements, text}` over a drawing as style and markers (see below);
- `sketch.js` (provisional, #1000): the geometry of the `sketch` look (see below), pure and deterministic;
- `measure.js`: label measurement (provisional, #772): `createMeasurer()` (canvas text metrics, else SVG `getBBox`, else a deterministic width table), `measureText`, and `measureLabels({edges, ports, nodes})`, which returns the `edgeLabels`, `portLabels` and `nodeText` options with measured sizes, so a host need not measure. `renderSvg` draws node text blocks (`kind: "node"`), multi-line labels, anchored edge labels with a leader line, and declared ports without an edge as hollow dots;
- `overview.js`, `overview-gl.js`: the cluster overview of a whole graph (engine operation `overview`), drawn with WebGPU,
  WebGL 2 or WebGL 1, with picking and the excerpt for a drill-down; `renderer.pause()` and `renderer.resume()`
  (provisional) stop and restart all drawing while a host hides it, keeping its GPU resources, model and view.

> **Status: prototype.** The API, the JSON protocol and the snapshot format are
> provisional and may change in any release.

## Rule dependencies and the findings overlay (provisional, #1008)

`STYLE_PRESETS.ruleDependencies` draws a rule dependency graph: `rule` leaves (pills) in a `ruleSet` container, `businessObject`
containers with `field` children, and the edge kinds `reads` (field to rule, thin and blue) and `writes` (rule to field,
thick and orange). Edges go the way the data flows, so a rule cycle is a directed cycle in the drawing and the layout marks it
with back edges. Name a graph's kinds so (a kind `attribute` is the entity-relationship row, which this preset does not
style).

A findings overlay is style only. The host names problems by the ids of their elements and the viewer knows no rule semantics:

```js
import {findingsOverlay} from '@arqlet/viewer/findings.js';
const findings = [
  {kind: 'conflict', elements: ['Ledger.balance', 'wr:R4:Ledger.balance', 'wr:R6:Ledger.balance'], text: 'R4 and R6 write Ledger.balance'},
  {kind: 'unchecked', elements: ['Invoice.state'], text: 'Invoice.state is written and never read'},
  {kind: 'cycle', elements: ['R2', 'R3', 'R5', 'wr:R2:Invoice.amount', 'rd:R3:Invoice.amount' /* , … */]},
];
const {scene: shown, style} = findingsOverlay(scene, findings, {base: STYLE_PRESETS.ruleDependencies});
renderSvg(svg, shown, {style});   // or sceneBuffers(shown, {style}), the scene view, toReactFlow
```

- `conflict`: red, thick, and the finding's `text` as a label at the middle of every named route; `unchecked`: grey;
  `cycle`: dashed amber. Where an element is in several findings, conflict wins over cycle over unchecked. Other kinds take
  `options.looks[kind]` (a `NodeStyle` and `EdgeStyle` together) or mark nothing; `options.labelKinds` chooses the labelled kinds.
- The scene's nodes and routes are the same objects: the layout is byte-identical, only `labels` gains the markers. SVG and the
  GPU layers read the style alike. An id of an edge inside a bundle marks the bundle's route; ids that are not in the scene (hidden
  or collapsed) come back in `unknown`. The markers are not placed against other labels.
- Findings come from the host. The simple ones are Cypher queries over the graph (`arqlet-query GRAPH.json '…'`, or the
  `query` operation); these three give, on `fixtures/rule-dependencies.graph.json`, the findings above:

```cypher
// several writers of one attribute (conflict candidates)
MATCH (a:field)<-[:writes]-(r:rule) WITH a, count(DISTINCT r) AS n WHERE n > 1 RETURN a.id AS attribute ORDER BY attribute
// attributes written and never read (unchecked)
MATCH (a:field) WHERE EXISTS { (a)<-[:writes]-() } AND NOT EXISTS { (a)-[:reads]->() } RETURN a.id AS attribute ORDER BY attribute
// rules on a cycle of the trigger relation (a rule changes an attribute that the next one reads)
MATCH (r:rule)-[:writes|reads*2..20]->(r) RETURN DISTINCT r.id AS rule ORDER BY rule
```

Not built: binding a style rule to a query's result set directly (a host maps rows to `elements` itself), and the analysis
(trigger relation, overlapping conditions), which belongs in the helper crate of #1006.

## State machines (provisional, #1007, part a)

A statechart is an ordinary graph with SysML v2 names: nodes of kind `state` (leaves, or containers for composite states), `region`
containers inside a state (the lanes of an orthogonal state), pseudostates `initial`, `final`, `decision`, `merge`, `fork`, `join`,
`history` and `deepHistory` (`pseudostate(kind)` gives their `shape`, `points` and size), and edges of kind `transition`. The host's
texts come as a model, `{states: {id: {entry, do, exit}}, transitions: {id: {trigger, guard, effect}}}`, and
`stateMachineOptions(graph, model)` derives the import options: sizes, `entry / do / exit` as the rows of leaf states, `trigger [guard]
/ effect` as edge labels, `swimlanes` over the regions, `layerHints` (initial first, final last) and `markBackEdges`.
`STYLE_PRESETS.stateMachine` draws it; transitions against the flow are dashed. A composite state shows no rows, and a region's
back edge may run in the strip between its band and the border of the state. `fixtures/state-machine.*` is an order lifecycle.

## Cause-effect graphs and the decision table (provisional, #1006, part a)

Causes on the left, effects on the right, gates between, drawn by the ordinary layered layout: no engine change. A host puts nodes of
kind `cause`, `gate` (label `AND`, `OR` or `NOT`, `"shape": "circle"`) and `effect` in a graph with `"defaultDirection": "lr"`, edges of kind
`flow` and `negated`, and passes `causeEffectOptions(graph)` (the `layerHints` option: causes `first`, effects `last`) to the import.
`STYLE_PRESETS.causeEffect` styles the kinds; a negated edge is red and dotted with a red arrowhead at its gate end (a negation circle
as a marker of its own is not built, a NOT gate is the node form).

```js
import {causeEffectOptions, constraintEdges, decisionTable, renderDecisionTable, combinationOverlay} from '@arqlet/viewer/cause-effect.js';
const {scene: withConstraints} = constraintEdges(scene, [{id: 'k1', type: 'E', members: ['C1', 'C2', 'C3']}, {id: 'k2', type: 'M', members: ['E1', 'E3']}]);
const model = decisionTable({causes, effects, columns}, findings);   // findings: {kind: 'gap' | 'conflict', elements: [column, row, 'column/row'], text}
const view = renderDecisionTable(host, model, {onHover: h => { /* {column} or {row} or null */ }});
const {scene: lit, style} = combinationOverlay(withConstraints, columns[0], {base: STYLE_PRESETS.causeEffect});   // a column's `path` ids
```

- Constraint edges (`E`, `I`, `O`, `R` between causes, `M` between effects) are not graph edges: the engine never sees them, so ranks, order
  and the routes of the flow edges stay the very same objects. `constraintEdges` lays them over the finished scene as dashed brackets
  (routes of kind `constraint`, with a label) in a track outside the causes' or effects' column, so they meet no node.
- The decision table is data in, data out: the host gives the combinations (`true`, `false` or `null` for a cause; an effect set, not set,
  `'both'` or untouched) and the findings that mark gaps and conflicts. Nothing is evaluated here (that is part b, the helper crate).
- Not built: a stable order of causes and effects from a field (the layout's own order happened to follow the list in the example), a negation
  circle marker, hover coupling wired into a page (the table calls `onHover`, `highlight` and `combinationOverlay` are the two ends), constraint
  edges in the GPU path beyond ordinary routes and labels.

## The sketch preset (provisional)

`STYLE_PRESETS.sketch` draws boxes, discs and routes as if by hand: every outline and route is drawn twice, a little
differently, in the SVG renderer and in the GPU far layer alike. It is a light sheet (paper background in the host).

```js
import {STYLE_PRESETS} from '@arqlet/viewer/style.js';
import {renderSvg} from '@arqlet/viewer/svg.js';

renderSvg(svg, scene, {style: STYLE_PRESETS.sketch});

// Rougher, hatched leaves, a handwriting font with the host's font after it:
renderSvg(svg, scene, {style: {
  ...STYLE_PRESETS.sketch,
  font: "'Caveat', system-ui, sans-serif",
  rules: [...STYLE_PRESETS.sketch.rules, {selector: 'leaf[kind=draft]', style: {roughness: 2, hatch: true}}],
}});
```

- The strokes are style fields, so rules can set them per kind: `strokeStyle: 'sketch'`, `roughness` (default 1, in
  units) and, on nodes, `hatch` (`true`, or the spacing of the hatching in units). Without the preset nothing changes.
- The element structure is the default's: same ids, `data-route-id` and attributes; a sketched box is one `path` (both
  strokes) instead of a `rect`, a sketched route is the same `polyline` (it also holds both strokes). Selection, trace
  and hover mark them as before.
- Deterministic: the jitter is seeded from the element's id (32-bit FNV-1a, integer mixing), so a redraw, a hover or a
  pan gives the same picture, and the same SVG byte for byte on every platform.
- Readable: the ends of a route stay where they are (its arrowhead sits at the end), ports are drawn at the engine's
  positions on the true outline, the last stretch into a route's end (and out of its start) runs along the true segment, so
  an arrowhead points the way the route does, and no drawn point is farther than `sketchBand(roughness)` (3 times the
  roughness plus 0.26 for sampled arcs and rounding: 3.26 units by default) from the true route or outline.
  `roughness` is clamped to 0..10 (negative values and NaN: no wobble).
- Not sketched: glyph nodes (dots, ticks, pills), bus bars and taps, hub stubs, open ends, hulls and lanes; the hover
  outline of the GPU layer stays exact.
- `font` (sheet field): a CSS font-family hint for every text, set on the SVG and used by the GPU layer's texts. No
  font is shipped; without `font` the host's font is used, and a hint should end with the host's fallback.

## Arrowheads and line styles (provisional, #1152)

Edge style rules take `arrowHead` (the shape at the target), `arrowStart` (the shape at the source) and `dash` by name.
Shapes: `triangle` (filled, the default), `hollowTriangle`, `open` (two strokes), `diamond`, `filledDiamond`, `circle`
and `none`; `arrow` stays the colour (`'none'` draws no head at either end). `dash` is `solid`, `dashed`, `dotted` or a
`stroke-dasharray` as before. The route of a hollow head (`hollowTriangle`, `diamond`) ends at the head's base, so the
line does not show through; the tip lies where the route ends. `renderSvg` (markers), the GPU buffers of
`sceneBuffers` (triangles) and `toReactFlow` (`data.look.arrowHead`, `arrowStart`, `dash`; the host draws) read the same
properties; the shapes are in `arrowheads.js`. There is no lollipop (SysML v1 and UML only): a used interface is a
dashed edge with an open head.

```js
const style = {rules: [{selector: 'edge[kind=uses]', style: {arrowHead: 'open', dash: 'dashed'}},
                       {selector: 'edge[kind=has]', style: {arrowStart: 'diamond', arrowHead: 'open'}}]};
```

## Properties on nodes (provisional)

The engine client's `view.showProperties(...)` decorates the controller's `state.scene` with formatted `propertyLines`
and a `propertyMode` on visible leaves. Pass that scene to `renderSvg` or `toReactFlow`. This is view-only content,
not an extension to the portable engine scene protocol. SVG clips the lines to the existing node outline, uses the
theme's row colour (or the node's text style), and keeps the full value in a title. In `grow` mode the host's measured
text is drawn in full, still clipped to the actual outline. `rows` uses the engine's existing row rectangles instead.
The React Flow adapter carries the same fields in each node's `data`; the example's custom node type renders both
property lines and engine rows. At far zoom levels the GPU view keeps its existing abstraction; the SVG/React Flow
near layer shows the property text.

Part of [Arqlet](https://github.com/intentweave/arqlet), an incremental graph-layout
engine in Rust. See the repository for documentation and the current status.

## License

Licensed under either of Apache License, Version 2.0 or MIT license at your option.
