# @arqlet/viewer

Rendering helpers for Arqlet scenes. The engine computes all geometry; these modules only draw or map it.

- `svg.js`: `renderSvg(svgElement, scene, options)`;
- `react-flow.js`: `toReactFlow(scene, {overlayNode?})`, nodes and edges for React Flow (no React dependency); bus bars
  and taps, junction dots and hub-reference stubs come back as overlays in flow coordinates (`busLines`, `junctions`,
  `hubRefs`), or, with `overlayNode`, as one inert node of type `arqletOverlay` that a host's node type draws;
- `navigation.js`: wheel zoom at the pointer and drag panning;
- `scene.js`, `routes.js`: schema check, path data and route details;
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
- `style.js`: the appearance for every renderer (provisional, ADR 0026): `createStyle({theme, rules})`, for example
  `{rules: [{selector: 'edge[kind=import]', style: {stroke: '#e6a560', dash: '4 2'}}, {selector: 'leaf', style: {stroke: 'auto'}}]}`;
  pass it as `style` to `renderSvg`, the scene view or `toReactFlow`; theme colours may come from CSS custom properties
  (`--arqlet-leaf-fill`, `themeFromCss`);
- `measure.js`: label measurement (provisional, #772): `createMeasurer()` (canvas text metrics, else SVG `getBBox`, else a deterministic width table), `measureText`, and `measureLabels({edges, ports, nodes})`, which returns the `edgeLabels`, `portLabels` and `nodeText` options with measured sizes, so a host need not measure. `renderSvg` draws node text blocks (`kind: "node"`), multi-line labels, anchored edge labels with a leader line, and declared ports without an edge as hollow dots;
- `overview.js`, `overview-gl.js`: the cluster overview of a whole graph (engine operation `overview`), drawn with WebGPU,
  WebGL 2 or WebGL 1, with picking and the excerpt for a drill-down; `renderer.pause()` and `renderer.resume()`
  (provisional) stop and restart all drawing while a host hides it, keeping its GPU resources, model and view.

> **Status: prototype.** The API, the JSON protocol and the snapshot format are
> provisional and may change in any release.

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
