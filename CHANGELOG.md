# Changelog

Arqlet is a prototype: every release may change the API, the JSON protocol and the snapshot format (see the [stability policy](docs/stability.md)). Versions follow
`0.x`; a minor version adds or changes capabilities.

## Unreleased

## 0.21.0 — 2026-12-24

A release that finishes started topics. **Ports and tracks:** `alignPorts`, `spreadPorts`, `keepPortsOffCorners` and `uncrossTracks` are on by default, made cheap enough first (#1160, #1172, #1048); fixed port order (`orderByFixedPorts`, #1136, #1192), frame ports with the metric `frameJogs` (#1099), side nodes, swimlanes (#1115), labels at the ends and outside of boxes, more arrowheads. **Notations (ADR 0061):** call graphs, cause-effect graphs, rule dependency graphs and state machines in `@arqlet/viewer` (#1003, #1006, #1007, #1008), the first notation profile as data (`@arqlet/profiles`, private), collapsible compartments of a box's rows (#1150). **Write path:** deferred writes, removals and mixed groups taken in place on flat sessions and on sessions with communities (#528), and the native module's store writes in place as the other hosts do (#1081). **Output:** a scene as standalone SVG and as text (#295, #985), streamed snapshot records (#1133). **Organic:** `organicMethod: auto` keeps planar dense areas on the stress path (#398), organic drawings with groups as containers (#724), a force simulation the host steps (`simulate`, #888). **Demo:** the public page as one scrolling page with a try-it page (#1058, #986); not published yet, it launches with 0.22.

### Upgrading from 0.20

- **The engine version is `0.21.0`**: a snapshot or binary record from an earlier engine is refused by every operation that edits it (`engineMismatch`); import or lay out the graph again. Read `engineVersion` (#1130) to know before an upgrade.
- **The default layered drawing changes:** `uncrossTracks` (#1048), `alignPorts`, `spreadPorts` and `keepPortsOffCorners` (#1160) are on by default, bus taps keep clear of boxes (#220), and routes between containers of large organic drawings no longer run through other containers (#1146). New default fingerprints `benchmarks/results/fingerprints-20261223-default-0.21-ports-default-two.jsonl`. For the drawing of 0.20 set `uncrossTracks: false`, `alignPorts: false`, `spreadPorts: false` and `keepPortsOffCorners: false` (an explicit `false` is written into the snapshot); the bus-tap and organic-routing fixes have no switch. `spreadPorts` and `keepPortsOffCorners` together cost 1.08 times the import instructions of `alignPorts` alone over the 15 fingerprint views and 1.17 times on `synthetic-2k` at view 1000 (`benchmarks/results/ports-default-two-1160-20261223.md`).
- **Local patches near their work budget** (#1092): the budget now counts the nudge and the shared route pairs, so a patch with very many shared pairs that finished just inside the budget may now be declined with the reason `work budget`; a declined patch answers within about its stated time.
- Rust API: no name of the host API removed or renamed.

- **Bus taps and bars keep clear of boxes (#220, provisional).** Default output changed. A tap or a bar of a bus view that ran into a box by less than half a unit was drawn and then counted as a hit by the metrics; the tap drawing, the tap search and the check of bus lines now count any depth. The tap search that went over its 40,000-cell grid or found no way in its 240-unit window kept the straight tap through the box; it now tries a window four times as wide on a grid of up to 1,000,000 cells (A*, only where the first search failed), and the closed segments of its grid are marked once per wall instead of tested against every wall, which also makes the search cheaper. A bar no longer takes a lane over a member of its bus. On the 18 generated bus views (`benchmarks/results/bus-taps-220-20261223.md`): taps through boxes drawn as bars 316 to 6, as lines 521 to 11, bars over members 30 to 2; import instructions within 2 % of before. Views without buses draw the same (the 15 fingerprint views identical). Tests `crates/runtime/tests/bus_taps_clear.rs`, parity requests `import bus bars past boxes`, `import bus lines past boxes` and `import bus bars, tap search over the grid bound`.
- Viewer: `overviewToSvg` (`@arqlet/viewer/overview-svg.js`, provisional), the cluster overview as a standalone SVG string without a DOM (#295).
- **`sceneToSvg(scene, options)` in `@arqlet/viewer/svg-export.js`: a standalone SVG string from a scene, without a DOM (#295, provisional).** The same drawing as `renderSvg` (styles, themes, labels, ports, bus lines, metro ticks and pills, hubs, open ends), written as a document with `xmlns`, `viewBox`, `width` and `height`, the arrowheads in `<defs>`, optional `title` (with `role="img"`), `background` and `idPrefix` (the marker ids; give each file of one HTML page its own). It runs in Node, a worker or the browser; the same scene gives the same bytes. `renderSvg` stays the one painter (the file is made by painting into a minimal element tree), so the two cannot differ. Handlers, `keyed` and `trace` are not part of a file. `renderSvg` takes the new option `idPrefix` too, and a partly shown container's dashed outline is now set while drawing instead of afterwards by a query (same result in a browser; it now also shows without `querySelector`). `tools/readme-examples.mjs` uses `sceneToSvg`: three of the four README images regenerate byte-identically (the fourth differs from the committed file by dataset drift only, and is identical to the old script's output). New `tools/graph-to-svg.mjs GRAPH.json [--out FILE] [--limit N] [--options JSON] [--style PRESET] [--title T] [--background C]` lays out a view of a graph file and writes it as SVG. Measured in `benchmarks/results/svg-export-295-20261221.md`. Not built: `overviewToSvg` for the cluster overview, a PNG path.
- **`organicMethod: auto` keeps a planar dense area on the stress path (#398, provisional, ADR 0056).** Before taking the constructive placement for an area that passes the density test (at least 1.5 links per child), `auto` tests whether the graph of the area's links is planar (`arqlet-topology`, per biconnected block; loops and parallel or reversed links ignored); a planar area is drawn by the stress as the default draws it. The many-components test is unchanged. On the 44 held-out views of `organic-auto-default-20261223` the four near-planar lattices that failed (default 0 to 19 crossings, `auto` 157 to 1,128) now have exactly the default's drawing, and no view fails the gate; every other view keeps its drawing. The default (`organicMethod` off) is unchanged. Measured: [organic-auto-planar-20261223.md](benchmarks/results/organic-auto-planar-20261223.md).
- **A deferred write (`patch`, `change`, `queryWrite` with `layout: "defer"`) to an unbounded session with communities edits the source graph and the structure where they stand (#528, provisional).** Until now such a write copied the graph's lists and built the view structure again (the communities, the parents, the lookups of the 180k and 1M node graphs: O(N) in bytes and calls). When nothing but the session holds the snapshot (no published revision, no kept clone) and the write is of the shape the in-place path edits (new nodes under a container that stays within `communities` members, new edges, `changeNodes` of kind, label and shape), the structure is carried and repaired in place and costs what the write changes. Any other write, every refusal and every doubt takes the copying path as before, which gives the reasons; a refused write leaves the session as it was. Answers, snapshots, scenes, rows and content are byte-identical (twin tests against the copying path: cycles, self-loops, parallel and unresolved edges, edges into collapsed containers, `change` with a payload, `queryWrite`; the digest of every answer and of the state after the layout is equal at 180k and 1M nodes). Measured with `crates/runtime/examples/inplace_unbounded_528.rs` (1M nodes, 2.2M edges, `communities` 40): adding 10 nodes and 10 edges 620 MB and 4.3M allocator calls down to 39 MB and 0.31M, `changeNodes` of 10 labels 760 MB and 8.3M down to 28 MB and 0.31M (`benchmarks/results/inplace-unbounded-528-20261221.md`). What stays as it was: sessions without communities (the chunked state of ADR 0053 serves their deferred writes), `layout: "now"` beside a held revision, removals (#1046), and every write after the first `payload` of a session (the payload's id tables hold the graph by a `Weak`, which keeps an in-place edit off it).
- **The first write in place takes the table of edge ids that import built (#528, provisional).** Validation hashes every edge id into a table to check them unique, and dropped it; the first write in place of a session then hashed them again (`ensure_cache`, about 70 % of that call). With `options.expectWrites: true` (new, default `false` and omitted when serialized), an import whose first view is chosen by what it shows (a `limit` below the node count with an abstracting view that keeps every node) and that dropped no unresolved edge now keeps that table in the structure's patch cache (`Resolved::edge_table`), so the first write takes it: the same table by construction, kept up to date by every later write as one made there (appends extend it, removals renumber it, a copy beside a published revision never changes it: a table is edited only after a copy of its slots when another holds them). Only a host that says it will write pays the 13 to 19 bytes an edge held from import on; by default import drops the table as before and the first write builds it. Answers and states are byte-identical (twin tests with appends, removals, changes, cycles, self-loops and parallel edges, flat and with communities); measurement in `benchmarks/results/edge-table-528-20261222.md`.
- **Deferred writes to a flat unbounded session (no communities) take the in-place path too (#528, provisional).** Such a session used to copy the graph for each of its first four deferred writes of a stretch, then enter the chunked state (ADR 0053, slice 4: one copy of the lists, and the lists made flat again by the next layout). Where nothing but the session holds the snapshot, a write of the shape the in-place path edits (new nodes, new edges, `changeNodes` of kind, label and shape) now costs what it changes from the first write, and the layout after it reads lists that were never taken apart. The chunks serve what the in-place path declines (removals, moves, `changeEdges`, memberships, a held snapshot) as before. Measured with `crates/runtime/examples/inplace_unbounded_528.rs` against the step before (180k nodes and 400k edges, a stretch of 10 writes of 10 nodes and 10 edges, and the layout: 2 107 + 2 021 Minstr down to 400 + 727, 344 MB + 176 MB allocated down to 40 MB + 81 MB; 1M nodes, one write: 821 to 222 Minstr, 125 MB to 28 MB; `benchmarks/results/inplace-writes-528-20261221.md`). Decision: in place wins at every stretch length measured (1 to 50 writes); the answers, snapshots, rows, scenes and content are byte-identical (twin tests against the flat copying path, parity case; the digest of every answer and of the state after the stretches is equal at both sizes). The chunk tests set `set_chunk_after_for_tests`, which now also switches the flat in-place path off on their thread, so they keep exercising the chunks.
- **A write that removes and adds or changes, taken in place, no longer has a path that can panic (#528, provisional).** The additions were checked before the removal and again after it, with an `unreachable!` for a disagreement, after the graph had been edited. The check is now made once, before anything changes, and its result (places of the parents, edge ends and changed nodes) is moved to the places after the removal, so nothing is checked or refused once the lists are edited. Answers are unchanged (the twin tests of the mixed groups are untouched; a new one names nodes whose places shift).
- **Deferred writes after the first `payload` of a session stay in place (#528, provisional).** The id tables of the payload (`GraphIds`) and the count of ids with content that the graph lacks hold the source graph by a `Weak`, which kept every write after the first `payload` off the in-place path of #1053 (the copying path took it, O(N)). The session now takes both out for the edit and makes them again for the graph after it: the tables are extended by the ids the write adds (as the bounded path's undo log does), the count follows the write, and a write that is not taken puts them back. `patch`, `change` with a payload and `queryWrite` after a `payload` cost what they change; the answers, content and snapshots equal the copying path's (twin test `writes_after_a_payload_stay_in_place`, the parity script of `tools/platform-parity.mjs`; the digest of every answer and of the state after the layout is the same as before at 180k and 1M nodes). Measured with `crates/runtime/examples/inplace_unbounded_528.rs` (1M nodes, 2.2M edges, `communities` 40): a `change` that adds a node with a payload 673 MB and 4.31M allocator calls down to 38.6 MB and 0.31M (`benchmarks/results/inplace-writes-528-20261221.md`).
- **The native Node module's session store asks whether the writer is unshared with the session's own `Weak` holds counted as its own (#528, #1081, provisional).** The id tables and the count of unknown ids hold the source graph by a `Weak`, and the in-place write lets go of both first; the store asked before, saw them as a second holder, and copied at a `patch` right after `intent` or `payload` where `layout-command` wrote in place (memory answers differed: `contentIds` 400 against 960). `EngineSession::is_unshared` now passes those holds to `patch::fast::unshared` (`own_weak`); the write path and the other callers ask after the release and pass `0`. Answers do not change, only which path writes. Test: `packages/node/memory-parity.test.mjs`.
- **A removal mixed with additions or changes is applied in place on a session with `communities` too (#528, provisional).** On a session with `communities` above 0 where the view has no community (no container is divided) and the write leaves every container it touches within the threshold, a `layout: "defer"` write that removes and also adds nodes or edges or changes nodes (`changeNodes`) is edited in place, as on a flat session; before it took the copying path. A write that would divide a container, a view that has communities, ports, edge ports, buses, a held snapshot, `changeEdges` and memberships in the patch still take the copying path, which gives the reasons. The communities of the view are those of the copying path (none are made or dropped by such a write), so answers, snapshots, scenes, rows and content are byte-identical, for one thread and for four (twin test `mixed_groups_in_place_equal_the_copying_twin_without_divided_containers`; a divided container stays with the copying path, `mixed_groups_are_left_to_the_copying_path_where_communities_are_made`). Measurements: `benchmarks/results/write-communities-528-20261223.md`.
- **A removal mixed with additions or changes in a deferred-write session is applied in place (#528, provisional).** A `layout: "defer"` write that removes and also adds nodes or edges or changes nodes (`changeNodes`) took the copying path. Now, on a flat session (no communities) that nothing else holds, the whole patch is checked first (the additions against the nodes and edges that stay; a refusal or a doubt takes the copying path, which gives the reasons and leaves the session as it was), then the changes, the removals and the additions are edited in place in the order of `GraphPatch`, and the id tables of the session follow (renumbered by the removal, extended by the additions). An id removed and added again in one group, parallel edges, self-loops and a payload with the write are covered; the answers, snapshots, scenes, rows and content are byte-identical to the copying path's, for one thread and for four (twin tests `mixed_groups_*` in `patch/inplace_defer_tests.rs`). Measured with the driver's mode `mixed` (a group of 10 edges and 10 leaves removed, 10 nodes and 10 edges added, 10 labels changed; flat session, `--profile fast`, Apple M3): at 180k nodes and 400k edges 1 085 Minstr and 154 MB down to 189 and 4.0 MB, at 1M nodes and 2.2M edges 6 037 Minstr and 854 MB down to 1 076 and 28 MB, digests equal (`benchmarks/results/write-mixed-528-20261223.md`). Left to the copying path: views with communities, divided containers, ports, edge ports and buses, a held snapshot, `changeEdges` and memberships in the same patch; tombstones (#1046, option B) are not built.
- **Public demo: a lens from a query, and a link check (#608, provisional).** The guided tour has a seventh step, "A lens from a query" (`apps/demo/tour.json`, `"session": true`): the page's engine worker opens a session that holds the graph, and a lens expression with a query seed (ADR 0050 step 1) selects the subgraph around one symbol of the generated code index, once one hop out and once two hops out, busiest first, limited to 30 added; the second request carries no graph. `tour.js` has `runStep` for steps that run in a session. The smoke test checks the members and edges against a walk over the dataset, and the browser walk checks the step on screen. New `node apps/demo/check-links.mjs [--strict]` lists the external links of the built page and the documents the tour names and reports the ones that fail; it needs the network, is not part of `build.sh`, and exits 0 unless `--strict`. Not built: a test of the `application/wasm` type under the real host, a browser other than Chrome.
- **Organic drawing together with a grouping as containers (#724, provisional).** `defaultStrategy: "organic"` with a `groupingPriority` whose first criterion is a dimension of `memberships` (`as: containers`, the default) draws the groups as containers (`membership:<dimension>/<group>`) whose members are laid out organically inside them; every member lies inside its container, a person in several groups is drawn once in the group the value order chooses (`multipleOwners` in the report), cycles, self-loops and parallel edges are drawn, a group collapses and expands, and the answer is identical for any `threads` value. No engine code changed: the view already made the groups real containers before the layout, and the organic area already lays out inside containers; this entry adds the acceptance tests (`crates/runtime/tests/organic_groups.rs`, parity cases `organic with groups ...`), the measurement ([results](../../benchmarks/results/organic-groups-724-20261222.md)) and the statement of what is drawn. `as: lanes` with the organic strategy is not drawn as bands: the drawing is the flat organic one and `membershipReport` says `applied: false` with the reason (a stated drawing, no refusal). Not built: lanes as a grid of bands in an organic area, soft criteria (later criteria are hulls as before), and at 300 nodes and more the repair leaves some line-node hits (see the results file).
- Demo page: a new last section, `force` (#888, ADR 0060, provisional), lets the visitor watch the force simulation cool and push it. The page opens a session, imports the flat object with the organic strategy, scatters the boxes (pin and release at one step) and asks the operation `simulate` for a few steps per animation frame, one request at a time, drawing each frame (boxes and straight lines between their centres); when it has cooled, `rest` finishes it (overlaps resolved) and the page draws the settled positions with straight lines too. Dragging a box (mouse, touch, or arrow keys on a focused box) pins it, holds the simulation warm with `alphaTarget` and reheats it; letting go cools it again. Answers of an older run, another simulation id or another revision or layout version are dropped; the loop stops when the section is off screen. With reduced motion there are no frames and the settled drawing is shown at once. The walk checks the frames, the cooling, the drag, the keys, touch, Reset, the off-screen stop, reduced motion and both themes.
- **A force simulation the host can step and watch: operation `simulate` (#888, ADR 0060, provisional).** A session steps a flat view of at most 500 boxes under forces and answers frames: `simulate {action: "start"}` answers the first frame (`id`, `step`, `alpha`, `state`, `revision`, `layoutVersion`, `ids`, `x`, `y`: the box centres in the snapshot's box order), `step {id, steps, inputs?}` runs up to 14 steps, `stop {id}` ends it, and `rest {id}` finishes it: the frame's boxes are held as the layout's start (`organicWarmStart`), the repair moves a box only to resolve a conflict, then ports and routes; the answer is the summary of an edit (a new layout version, the scene) with a `rest` report (`passes`, `boxesMoved`, `farthestMove`, `shift`); a view without an organic area is refused `notOrganic`. The host owns the clock; a patch or any new revision or layout version ends the simulation (`stale`). The schedule and the option names are d3-force's (`alpha`, `alphaMin`, `alphaDecay`, `alphaTarget`, `velocityDecay`, `linkDistance`, `linkStrength`, `charge`, `collideStrength`, `collideIterations`, `collidePadding`, `xStrength`, `yStrength`, `dims`); the defaults are the organic refinement's, with the link distance at 2.2 times the node spacing (at the spacing itself the drawing at rest was too dense for the repair). Inputs (`pin`, `release`, `reheat`, `options`, each with an optional `atStep`) are applied at step boundaries and logged, so a recorded log replays to the same frames for any `threads` and any number of steps per call. Refusals name what is wrong: `stale`, `unknownSimulation`, `running` (unless `replace: true`), `tooLarge`, `notFlat`, `straightRouting` (`rest`), `tooManySteps`, `badOptions`, `badInput`, `unsupportedDims` (`dims` 3 is reserved). The simulation's options are part of the request, not of `LayoutOptions`, and the stepper (`arqlet_layout::simulation`) shares the link and collision forces with the organic refinement (`crates/layout/src/forces.rs`; default and organic outputs byte-identical). Measured (`benchmarks/results/simulate-20261222.md`, Apple M3, `fast` build, load 52): a step at 500 nodes 0.8 to 1.0 ms median, 4.9 M instructions, 532 allocator calls; with orthogonal routes `rest` has 0 lines through nodes and 0 overlaps up to 500 boxes; with straight routes it did up to 300 boxes on the benchmark views but left lines through nodes on long chain-and-chord views (finding; hence the refusal), and crossings are above organic import's at 300 boxes and in the ladders. `maxNodes` stays 500, `maxStepsPerCall` is 14 (from the measurement).
- **A scene as text (#985, provisional).** `sceneToText(scene, {ascii, rounded, scale, aspect})` in `@arqlet/viewer/text.js` (hand-written `.d.ts`) draws a scene on a character grid: boxes with box-drawing characters and their label, containers as frames with their title, routes with corners and `┼` at crossings, arrowheads at the target (`▶◀▲▼`), bus bars as `═`/`║` with taps. `ascii: true` falls back to `+ - | > < ^ v`. No DOM, no new dependency, same scene gives the same text. Tests `packages/viewer/text.test.mjs`; size budget in `size.test.mjs`.
- **Try-it page in the public demo: type a diagram, see it laid out as you type (#986, provisional).** `apps/demo/tryit.html`, beside the guided tour and browser only (WASM in a worker, no backend, no request): a subset of Mermaid `flowchart` is parsed by the demo's own small parser (`flowchart.js`: `TB`/`TD`/`BT`/`LR`/`RL`, node shapes that map to box, circle or a polygon, `-->` `---` `-.->` `-.-` `==>` `===` with text, chains, `&`, nested `subgraph` with `direction`, `%%` comments; anything else is an error with its line and column) into the engine's graph form, with a JSON tab for what the text cannot say. An edit becomes a `patch` (with `shape`, `direction`, `strategy` and `configure` requests) on the snapshot the page holds, so boxes the edit did not touch keep their place; a full `import` only for the first render, a difference no patch carries, or a refused patch; answers overtaken by a newer edit are never drawn. Options: layered, organic or octilinear, direction, closing and opening subgraphs by their control; export as SVG with the viewer's `sceneToSvg`; a link that holds the text and the options in the URL fragment. Examples are synthetic. Checked by `flowchart.test.mjs`, `live.test.mjs` (the same graph as text and as JSON gives the same drawing; the patch path; stale answers), `share.test.mjs`, `smoke.mjs` and the browser walk (typing, an error, a shared link). The page states no figure and no claim of speed.
- **Cypher `CREATE` patterns as a graph literal: the operation `cypherGraph`, and a Cypher tab on the try-it page (#988, provisional).** `{op: "cypherGraph", text, containment?}` (cargo feature `query`, stateless, no session; `arqlet_query_cypher::graph_literal`, `arqlet_query_json::cypher_graph`) reads `CREATE` patterns whose property values are literals and answers the parts of an `import`: `graph`, `edgeLabels` and `content`. A node's id is its `id` property, else its variable, else a generated `n1`, `n2`, … (stable over the text); its first label is the kind, `label` (else `name`) the label, the other properties the payload. A relationship's type is the edge kind, its `label` property the edge label, its direction is kept, and parallel edges and self-loops are allowed. `[:CONTAINS]` (another name with `containment`) puts the member in the container as its `parentId`. A node with two containers, a containment cycle, and a repeated id or variable with other labels or properties are refused naming the nodes. `MATCH`, `MERGE`, `SET`, `DELETE`, `REMOVE`, `RETURN`, parameters and expressions beyond literals are refused by name with `line`, `column` and `offset`; nothing runs against a session. The same graph as `CREATE` text and as JSON gives the same import. The try-it page (`apps/demo/tryit.html`) has a Cypher tab beside Text and JSON, read by the engine in the page; the link carries it. Measured: the demo module is 16,594,891 bytes against its budget of 18,000,000.
- **Call graphs, static form: back edges marked and calls as wide as their count (#1003, provisional).** `options.markBackEdges` (off by default, omitted) adds `back: true` to scene routes that run against the flow of their area (the back edge of a cycle, a recursion) and to self-loops; boxes and routes do not move. The viewer preset `callGraph` draws them dashed in the accent colour, and a new edge style property `widthBy: 'weight'` sets the width from the route's weight on a logarithmic scale. Lanes by a field, fork and join bars and a rank from time are not built yet. Default drawings are unchanged. Tests `crates/runtime/tests/call_graph.rs`, `packages/viewer/style.test.mjs`, parity requests `import markBackEdges`, `scene markBackEdges`.
- Demo page, section `diagram-types`, beat 1 (call graph, provisional): each function is a box with rows for its parameters with types, its namespace, sync or async and the calls it receives (`nodeRows`; async functions have their own kind and a blue border), the call counts are engine edge labels with anchors, the self-call has clearance (`selfLoopClearance`) and the graph is laid out top to bottom, so it fills the stage better. Namespaces are a row, not containers: as containers the same graph drew 29 bends against 21 and nearly twice the area (0 crossings both). The data (`apps/demo/data/diagram-types.json`) carries `module`, `params`, `async` and `calls` per function; the smoke test checks them against the request's rows and the scene. The viewer's edge style has a provisional property `count: 'none'` that leaves out the count text the viewer writes at the middle of a weighted route, for a host that labels the calls itself.
- Demo page: a new section 13, `diagram-types` (#1003, #1008, #1006, provisional), before the explorer. Three beats on small invented data (`apps/demo/data/diagram-types.json`, three graphs in one file): a call graph with `markBackEdges` and the preset `callGraph` (back calls dashed, calls as wide as their count), a rule dependency graph with the preset `ruleDependencies` and the findings overlay (two Cypher queries on the snapshot give a conflict and a rule that checks nothing), and a cause-effect graph with `layerHints`, a constraint bracket and its decision table below the drawing. The page lays presets, findings and brackets over the engine's scene (`apps/demo/diagrams.js`); no layout changes. Tour requests can name one graph of such a file (`{"$ref": "graph.graphs.calls"}`). Smoke checks routes, back edges, findings and the table against the graph; the scroll walk checks that each beat draws its preset.
- **Call graphs: the marked scene is identical for any thread count (#1003, provisional).** A test shows that a call graph with `markBackEdges` gives the same scene for one and four threads, and a rule-dependency fixture with marked back edges is added to the viewer fixtures.
- **Cause-effect: order from a field, hover coupling, a measurement (#1006, provisional).** `causeEffectOptions(graph, {orderBy: 'field'})` adds `orderHints` that put the causes, and the effects, in the order of a node field (the engine alone does not keep the input order of a layer). `hoverCoupling(scene, model, show)` is an `onHover` for `renderDecisionTable` that lights the hovered column's path or row in the drawing; the demo page uses it. `benchmarks/cause-effect-1006.mjs` and `benchmarks/results/cause-effect-1006-20261224.md` measure 12 causes, 8 gates and 6 effects over 20 seeds. Viewer and demo only; the engine and the default output are unchanged.
- **Cause-effect graphs in `@arqlet/viewer` (#1006 part a, provisional).** `STYLE_PRESETS.causeEffect` and `@arqlet/viewer/cause-effect.js`: `causeEffectOptions` (causes first, effects last through `layerHints`), `constraintEdges` (dashed constraint brackets laid over a finished scene; the flow routes stay the same objects), `decisionTable` and `renderDecisionTable` (a host-given table with gaps and conflicts marked by findings kinds, hover callbacks) and `combinationOverlay` (a column's path through the findings overlay). No engine change; the default output is unchanged. Not built: evaluation (part b), a stable order from a field, a negation circle marker.
- **Cause-effect: negated edges end in a circle (#1006, provisional).** `STYLE_PRESETS.causeEffect` gives the `negated` edge kind `arrowHead: 'circle'`, so the negation marker sits at the gate end in SVG and on the GPU path. Style only; the layout is unchanged.
- Demo page, section `diagram-types`: a fourth beat, a state machine (#1007, provisional). An order lifecycle made up for the page (`apps/demo/data/diagram-types.json`, fourth graph `state-machine` with the texts of its states and transitions) with SysML v2 names: entry, do and exit as rows, transitions as `trigger [guard] / effect`, a state with two regions drawn as parallel bands, a cycle, a self-transition, history nodes, a decision, a merge, a fork and a join. The options come from the viewer's `state-machine.js`; the preset `stateMachine` draws the pseudostates, the ring of the final state and the back transitions (dashed, `markBackEdges`). The limits are named: no folding of entry, do and exit (#1150), no rows for composite states and no diagnostics on decisions (#1161), no profile package (#1154), no matrix or coverage (#1007, part b). Smoke checks routes, back transitions, bands and labels; the scroll walk checks the drawing.
- **Notation profiles: the format and the profile `state-machine` (ADR 0061, #1154, #1007, provisional).** New unpublished package `packages/profiles` (`@arqlet/profiles`): a profile is JSON data (kind vocabulary, engine options, style sheet); `validateProfile` refuses unknown keys with their path and a version above 1; `applyProfile(graph, profile, {model, overrides})` returns the import request for `dispatch` and the style sheet, overrides win per key. The profile `state-machine` gives the request of `stateMachineOptions` and the style of `STYLE_PRESETS.stateMachine`; a host's own profile needs no engine change. No engine, crate or default changes.
- **State machines in `@arqlet/viewer` (#1007 part a, provisional).** `STYLE_PRESETS.stateMachine` and `@arqlet/viewer/state-machine.js` (SysML v2 names: `state`, owned entry, do and exit actions, transitions with trigger, guard and effect; initial, final, decision, merge, fork, join, history): `stateMachineOptions(graph, model)` derives the import options (sizes of the pseudostates, `entry / do / exit` as the `nodeRows` of leaf states, `trigger [guard] / effect` as `edgeLabels`, `region` containers as `swimlanes`, initial first and final last through `layerHints`, `markBackEdges`); `pseudostate(kind)`, `transitionLabel`, `stateRows`. Viewer: the style property `ring` (a second disc inside a circle node: the ringed final state; SVG and GPU buffers). Engine, one small generic change: under `layerHints`, a cycle is now broken where it is entered (the next node is one that an already ranked node links to, else the first in id order as before), so the back edges of a state machine are the ones that close a cycle from its initial node. The default output is unchanged. Known limit: the scene's route diagnostics (`conflicts`) test a diamond by its box, so routes that end on the outline of a decision or merge node are listed although the published metrics find no line-node hit. Not built: entry, do and exit rows on composite states, folding of the rows (#1150), the profile package (#1154), evaluation (part b), the state-event matrix.
- **Findings overlay: labels do not overlap (#1008, provisional).** A finding's label that would meet another label (of the scene or of another finding) moves down by its height until it is free; nothing else moves. The `ruleDependencies` preset has no `edge[back]` rule on purpose: with `markBackEdges` exactly the `writes` edges are marked (the fields sit left of the rules), and the preset colours them by kind; a test pins both.
- **Rule dependency graph: a findings overlay and the `ruleDependencies` preset in `@arqlet/viewer` (#1008, provisional).** `findingsOverlay(scene, findings, {base})` lays findings `{kind, elements, text}` (conflicts red and labelled at their edges, unchecked elements grey, cycle edges dashed) over a drawing as a style sheet with one rule per named element plus labels; the layout stays byte-identical and SVG and GPU layers mark exactly the named elements. It knows no rule semantics, so other analyses can use it. `STYLE_PRESETS.ruleDependencies` styles rules, business objects with fields and the edge kinds `reads` and `writes`. The default output is unchanged. Not built: findings bound to a Cypher result set (example queries are in the viewer README) and the analysis crate.
- **The WASM module is 7 % smaller: a shared stable sort (#1012, provisional).** The query-enabled engine module (`wasm-size` profile) goes from 16.50 to 15.34 MB raw (gzip 4.18 to 4.01 MB) with unchanged answers and layout time. `arqlet_model::StableSort` (`stable_sort`, `stable_sort_by`, `stable_sort_by_key`) replaces the standard stable sorts at the call sites of the engine crates: on `wasm32` one non-generic merge sort over an index permutation instead of 761 instantiations of the standard sort; on other targets it calls the standard sort, so native output is unchanged. The size is broken down by crate and kind of code, with the levers tried (`opt-level = "z"`: -15 % but 33 % slower; post-link `wasm-opt -Oz`: -19 % raw but +9 % gzip, optional and not built in; `panic = "abort"`: no effect) in `benchmarks/results/wasm-size-1012-20261221.md`. The demo's size budget (`apps/demo/figures.json`) is back from 18 to 16.9 MB.
- **Compact sessions: the path a request takes is reported and pinned per shape (#1035, provisional).** A request with `"reportPath": true` is answered with `pathTaken`: `{"path": "byKey"}`, `{"path": "plain", "why": "..."}` (the plain whole graph is made; the reason names the shape, for example `not deferred`, `new edge: id repeated or existing`, `rows with display fields`, `export`) or `{"path": "flat"}` on a session that is not compact. The field is opt in and the answers are otherwise unchanged, for any `threads`. `crates/runtime/tests/compact_paths.rs` runs a table of patch shapes and reads on a compact session and asserts each path and reason (reverting the #1034 fix for label-only patches fails the rows `label only, localPatch` and `kind only, localPatch`), its helper refuses a "compact" test on a session that imported flat, the compact delta bench has a gate (`gate_the_cost_of_a_shape_does_not_grow_with_n`: allocator bytes a request at 20,000 and 200,000 nodes, a shape that grows by more than 3 fails), and `tools/platform-parity.mjs` compares the report between native, WASM and Node.
- **Drawing the nets of `trunks` costs less, with the same output (#1036, provisional).** The way the guard and the choice of a trunk judge a candidate (does it cross, enter a node or share a line with an edge outside the net) was asked of the whole line for every candidate trunk of every member, and again by the guard. Each answer is a sum or an "any" over the line's segments, so a segment is now asked once per net (the rest of a member's route is the same segment in every candidate), and the node list is passed in a flat list with the box test first. Output is byte-identical (snapshot hashes of the 15 views at limit 100 and `synthetic-2k` at views 300 and 1000, with `trunks` off, `sourcePort`, `targetPort` and `ports`). The measured cost, and where the rest of it goes (the second routing pass that the nets' shared lines trigger), is in `benchmarks/results/trunks-cheap-1036-20261223.md`.
- **One label per bundle of parallel edges, and labels switched on without moving the drawing (#1040, provisional).** `options.bundleLabels` (off by default, omitted from output) places one label per bundle of drawn edges with the same source, target and kind instead of one per edge; the scene's label has `edges`, the ids it stands for (the opposite direction and other kinds are their own bundles). `configure` with `options: {keepBoxes: true, edgeLabels?, bundleLabels?}` places the labels in the free space of the drawing as it is: every box, port and route keeps its place, other keys and invalid sizes are refused with the reason. Default drawings are unchanged. Tests `crates/runtime/tests/bundle_labels.rs`, parity requests `import bundleLabels` and `configure labels keepBoxes`.
- **README: a first screen, a quick start for three hosts and an honest status (#1041).** Two sentences on what Arqlet is, one picture per layout strategy (layered, tree, radial, organic, octilinear) made by the engine with dataset and options stated under each, how to build and open the demo and try-it pages locally, a five-line quick start for the browser (`arqlet`), Node (`@arqlet/node`) and Rust (`arqlet` crate; each snippet was run against the published 0.20.0 packages), and a status split into provisional and tested guarantees. `tools/readme-examples.mjs` draws the five strategy images too (`python3 benchmarks/generate.py && cargo build --release -p arqlet-runtime --bins && node tools/readme-examples.mjs` makes every README image; byte-identical on a second run); `docs/assets/examples/cloud-architecture.svg` is redrawn (it had drifted from the engine since `borderOrderByPeers` became the default in 0.20.0).
- **Overview edge routes: lines that keep clear of the discs and boxes in the way (#1042, provisional, opt-in).** With `options.edgeRoutes: "detour"` the overview answer carries `routes`: one polyline per drawn edge (`routes.edges`, columns `starts` and `points`, from the source's centre to the target's centre, so the logical direction is kept) and one per reference (`routes.references`, from the reference to its node). A route is the shortest path of straight pieces that stays `routes.margin` clear of every disc or box that is not an end of the edge nor holds one; a container's disc is one obstacle, the containers around an end are not. `routes.routing` names the routing (`detour`) and `routes.blocked` counts the routes that still touch a shape (an end inside an overlapping sibling), 0 when all are clear. A self-loop is a small loop inside its shape; parallel and opposite edges share one route. The default (`"none"`, omitted) is byte for byte as before, and a `positionsOnly` request with the option is answered whole. Crossings between routes are measured, not minimised (`benchmarks/results/overview-routes-20261221.md`). Tests `overview_routes::`, cases in `tools/platform-parity.mjs`.
- **Compact sessions: the first read after a base has a 2.4 times lower peak (#1044, provisional).** `CompactIndex::order` collects the ids of the base into one byte buffer instead of a `String` per node and edge, finishes the nodes before it starts the edges, and sorts the positions. At 200,000 nodes (400,000 edges) the allocator peak above the held bytes falls from 40.7 to 17.0 MB, at 800,000 from 164.6 to 68.0 MB; allocator calls fall by a quarter; the first read costs 6 to 14 % more instructions (within the 20 % bound), later reads and all answers are unchanged. The compact delta bench now reports allocator bytes, peak and calls of the first read (`first_read_peak_above`, `first_read_allocated`, `first_read_calls`). Figures and load: `benchmarks/results/compact-first-read-1044-20261221.md`.
- **Removals (`removeNodes`, `removeEdges`) in a deferred-write session are applied in place, order-preserving (#1046, provisional).** A `layout: "defer"` write that only removes took the copying path: a copy of the edge list, the structure built again, 695 MB and 9.1M allocator calls at 1M nodes and 2.2M edges. Now, where nothing but the session holds the snapshot and the view has no communities, the edge and node lists, the positional index (`parent`, `container`, `ends`), the lookups of ids (`Table::renumber_removed`, a slot renumbered or marked gone) and the counts of the patch cache are compacted and renumbered where they stand; a subtree goes with its container, an edge at a removed node with it, and a container that loses its last child becomes a leaf. The order of the lists is kept, so every answer, snapshot, scene, row and content is byte-identical to the copying path (twin tests with removals mixed with additions, changes, payloads and refusals; the digests of every answer and of the state after the layout are equal at 180k and 1M nodes). Measured with `crates/runtime/examples/inplace_unbounded_528.rs` (mode `removals`, flat session, `--profile fast`): at 1M nodes and 2.2M edges `removeEdges` of 10 edges 695 MB, 9.1M calls and 4 010 Minstr down to 28 MB, 0.31M and 514 (the answer's own allocation: the removal allocates nothing the size of the graph), `removeNodes` of 10 leaves 966 MB and 5 544 Minstr down to 28 MB and 1 063, of a subtree 966 MB and 5 548 down to 28 MB and 1 308; at 180k nodes and 400k edges 124 MB and 731 Minstr down to 3.9 MB and 89 (`benchmarks/results/inplace-removals-1046-20261222.md`). The passes over the lists remain (O(E) and O(N) moves, no allocation). Left to the copying path: a view with communities (the copying path makes them again; measured, not cheap), a container above `communities` members that the removal touches, a removal in one patch with an addition, a change or a membership, ids that are not there, graphs with ports, edge ports or buses, and a held snapshot.
- **`uncrossTracks` costs less at import, second step (#1048, provisional).** The candidates of the track exchange are walked without a clone each, the crossings of a candidate segment with the other routes are found in per-orientation sorted lists, counted per segment state and stopped at the old total, and the check of a pair validates the drawing once for both routes (`arqlet_scene::metrics::route_conflicts_replaced`). The output is byte-identical (hash of the import answer on the 15 fingerprint views, threads 1 and 4, option on and off); the option stays off. Instructions with the option on against off: workflow-dag from 2.4x to 1.8x, synthetic-2k from 1.9x to 1.5x, deployment-cluster from 1.31x to 1.16x; the target of 1.2x is met on 13 of 15 views, not on workflow-dag and synthetic-2k. Before and after in `benchmarks/results/uncross-tracks-cost-1048b-20261222.md`.
- **`uncrossTracks` costs less at import (#1048, provisional).** The track exchange counts the crossings of its candidates per segment (reused and cached), stops counting a pair's own crossings past the old number, and checks both routes of a pair with one validation (`arqlet_scene::metrics::route_conflicts_of`). The output is byte-identical (hash of the import answer on the 15 fingerprint views, threads 1 and 4, option on and off); the option stays off. Instructions of an import with the option on against off: workflow-dag from 12.8x to 2.4x, synthetic-2k from 10.1x to 1.9x, deployment-cluster from 2.7x to 1.3x; the 20 percent target is met on 11 of 15 views. `crates/runtime/examples/uncross_tracks_cost.rs` measures it; before and after in `benchmarks/results/uncross-tracks-cost-1048-20261222.md`.
- **`uncrossTracks` is on by default: the default drawing changes** (#1048, provisional). After single pass built its routes, two crossing routes that share an end node are tried with the track coordinates of up to three pairs of their parallel segments exchanged; an exchange is kept only when crossings fall and no line-node hit, shared line, near-node segment, near-parallel run or bend rises. On the 15 fingerprint views (limit 100) the crossings go from 3186 to 3145, the shared-endpoint crossings from 333 to 309 and the bends from 3895 to 3893, with 0 line-node hits and 0 geometry issues; no view is worse in crossings, bends or hits (4 views change: deployment-cluster, org-chart, synthetic-2k, workflow-dag, and layerweave-code at its local size). The option is omitted when on and written as `false` when off, which gives the 0.20 drawing; a snapshot without the field means on (a snapshot of an earlier engine is refused as before, so a host imports again). New default fingerprints: `benchmarks/results/fingerprints-20261222-default-0.21-uncross-tracks.jsonl`; `uncrossTracks: false` is `fingerprints-20261222-uncross-tracks-false-0.21.jsonl` and equals the 0.20.0 file. Quality table: `benchmarks/results/away-crossings-default-20261222.md`. Default output changed.
- **`uncrossTracks` no longer slants a route that has two collinear segments in a row (#1048, provisional).** A route that was not simplified (a first segment followed by another of the same axis) could get its second segment exchanged, which moved the shared point and left a slanted first segment. A segment next to one of its own axis is not exchanged now. The 15 fingerprint views and the gate numbers are unchanged; found by `local_patch_plain::random_plain_streams_pass_the_gates_or_decline_to_the_default` (seed 4, step 9) once the option was on by default.
- Demo page: three read beats end the section `drill-down` (details of one node, peek into a folded group, reveal of a hidden node; all provisional), the liquid bridges of `lenses` are the default on load (the toggle still switches to the rounded routes and the bundled strands), and a new last section, `galaxy` (#1058, provisional), draws the WebGL galaxy overview with a camera tour (orbit, zoom and travel) that is a function of the scroll position; with reduced motion there is no orbit and no motion, without WebGL a static SVG overview is drawn. The walk checks the new beats, the camera and the fallback.
- **Demo page: the Wikidata explorer of draft #706, taken over onto `main` (#1058, ADR 0047 section 9.4, provisional).** `apps/demo/explorer.js` and its model, style and data (`explorer-model.js`, `explorer-style.js`, `explorer.json`; the 200-node, 506-edge Wikidata extract and the years sidecar with their records in `datasets.json`, CC0, and the fetch script and query texts), four views (network with eight aspects, lineages as metro lines, five lenses with multiple membership, a partial graph around one person) in the page's one engine worker (`engine-host.js`). Rebuilt on the closed engine issues: the extract's own `auto` direction is sent (#720), `appearance.openEnds` takes the level `"all"` (stubs are greyed nodes of the scene), the organic drawing is not offered (#722, #724), and aspects stay `filter` changes because `overlayAdd` (#1037) did not finish on the compact view (see ADR 0047 9.9; the smoke test checks it on a view whose hidden keep their room). The viewer's `bindNavigation` takes the options of the branch (`wheel: 'modifier'`, `limits`, `keys`, `gestures`, `skip`). Checked by `explorer-smoke.mjs` (in `smoke.mjs`) and `explorer-walk.mjs` (in the browser walk).
- **Demo page as one scrolling page (#1058, ADR 0047 section 9, provisional).** `apps/demo/`: the seven tour steps are scroll sections with two to three beats each (a caption, the drawing it shows, the requests it needs; `tour.json` carries `beats`), a static metro map at the top and the Wikidata explorer as the last section; the step buttons are gone. The graphic sits in a sticky stage and its camera is an SVG `viewBox` that is a pure function of the scroll position (`scroll.js`, tested by `scroll.test.mjs`): a beat settles after about 150 ms with a 10 % hysteresis, so a fast scroll sends no request, requests fire at beats and are cached by request, an answer is drawn only if its beat is still current, sessions open when a section is one screen away and close two screens away. Fragments `#import`, `#edit`, `#lenses`, `#drill-down`, `#query`, `#lens-expression`, `#partial`, `#explorer`, `#top`; a skip list, previous and next beat buttons, a focusable graphic (Escape returns to the heading), and `prefers-reduced-motion` (no interpolation, cross-fades are cuts, the stage is not pinned). The partial-graph section draws the engine's scene with open ends instead of the ring drawing. Checked by `smoke.mjs` (each beat's indices and named nodes) and the browser walk (`scroll-walk.mjs`, a normal and a reduced-motion pass). Overview routes (#1042) and edge labels per bundle (#1040) are not built yet and have marked hooks; the figures and datasets rules of ADR 0047 sections 3 and 5 hold.
- **The demo page has its visual language (#1058, ADR 0047 section 9.8, provisional).** The sections alternate light and dark (the visitor's choice decides which tone the first has) with a hairline grid, "+" markers, very large type and a gradient of the page's own; each section's drawing uses a style sheet of `@arqlet/viewer` (`signal` on light, `volt` or `tide` on dark, the monochrome pair as a line drawing with only the query's hits bright). Between two beats of the edit and partial sections the drawing is an intermediate scene of `sceneTransition`, a pure function of the scroll position (a cut with `prefers-reduced-motion`). The overview sections draw the engine's routes (`edgeRoutes: "detour"`, #1042) and the explorer asks for one label per bundle (`bundleLabels`, #1040). The edit and partial sections prefetch the answer of their second beat, so a transition has both ends. Contrast is tested for every sheet and in the browser walk.
- **A scene transition keeps the order of the drawing it comes from (side change, #1064).** The frames of `sceneTransition` listed their nodes by depth, which changed the order in which a multicolour sheet gives containers their colours: a container changed colour at the start of a glide. The order of `from` comes first, then the entering nodes; the depth order stays only where a node changed its parent.
- **Routes no longer loop back between two close nodes whose ports face each other (#1062, fix).** When the ports of one edge face each other on opposite sides and the gap between them is smaller than the two stubs (20 units each), the departure point lay beyond the arrival point and the route made a small rectangular loop, as on the try-it page's organic examples (`network` 8 of 12 routes, `lines` 4 of 9, `services` 2 of 8, `loops` 1 of 7, a triangle 1 of 3). Both stubs now end halfway between the ports: a straight route when they are aligned, a simple Z otherwise (`facing_stubs`, in the orthogonal routes of `route_from_ports` and in `channel_ends`). Test `crates/runtime/tests/route_loops.rs` (no route runs back on itself or crosses itself, no line-node hit, source to target; fixtures `examples/fixtures/loops/`), parity cases in `tools/platform-parity.mjs`.
- **`sceneTransition(from, to, options)` in `@arqlet/viewer/scene-transition.js`: a transition between two scenes as a pure function of `t` (#1064, provisional; ADR 0047 section 9.8).** `at(t)` is an ordinary scene that `renderSvg` and `sceneToSvg` draw unchanged: nodes, containers and routes are matched by id; entering children grow out of (leaving ones fold into) the box of their nearest visible ancestor in the other scene, with an `opacity` field that follows the growth; edges are straight segments between the moving boxes (or interpolated points, `routes: "interpolate"`) and the engine's own routes at `t = 0` and `t = 1`; direction and aggregates are kept. No clock and no state. `align` (`"shared"` by default, `{anchor: id}`, `"none"`) fits `to` onto `from` by a translation and one uniform scale (least squares over the shared leaves' centres, centroid fallback), so `at(1)` is the aligned `to` (`.to`, `.transform`). `renderSvg` does not read `opacity` yet. No engine change.
- **Viewer: theme sheets, line drawing, highlight and dim, labels by drawn size (#1065, provisional).** `@arqlet/viewer/style.js` gets the monochrome sheets `MONO_LIGHT` and `MONO_DARK`, `themeSheet` (a sheet from `surface`, `ink`, `accent`, `highlight` and optional gradients), two candidate colour sheets `CANDIDATE_SHEETS.tide` and `.clay` for the owner to choose from, `sheetFromCss` (colours from `--arqlet-*` custom properties, mode as an option) and `contrastRatio` (the tests keep every built-in sheet at 4.5:1 for text). `renderSvg` and `sceneToSvg` draw `lineDrawing` (no fills, non-scaling hairlines), `highlight` ids with the sheet's `dimOpacity`, `labels: {minSize}` (texts below a drawn size are left out) and the `opacity` of the frames of `sceneTransition`; `sceneToSvg` takes `background: true` for the sheet's surface. The default drawing is byte-identical (golden files unchanged); the GPU layers do not read the new options.
- **Overview routes: a cheaper visibility test (#1067, provisional).** In `options.edgeRoutes: "detour"` the visibility search of a route tests the disc that blocked the last segment first. Routes are byte-identical (hashes in `crates/runtime/tests/overview_routes.rs`), allocations are unchanged, and on code-index-600, code-index-3000 and overview-10000 the instructions of the routed request fall by 23 to 30 %. A uniform grid over the obstacles was tried and dropped: it added allocations and no measurable gain. The cost that remains is the pairs of corners the search expands (`benchmarks/results/overview-obstacle-index-1067-20261222.md`).
- **Viewer: the multicolour sheets `CANDIDATE_SHEETS.volt` (dark, violet to lime, with glow) and `.signal` (light, cobalt to vermilion), each also as `voltBold` and `signalBold` (#1071, provisional; ADR 0047 section 9.8).** A sheet's page tokens gain `groups` (each container takes the next colour and its leaves follow it, in order of first appearance; container frames and highlighted nodes are drawn in it, ports in the ink), `edge` (highlighted routes and arrowheads), `strokes` `{frame, node, route}` (bold: 4, 4, 3.5), `glow` (a soft SVG filter in `defs`, id `<idPrefix>-glow`, on highlighted nodes and routes) and `labelWeight`; `themeSheet` takes them, `renderSvg` and `sceneToSvg` draw them. Without them, and in every existing sheet, the drawing is byte-identical. `signal`'s teal is `#00a18a` (not `#00a38c`) to keep 3:1 against its surface. No engine change.
- **Ports and tracks after routing, behind four options (#1072, provisional, off by default).** `orderPortsByApproach` exchanges two ports of one node side whose routes cross at the node, `spreadPorts` moves ports closer than 10 units apart, `alignPorts` moves a port to the track of its route when the route steps a few units sideways right before it (two bends less per jog), and `separateTracks` moves tracks of different routes that run side by side closer than 8 units apart. Each change is kept only when crossings, line-node hits and bends do not rise. On the 15 fingerprint views with all four: crossings 3186 to 3145, bends 3895 to 3569, close port pairs 994 to 512, near-parallel runs 1605 to 1052, 0 line-node hits; on `bpmn-pools` bends 59 to 51, close pairs 10 to 2, runs 15 to 9. The shared metrics gain `closePortPairs`, `nearParallelRuns` and `portJogs`, and `benchmarks/eval/ports-tracks-gate.mjs` reports them. Test `crates/runtime/tests/port_tracks.rs`, parity cases in `tools/platform-parity.mjs`. The default output is unchanged.
- **`overlayAdd` of many edges finishes (#1078).** Showing every edge of a compact view (edges hidden with their room taken) spent its time in the nudge that separates routes sharing a line: each candidate move was compared with all routes whose bounds met its own, and those with each other. A candidate is now compared only with the routes that can share a line with it, and only with it (`shared_with_first`). The answers are the same (the same moves, the same refusals at the same step counts); only the time changes: 900 edges on 300 symbols took 230 s on a loaded machine and take about 1 s. The work budget still counts a nudge by routes per pair, not by candidates, so a very large view can take long before it declines.
- **`memory` of a Node session says its write mode (#1081, provisional).** The answer of a session of `@arqlet/node` carries `writes` (`"copy"`, the default, or `"inPlace"`). After deferred writes the two modes hold different forms (a `copy` session keeps the whole graph as chunks and the content's id tables and no patch cache, because it builds beside the published revision), so `parts` differ from `layout-command --sessions`, which always edits in place; a session opened with `writes: 'inPlace'` answers what `layout-command` answers, byte for byte apart from the heap counters and `writes`. Cause named, no counting changed; no layout code touched, layouts unchanged. Tests `packages/node/memory-parity.test.mjs`, `tools/platform-parity.mjs --node` (memory right after in-place writes with additions and removals).
- **Overview detour routes: 43 to 47 % fewer instructions, byte-identical routes (#1082, provisional).** The router (`options.edgeRoutes: "detour"`) keeps one visibility graph per route across its rounds: a pair of corners found blocked stays blocked when discs are added (a pair found clear is tested only against the discs added since), and corners that lie inside another disc, which no segment can reach, are never expanded. The routes are byte-identical (hashes unchanged on code-index-600, code-index-3000 with and without a node budget, and overview-10000); instructions on code-index-3000 go from 16.10 G to 8.73 G, at the price of more allocated bytes (the pair table). Measurements and the profile: `benchmarks/results/overview-routes-sweep-1082-20261222.md`.
- **`simulate {action: "rest"}` accepts straight routing (#1086, provisional).** The refusal `straightRouting` is gone: on the seeded chain-and-chord ladders of 100, 200, 400 and 500 boxes the finish leaves 0 lines through nodes (it left 1, 3, 108 and 293). Three causes, found by measurement: the repair resolved the ports without the flow-side rule while the routes of straight edges used it (a view without a ranked area now keeps `layeredConstruction` off in the result of `rest`, which changes no placement); the repair of an area above the dense bound had the 1,500-scan budget of the scalable placement although a held warm start runs no refinement (`organicWarmStart` with `scalableStress` has the full budget; default and fingerprints unchanged, both are opt-in); and a dense frame was too much for one-node moves, so with straight routes the finish first pushes the boxes off the lines (`arqlet_layout::simulation::clear_lines`), repairs with `directedRepair` (a move that leaves equally many conflicts but crosses fewer edges wins) and takes up to 12 passes. Orthogonal routes are unchanged. Crossings are still above organic import's from 300 boxes (the simulation's own are); measured in `benchmarks/results/simulate-20261222-straight.md`.
- **Octilinear drawings without slanted segments (#1088, provisional).** In an area laid out with the `octilinear` strategy, a port whose edge runs horizontally, vertically or at 45 degrees between the centres of its two boxes lies where that line leaves the side (the other ports of the side take the free places nearest to theirs), so a straight edge keeps its angle instead of fanning into the station; a detour around a node has its slanted segments made 45 degree ones. New metric `slantedSegments` in the shared metrics (segments not at a multiple of 45 degrees, within 0.01 units; set only for a drawing with an octilinear area, omitted when zero): on the demo's metro map (doctoral lineages, `octilinearRefine`) 14 to 0, on `metro-map` 8 to 0, on `vehicle-metro` 10 to 0. A link that the refinement leaves off the lattice (or no refinement) is still drawn straight and counted. Other strategies are unchanged.
- **Demo page: the owner's review of the scrolling page (#1089, ADR 0047 section 9.10, provisional).** Edges stay orthogonal while a transition moves: `sceneTransition` takes `routes: "orthogonal"` in `packages/viewer` (interpolated points where both routes have as many and every segment runs the same way in both, otherwise one two-bend horizontal and vertical route between the moving boxes; never a diagonal; types, README and tests), and the page uses it. Every beat has more scroll distance (130 vh instead of 75 vh; the hold and the window of the transition are fractions of the beat, so the caption still sits beside a complete drawing). The packed overviews (lenses, drill-down, lens expression) draw the engine's `detour` routes with rounded corners (`apps/demo/round.js`; the engine has no option for smoothed routes), thicker, in the colour of the disc they start at, and under the discs. Checked in the browser walk (no diagonal in a frame, the order, colours and width of the overview routes).
- **Demo page: the hero is the shared object, and the overview with `expand` is back (#1089, ADR 0047 section 9.10, provisional).** The first section draws `arqlet-object` instead of the Wikidata metro map: the engine lays it out when the page is built (layered, because the object has groups and no buses) and the viewer draws it once in each of the two sheets of the section, one for each tone. The camera zooms into the group Orders. The code-index overview with a small budget and one container opened is a third beat of `lenses`. The Wikidata extract stays as the data of the explorer.
- **Demo page: one graph that changes through the sections (#1089, ADR 0047 section 9.8 item 1, provisional).** A new hand-authored dataset `arqlet-object` (49 nodes, 74 edges, three levels of nesting, cycles, a self-loop and parallel edges; our own licence, record in `apps/demo/datasets.json`) is the data of `import`, a new `strategies` section (the same graph drawn layered, organic and octilinear, with a glide between them), `edit`, `query` and `drill-down` (the groups fold into boxes and one opens again), so one object transforms down the page. The page cuts to the larger datasets of `lenses`, `lens-expression` and `partial` after folding. The tour's `graph` reference takes `with` and `omit` for the options of one drawing. The old overview drill-down on the code index is no longer on the page.
- **Local patches: the work budget counts what the nudge costs (#1092, provisional).** The nudge that separates routes sharing a line charged the budget one step per touched route per call; a step stands for about 8 ns, the nudge's own cost was 0.4 to 0.8 us per step, so `overlayAdd` of all `call` edges of a 3000-node code index ran 28 to 50 s before it declined at the budget. The nudge now charges per candidate check (`NUDGE_OPS_PER_STEP` elementary operations per step, 0.55 ns each), and the pairs of routes that share a line are charged when they are found (`STEPS_PER_SHARED_PAIR`, 26 steps, the sweep and the pairs of ids each checked against the budget). Patches that stay inside the budget are byte-identical; large inputs near the budget decline at another point (earlier where the pairs are many). Tests `crates/runtime/tests/overlay_1078.rs`, results `benchmarks/results/nudge-budget-1092-20261223.md`.
- **Ports away from the corners of their node side, behind the option `keepPortsOffCorners` (#1094, provisional, off by default).** A port closer than 22 units (the corner radius 12 plus a port gap of 10) to a corner of its side, on a side that has room for all its ports away from the corners, moves to 22 units from the corner (the ports behind it a gap of 10 further, only as far as needed), with the first segment of its route; a straight route between two such ports moves with both ends and stays straight. A move is kept only when it adds no crossing point, line-node hit, shared line, near-node segment, near-parallel run or bend. Runs last of the port and track passes. The shared metrics gain `cornerPorts` (omitted when zero). On the 15 fingerprint views (limit 100): corner ports 180 to 29, crossings 3186 to 3185, bends 3895 equal, 0 line-node hits; together with the four options of #1072 corner ports 280 to 35 (those options alone push ports towards the corners), crossings 3145 to 3142, bends 3569 equal. Test `crates/runtime/tests/port_corners.rs`, parity cases in `tools/platform-parity.mjs`, numbers in `benchmarks/results/corner-ports-1094-20261222.md`. The default output is unchanged.
- **Viewer: liquid bridges between neighbouring discs of an overview (#1097, provisional).** New module `@arqlet/viewer/liquid.js`: `bridge(a, b, count)` is the closed shape that joins two discs, two circle arcs and two cubic curves that leave both circles along their tangent, with a neck whose width grows with the square root of the number of connections up to a cap; there is none for discs far apart, overlapping or nested. `liquidPlan(overview)` makes one entry per connected pair (the count summed by edge weight, the direction kept): kind `bridge` for discs near each other with nothing in the way, kind `faint` for every other pair (the page draws a thin, faint line along the engine's `edgeRoutes: "detour"` route, or straight; no thick bands). The page's lenses section offers a toggle (default: the rounded routes) and draws the bridge with a gradient from the source colour to the target colour, no arrows. No engine change.
- **Demo page: `sideNodesByPeers` and `keepPortsOffCorners` on the object's layered drawings, and a new section, `grouping` (#1099, provisional).** On the object the two options take crossings from 131 to 89 and bends from 223 to 305 (0 line-node hits, corner ports 2 to 0; crossings rank before bends). `grouping` draws one flat graph without groups, grouped by the `groups` option and by `communities` (both provisional), with the boxes gliding between the drawings. `smoke.mjs` checks the new sections and 0 line-node hits on the layered scenes.
- Demo: the camera of a section stays on the beat's box for the first 0.6 of the beat (as the drawing at rest does) instead of moving toward the next beat's box from 0.35; at the middle of a caption it cropped wide drawings (`grouping`). The walk checks that every beat with `camera.all` shows all its boxes inside the stage.
- **Demo page: the object's layered drawings use the port and track options (#1099, provisional).** The hero and the import, edit, query and drill-down sections import `arqlet-object` with `alignPorts`, `orderPortsByApproach`, `spreadPorts`, `separateTracks` and `uncrossTracks`. On this graph they bring close port pairs from 70 to 19, near-parallel runs from 91 to 49 and bends from 239 to 223, with crossings unchanged. These are not defaults. The octilinear beat of `strategies` now says what it draws: groups on a metro-style lattice, links still at right angles (#1100).
- Metrics (#1099, provisional): a new count `frameJogs`, the jogs at a container's frame: a route with one end inside a container that steps sideways (a segment parallel to the frame, longer than 2 units) within 60 units of the frame, on either side of it, so its frame port and the next port are not on one line. Reported by `benchmarks/eval/ports-tracks-gate.mjs` next to the close port pairs and near-parallel runs; omitted when 0.
- Frame ports of containers (#1099, provisional, off by default, omitted when off): `orderFramePorts` exchanges the children of a rank of a container across its parent's flow so that the frame ports follow the other ends outside; the layout is made with and without and the exchanged one is kept only with no more crossings and no more bends (a second layout). `alignFramePorts` makes a route that steps within 60 units of a container's frame cross it straight after routing (the track or the port moves; no crossing may be added). On the 15 fingerprint views and the demo object no view gets more crossings or bends: crossings 3144 to 3139, bends 3567 to 3514 with both, jogs at the frame 703 to 669. Fixed frame ports on every side are not done. Tests `crates/runtime/tests/frame_ports.rs`, parity cases, [results](../../benchmarks/results/frame-ports-1099-20261223.md).
- **Side nodes of a container across the flow in its first and last rank, behind `sideNodesByPeers` (#1099, provisional, off by default).** In a container whose flow runs across its parent's (every group of the demo's object), the side nodes of the edges that enter or leave it stand in the first rank of the container (the last for leaving edges), as border nodes do, instead of the rank of their leaf; the inner leg becomes a long edge, and the ports along the frame are no longer spread by the inner rank. The layout is made with and without the option, and the one with the better published key is kept, the plain one when the first rank has more crossings. On the object: crossings 136 to 102 (shared-endpoint ones included), bends 239 to 311, length 93,500 to 123,554; on the 15 views the crossings do not rise (3186 to 3123), but bends rise where the first rank saves crossings (`activity-order` 79 to 140, `arqlet-pipeline` 76 to 96, `bpmn-pools` 59 to 62; total 3895 to 3973). Test `crates/runtime/tests/side_nodes.rs`, gate `benchmarks/eval/ports-tracks-gate.mjs --object`, numbers in `benchmarks/results/side-nodes-by-peers-1099-20261222.md`. The default output is unchanged.
- Demo: the octilinear beat of `strategies` uses `octilinearCompact` and `octilinearLinks` (#1100): the groups sit on a compact lattice and the links run at 45 degrees; the caption says so.
- **Octilinear links on dense nested views: chosen per area and per edge against the channel router (#1100, provisional, behind `octilinearLinks`).** The links of an octilinear area were all straight, so on dense views the crossings rose on 7 of 13 nested views (workflow-dag 681 to 901). They are now a choice: each area is tried straight and orthogonal, then each link is flipped alone, from the area's result and from every link straight (views of at most 150 such links), and a flip is kept when the whole drawing scores better by line-node hits, crossings, bends, then the conflict key (the detours of #1088 stay on while scoring). Ties keep the orthogonal route, so the crossings never exceed those of the same placement without the option. With both options on the 13 nested views the crossings are no worse than before on all 13 (workflow-dag 681 to 640, deployment-cluster 156 to 118, network-vlan 20 to 6) and the bends no worse on 12 (cloud-architecture 86 to 124, with 22 to 14 crossings); 0 line-node hits. Without the option nothing changes (`benchmarks/results/octilinear-dense-1100-20261222.md`).
- **Octilinear strategy on nested graphs: compact groups and links on the 45 degree grid (#1100, provisional, two options, off by default).** In an `octilinear` area with groups among its stations the lattice was one square cell the size of the largest group, so the groups lay far apart (the demo's object, 49 nodes in 6 groups: a drawing of 6654 x 6651, the leaf boxes 0.9 % of it). `octilinearCompact`: each lattice column is as wide as its widest box and each row as high as its highest, with the gap between neighbours (the cells keep their order; an area of nodes only keeps the square lattice). `octilinearLinks`: a link of an octilinear area with no routing style set is drawn straight between its ports, a slanted segment becomes a 45 degree and an axis-parallel part (also between nodes of different groups; the way round that crosses fewer of the routes drawn is taken), and a segment through a node is led round it at 45 degrees; without it such a link goes through the orthogonal router (0 diagonal segments of 361). On the object: area 44.3 to 6.7 million, fill 0.9 % to 5.8 %, crossings 135 to 129, bends 171 to 82, length 165,512 to 54,528, 0 hits and 0 geometry issues; on the other nested views with both options the crossings rise on 7 of 13 (workflow-dag 681 to 901) while the bends fall on all, so neither option is accepted as a default yet (`benchmarks/results/octilinear-nested-1100-20261222.md`). Without the options and in every other strategy the drawing is unchanged.
- **Viewer: soft group hulls for organic drawings (#1107, provisional).** New module `@arqlet/viewer/bubble-hulls.js`: `bubbleHulls({boxes, groups, guides?, options?})` returns one hull per group, a closed smooth outline (with holes where a non-member is surrounded) that encloses every member box with a margin, as SVG path data. Members far apart stay one connected hull: a narrow neck, found by a cheapest-path search over a grid that goes round the boxes of other groups and follows the routes between members, joins the pieces. The outline is a field over the members thresholded with marching squares, then blurred and corner-cut (our own derivation, no third-party code); boxes of other groups are avoided and the ones left inside are counted (`nonMembers`). The page's organic beat of `strategies` draws the groups as hulls in the sheet's group colours, under the edges and boxes, instead of frames (the layered beats keep theirs). No engine change. Hulls of unrelated groups do not overlap (the later hull gives way: its field is 0 inside an earlier outline and within `clearance` of other groups' boxes, necks avoid earlier hulls; new `hullOverlaps`, `polygonsOverlap`, option `clearance`), and `titlePlacements` puts the title of every hull, nested ones included, in free space at the top of its own hull without crossing another title or a box. In the demo each beat of `strategies` has a summary that matches its drawing.
- **Viewer: flowing edges, an animated direction without arrowheads (#1108, provisional).** New module `@arqlet/viewer/flow.js` (`flowAttributes`, `flowSpeed`, `dashPeriod`, `FLOW_CSS`) and a `renderSvg` option `flow` (`true` or `{speed, dash}`): each route is dashed and the dashes move from its source to its target, in place of the arrowhead; the speed grows with the edge weight and is capped at 60 units per second. Under `prefers-reduced-motion` (or `reducedMotion: true`) nothing moves: the dashes stand still and the arrowhead stays. The animation rules are embedded as a `<style>` element (a page with a strict content security policy adds `FLOW_CSS` to its own style sheet). Routes of a net are not animated. The demo page's lenses section uses it for the faint lines of the liquid style and for the bundled strands.
- **Viewer: hierarchical edge bundling for overviews (#1109, provisional).** New module `@arqlet/viewer/bundle.js`: `bundleEdges(overview, {beta})` makes one smooth path per edge, from the source disc up the container hierarchy to the lowest common ancestor and down to the target, as a uniform cubic B-spline through the discs' centres (a virtual root joins two roots), so edges that share ancestors share a strand; `beta` in [0, 1] is the strength (0 is a straight line, default 0.85). `bundlePath`, `treePath`, `straighten`, `splineSegments` and `segmentsPath` are the parts; the curve math is derived in the module, no third-party code. The page's lenses section has a third choice, Bundled, next to the rounded routes and the liquid bridges: strands in the colour of their source disc, 1.5 px, drawn under the discs. No engine change. A strand is cut where it leaves the source disc and enters the target disc (`trimSegments`, option `trim`, default on; `bundleEdges` reports `trimmed`), so it starts and ends on the discs' boundaries; a pair with edges both ways has one strand per direction, offset to opposite sides of the chord (`bothWays`, option `separation`).
- **Demo: curved edges in the organic beat of `strategies` (#1110, provisional).** The beat's request sets `defaultRouting: "curve"` (the engine's routing style is named `curve`, not `curved`; `curved` is refused). Measured with the engine's own metrics on the drawn routes of the shared object and three organic benchmark scenes: 0 line-node hits and 0 invalid routes in every case, crossings equal to or below those of straight routes (object 127 against 147; the three scenes 0 against 0, 21 against 22, 51 against 51), shorter than the engine's default organic routes. No engine change; the figures are recorded in the pull request.
- Demo page: the `swimlanes` section is back (#1115, provisional): an invented order process in pools and lanes, first as plain containers, then with the option `swimlanes` together with `sideNodesByPeers`, the shop's lanes drawn as stripes across the pool. A new beat of `strategies` shows the octilinear drawing again in the viewer's metro style (a provisional preset, thicker lines coloured by kind of edge), with no new layout. `smoke.mjs` and the walk check the stripes and the metro beat.
- **Swimlanes: collapsing a lane (#1115, provisional).** A `toggle` of a lane id of the `swimlanes` option (or of its box `membership:swimlanes/<lane>`) collapses the lane: its stripe stays in place with the same extent along the flow and holds one aggregate node, the edges of its members to other lanes become aggregated routes to it with weight and members in logical direction, and a second toggle opens the lane again. Several lanes can be collapsed; the state is `collapsedLanes`. Test `crates/runtime/tests/swimlanes.rs`, parity cases `toggle a lane, swimlanes`. Default output unchanged.
- **Swimlanes: the lanes of a pool as parallel stripes across the flow, behind `swimlanes` (#1115, provisional, off by default).** `swimlanes: {containers, kinds, order}` marks containers as lanes. In the view a lane is no container: the pool is one layered area whose nodes (of all lanes) are ranked together in one rank grid, each lane is a block in every order of the pool and a band across the flow, in the data's order or in `order[pool]`; the scene lists the stripes as `membershipLanes` with the pool as `area`, all with the pool's extent along the flow, not overlapping. The source graph keeps the lanes as containers; an edge that ends at a lane is refused; a local patch with lanes runs the full layout. On `bpmn-pools` (the demo's `order-process.json` is a copy): crossings 12 to 13, bends 59 to 45, length 14,449 to 11,264, area 1.94 to 3.39 million; 0 line-node hits, 0 geometry issues. Test `crates/runtime/tests/swimlanes.rs`, gate `benchmarks/eval/swimlanes-gate.mjs`, numbers in `benchmarks/results/swimlanes-1115-20261222.md`. The default output is unchanged.
- **`engineVersion` is exported; every release says whether the engine version moved** (#1130, provisional). `@arqlet/engine-client` (`engine.js`, and `engine-version.js`), `@arqlet/node` and `arqlet` export `engineVersion`, the value snapshot records carry (`ENGINE_VERSION`, not the package version), with hand-written types and a test against an exported snapshot; read it before an upgrade to know whether stored records are refused. The changelog of each release has the line `Engine version: unchanged` or `Engine version: x.y.z (records of earlier versions are refused)` (written by `tools/changelog.mjs`), and `tools/release-check.mjs` fails a release whose notes say `Default output changed.` without a raised `ENGINE_VERSION`, or a raised one without the line. The 0.21 release changes the default output (`uncrossTracks`, #1048), so it raises the engine version. Rust API and protocol: unchanged.
- **Viewer size report and budgets (#1131).** `packages/viewer/size-report.mjs` prints raw and gzip bytes per subpath entry and its static import closure (results: `benchmarks/results/viewer-size-1131-20261223.md`). `packages/viewer/size.test.mjs` checks that the optional style modules (hulls, bundling, liquid, findings, cause-effect, hover path) stay out of the closure of every other entry and holds a size budget for `svg.js`, `react-flow.js`, `scene-view.js` and `zoom-viewer.js`. No API moved.
- **Streamed snapshot records in the engine client (#1133, provisional).** `createSnapshotRecord(session, {binary: true, chunkBytes})` gives `binary` as an async iterable of chunks (with `size`, and `close()` for a stream not read to its end) instead of one buffer, and `GraphSource.loadSnapshot` may return such an iterable (or any iterable of `Uint8Array`) as `binary`; `session.exportBinary({chunkBytes})` and `session.restoreBinary(chunks)` are the calls underneath. The writer and the loader never hold the whole file; the bytes equal the one-buffer form, on the WASM engine and the native module. A cut or wrong stream is refused with the engine's message and never loaded half (the cache counts it as `rejected.invalid`). The one-buffer form is unchanged. Peak memory: `benchmarks/results/snapshot-chunks-1133-20261223.md`. Tests `packages/engine-client/snapshot-chunks.test.mjs`.
- **Fixed port order (#1136, provisional).** `options.orderByFixedPorts` (off by default, omitted): the nodes linked to the declared ports (side and offset) of a node take the order of those ports, so a column of sources in front of a box (or an open container) with fixed ports runs straight instead of crossing; crossings are counted at the ports' places and a change is kept only when they fall. Default drawings are unchanged. Tests `crates/runtime/tests/fixed_port_order.rs`, parity requests `import fixed ports`.
- **Nets no longer leave a junction away from their target (#1137, provisional `trunks`).** With `trunks` on, the track exchange of `uncrossTracks` (#1022) counted the crossings of net members as free, so it could leave a route running up across lines and back although the edge drawn alone ran straight on; the nets, drawn apart again, could not undo it. The exchange now counts them like any other routes, so the routes under `trunks` are the same as without it before the nets are drawn. The guard of #1026 also keeps a net only where no member's way through it is longer than its own route (a move of the shared port along the side and a ride out and back of up to four tracks are allowed). The scene gains `junctionDetours` (omitted when 0): the edges of its nets that run ahead (no feedback edges) and run away from their target's row and back. Test `crates/runtime/tests/junction_detours.rs`, parity case in `tools/platform-parity.mjs`. The default output is unchanged (`trunks` is off by default). On the 15 fingerprint views with `trunks: "ports"`: crossings 4366 to 4343, bends 3807 to 3809, 0 line-node hits ([results](../../benchmarks/results/junction-detours-1137-20261223.md)).
- **Names outside the box (#1138, provisional).** `options.nodeNames` (`{id: {text, width, height, placement}}`, omitted by default) gives a leaf block a name below its box, or on the side `nodeOrientation` turns the bottom to (`placement: "orientation"`), in the size the host measured. Spacing and routes keep the name free like the box; the box and its declared ports keep their size and offsets; the scene lists the name as a label of kind `name` and the viewer draws it centred. A route through a name is a routing issue. Refused by name: a container, a shape other than a rectangle, rows, text or a collapsed size, and a declared port on the name's side. Default drawings are unchanged. Tests `crates/runtime/tests/outside_names.rs`, `packages/viewer/text-ports.test.mjs`, parity requests `import outside names`.
- **Routes between containers no longer run through other containers' contents in organic drawings of 200 and more nodes (#1146, provisional).** The repair of the default router searches a grid of the whole view, and on grids around the route where the whole view has more than 120,000 cells; a route that found no way there kept its shape through the boxes (organic with groups as containers at 200 and 300 nodes: 38 and 20 line-node hits, 10 and 6 routes marked invalid). Such a route is now searched on the sparse grid of the whole view (`sparseRepairGrid`) as a last means; with the option it is still searched first. Generated graphs of 1.5 edges per node with groups (`benchmarks/results/organic-groups-routing-1146-20261223.md`): 0 hits and 0 invalid routes at 200 and 300 nodes, crossings 1475 to 1202 and 4522 to 3342, bends 1694 to 1843 and 2878 to 3010 (a route that detours has more bends than one through the boxes), import 123 to 67 ms and 234 to 94 ms. Default output changed: only for views with containers over the grid bound whose repair found no way before; the 15 default fingerprint views are identical (threads 1 and 4). A view without containers is unchanged (organic without groups at 200 nodes: 191 hits; the last means would give 0 hits but crossings 661 to 1814, so there it stays the option `sparseRepairGrid` until a single pass for organic, #398). Test `organic_groups::routes_between_containers_avoid_the_contents_of_other_containers_at_200_and_300_nodes`.
- **Foldable compartments in the state-machine profile and the demo (#1150, provisional).** A profile compartment takes `foldable: true` (`validateProfile` knows it): its rows carry `compartment`, so a host can fold them with `measure` `foldCompartments`. The profile `state-machine` marks `entry`, `do` and `exit` foldable (not the `title` row of a leaf), and `stateRows` of the viewer's `state-machine.js` does the same, so both derivations stay equal; the stored options and the scene of `packages/viewer/fixtures/state-machine.*` were recorded again through `dispatch` (rows now name their compartment; the scene also takes the engine's current placement, boxes move by at most 4 units). A compartment's text in the model may be a list of actions, one row each (`entry`, `entry.2`, ...): a compartment of one row keeps the size of its box when folded (its header is as high as that row), so the box gets smaller only with several rows. Test in `packages/profiles/index.test.mjs`: through the engine, folding the entry of Processing (three actions) makes the box smaller, a stale revision is refused and unfolding restores the size. The demo's section "Diagram types" has a fifth beat that folds the entry of Capture (two actions, header `entry (2)`; only that box is placed again), and a click on a fold marker sends the same `measure` request on the snapshot that drew the box (a stale revision is refused and said); checks in `apps/demo/smoke.mjs` and `scroll-walk.mjs`.
- **Collapsible compartments of a box's rows (#1150, provisional).** A row may carry `compartment` (a name such as `attributes`, `operations`, `entry`). `options.foldedCompartments` (`{node: [compartment, ...]}`, omitted when empty) folds them at import, and `measure` with `foldCompartments: {node: {compartment: true | false}}` folds or unfolds them on a snapshot or a session (`true` folds, `false` unfolds; a stale revision, a node without rows and a compartment the rows lack are refused by name, nothing applied). A folded compartment shows one header row `compartment:NAME` labelled `NAME (n)` where its first row stood; the box gets smaller, a row port bound to one of its rows sits on the header (ports of one header share it, ordered by their peers), the edge keeps its direction, and unfolding restores the rows, ports and box size. The nodes whose compartments changed are placed again from the old positions; in the test graph, folding two compartments frees 72 units of height and no other box moves by more than 14. Scene rows carry `compartment` and `folded` (omitted when unset); the SVG viewer draws a fold marker on the first row of a compartment and reports a click through `onCompartment(nodeId, compartment, folded, event)`. Without compartments the output is unchanged. Rows of the overview (`overview`) and the columnar scene form do not carry compartments (the header row's id and label still show the fold). Tests `crates/runtime/tests/compartments.rs`, `packages/viewer/controls.test.mjs`, parity requests `import with compartments`, `measure foldCompartments`.
- **Labels at the ends of an edge (#1151, provisional).** `options.edgeEndLabels` (`{edgeId: {source?, target?}}`, each a measured `{text, width, height}`, omitted when empty) puts a label beside each end of an edge's route: the engine tries the places next to the end segment, nearest first, clear of nodes, other labels and all routes (parallel edges and self-loops included). The scene lists them in `labels` with kind `end` and the id `<edge>#source` or `<edge>#target`, so every renderer draws them; a label without a place is named in `labelsOmitted` and in a routing issue. Also accepted by `configure` with `keepBoxes`. The layout reserves no room for them. Default output is unchanged. Tests `crates/runtime/tests/end_labels.rs`, `packages/viewer/end-labels.test.mjs`, parity case `import edgeEndLabels`.
- **Viewer: more arrowheads and line styles (#1152, provisional).** Edge style rules take `arrowHead` (`triangle` as before, `hollowTriangle`, `open`, `diamond`, `filledDiamond`, `circle`, `none`) at the target, `arrowStart` at the source, and `dash` by name (`solid`, `dashed`, `dotted`; a `stroke-dasharray` still works). `renderSvg`, the GPU buffers (`sceneBuffers`) and the React Flow look read the same properties; the route of a hollow head ends at its base. No lollipop (ADR 0061). The engine does not change; default drawings are byte-identical. Tests `packages/viewer/arrowheads.test.mjs`.
- **`separateTracks`, `spreadPorts` and `keepPortsOffCorners` cost less, with the same output (#1160, #1072, provisional).** A candidate move was checked by measuring the route against the whole drawing again (validation, every route rebuilt, ordered maps). The three passes now keep the drawing's routes prepared once (`ConflictIndex` in `arqlet-scene`'s metrics, `Measure` in the layout crate), replace only the moved route, and skip route pairs and segment pairs whose boxes are apart (also in the crossing count of a move and in the conflicts of a route); the touch count, which the conflicts of a route never read, is not computed there. Output is byte-identical for every option set (checked on the 15 views and `synthetic-2k` at views 100, 300 and 1000, default and each option alone and all four); the measured cost is in `benchmarks/results/ports-cheap-1160-20261223.md`.
- **`alignPorts` is on by default; `spreadPorts`, `separateTracks` and `keepPortsOffCorners` stay off: the default drawing changes** (#1160, #1072, provisional). Each of the four port and track options was measured alone: `alignPorts` costs 1.01 times the import instructions over the 15 fingerprint views and 1.02 times on `synthetic-2k` at view 1000, `keepPortsOffCorners` 1.11 and 1.79, `spreadPorts` 1.22 and 3.5, `separateTracks` 4.9 and 8.6 (`benchmarks/results/ports-cost-1160-20261223.md`), so only the first is the default; the others wait until their pass is cheaper. A route that steps a few units sideways in front of its port gets the port moved to its track: on the 15 views (limit 100) bends go from 3889 to 3567 and jogs in front of a port from 241 to 80, crossings and shared-endpoint crossings stay equal, 0 line-node hits, 0 geometry issues; corner ports rise from 180 to 199. The option is omitted when on and written as `false` when off, and a snapshot without the field means on. New default fingerprints `fingerprints-20261223-default-0.21-align-ports.jsonl` (7 of 14 comparable views changed); `alignPorts: false` is "metadata only" against `fingerprints-20261222-default-0.21-uncross-tracks.jsonl`. Default output changed.
- **`spreadPorts` and `keepPortsOffCorners` are on by default too (with `alignPorts`); `separateTracks` and `orderPortsByApproach` stay off: the default drawing changes** (#1160, #1072, #1094, provisional). After #1172 made the passes check a move locally, the two cost 1.08 times the import instructions over the 15 fingerprint views and 1.17 times on `synthetic-2k` at view 1000 (`benchmarks/results/ports-default-two-1160-20261223.md`). Quality on the 15 views (limit 100, against `alignPorts` alone): crossings (3145) and bends (3567) equal on every view, 0 line-node hits, 0 geometry issues; port pairs closer than 10 units 874 to 490, near-parallel runs 1597 to 1458, corner ports 199 to 36. Both options are omitted when on and written as `false` when off, and a snapshot without the fields means on. New default fingerprints `fingerprints-20261223-default-0.21-ports-default-two.jsonl` (13 of 15 views changed, er-diagram and uml-class identical); `spreadPorts: false, keepPortsOffCorners: false` is "metadata only" against `fingerprints-20261223-default-0.21-align-ports.jsonl`. Default output changed.
- **State machines: rows on composite states, diagnostics by outline, room for labels (#1161, provisional).** A container takes `nodeRows`: a composite state shows entry / do / exit under its title, its children start below the rows and its width holds them. The scene's `conflicts` and `routingIssues` judge a triangle or polygon by its outline, so a route that ends on a decision or merge diamond is no longer listed as passing through it (the port and track searches keep their box test). The option `labelRoom` (off by default, omitted) widens a channel to the widest label of the edges that run across it, so a transition text wider than a short edge is placed and not omitted; `stateMachineOptions` sets it. Default drawings are unchanged. Tests `crates/runtime/tests/statechart.rs`, `packages/viewer/state-machine.test.mjs`.
- **Demo build: bundled and minified with esbuild; viewer size report with minified sizes (#1166, provisional).** `apps/demo/build.mjs` bundles the page's entries and the engine worker (ESM, shared chunks, deterministic; `--no-minify` for debugging) instead of copying 42 module files, and the smoke test checks a script budget on the minified output. `packages/viewer/size-report.mjs` has a new column for each entry bundled, minified and gzip, and `size.test.mjs` keeps budgets on it. esbuild is an exact-version, build-only devDependency of the workspace root (`docs/architecture.md`); the published npm packages stay unminified. Results `benchmarks/results/viewer-size-1166-20261223.md`.
- **Demo walk: a ready signal for the prefetch (#1186).** The stage of a section sets `data-ahead` to the beat whose prefetch has finished, and the browser walk waits for it before it checks the first transition (it waited for the request to be sent, which on a slow runner is not its answer, so the `strategies` section failed intermittently). The checks are unchanged.
- `orderByFixedPorts` (provisional, off by default) reads ports on rows (at the middle of their row), and orders the edges of one source into several ports of an open container, and the border nodes of the edges that end at that container, by the declared ports. Back edges into the trailing side already followed the fixed order, as do turned plain boxes; reversed flows (right to left, bottom to top) are not read (#1212).

Engine version: 0.21.0 (records of earlier versions are refused)

## 0.20.0 — 2026-12-21

A release about the binary format, compact sessions and port order. **Binary format, complete (ADR 0046, ADR 0059):** graph and snapshot files travel as frames beside the JSON, are read straight into the compact columns or read in place with the id index `LKUP`, a compact session writes its graph file from the columns, and the pages of `exportRows` and `diffRows` come as a binary file with a content key (#600). **Compact sessions (ADR 0054 S3):** writes go through a delta over the immutable compact base, most write shapes, rows and memberships by key (#856, #1013), and removals on a loaded record cost the delta, not the graph (#965). **Layered port order:** `borderOrderByPeers` orders the ports at a node inside a container of another axis by the peers outside, with a second placement, and is now on by default (#1021, #1022); `trunks` bundles nets into a shared target port (#1018, #1026); `uncrossTracks` (off) swaps tracks of crossing routes at a shared node. **Lenses and overlays:** organic and pack lenses as containers with a scene (#726), lens switches with carry (#749), overlays that add an aspect without moving the rest (#708, #836). **Read-only cross-source join** (#845, ADR 0058). **Native module:** parallel `query` reads no longer contend on the heap counter (#977).

### Upgrading from 0.19

- **The engine version is `0.20.0`**: a snapshot from an earlier engine is refused by every operation that edits it (the rule of every release since 0.5), so import the graph again or lay it out again. A binary record of 0.19 is refused with `engineMismatch`. Note: 0.18.0 and 0.19.0 still wrote the engine version `0.17.0` (the constant was not raised; `tools/release-check.mjs` now checks it), so their snapshots and records were accepted across those versions; from 0.20.0 on they are refused like any other version.
- **The default layered drawing changes (#1022):** `borderOrderByPeers` is on by default (crossings 3343 to 3186, shared-endpoint crossings 409 to 333, bends 3877 to 3895 on the 15 fingerprint views; new default fingerprints `benchmarks/results/fingerprints-20261221-default-0.20.0-border-order.jsonl`). Set `borderOrderByPeers: false` for the drawing of 0.19; an explicit `false` is written into the snapshot.
- **`heapPeakBytes` of the native module is exact up to 1 MiB per thread (#977);** `heapBytes` stays exact.
- Rust API: no name of the host API removed or renamed.

- **Organic `constructive` and `auto`: components packed, wider channels in dense components** (#398, ADR 0056; provisional, off by default). `organicMethod: constructive` now places each connected component of an area on its own and packs the component rectangles on shelves (tallest first), where the rectangles were separated from the coarse picture and took 17 to 24 times the area on inputs with many components. `auto` also takes an area of at least 100 children with at least one component per 10 children (fitted on the 76-request corpus only): the three sparse imports with 161, 95 and 34 components now have 0 geometry issues and 0 line-node hits where the default leaves 30 issues and 77 hits, 1 hit and 121 hits. A component with at least 1.5 links per node gets channels twice the gap between its grid cells, and the ports of an edge between two cells of one group take the sides that face along the grid (top and bottom within the same or the next row, left and right within the same or the next column); the snapshot carries the cells as `organicGrids` (provisional, omitted when empty; older snapshots load). Bends on the five dense inputs fall and crossings stay below the default's, at a larger area. Answers without the option are unchanged.
- **A graph file is read straight into the compact columns** (#600 import half, ADR 0059, provisional). An `import` with `bytes: true`, `graphForm: "compact"`, `layout: "defer"` and a bound (the plain request of the text path, no session cap) reads the graph file (`kind` 1) into `CompactBuilder` with the strings borrowed from the file's table (`arqlet_model::binary::decode_graph_compact`, `CompactBuilder::push_edge_parts`), without the typed graph. It answers only what it proves equal to `decode_graph` followed by the flat import (unique non-empty ids, parents that exist without a cycle, edges with a target and a weight other than 0, ends that are nodes, unique edge ids, plain shapes, up to 255 kinds, an empty `MEMB`, a bound the selection does not fill); anything else, and any corrupt file, goes the typed way on the same bytes, so every answer and every refusal (`badBinary`, `unsupportedFormat`, `tooLarge`) is the typed path's, word for word. The file reader runs the text reader's checks on the table of ids (parents, cycles, unique edge ids). Answers, snapshots and default fingerprints are unchanged. Measured in `benchmarks/results/binary-compact-600-20261219.md`.
- **A snapshot file with a pending layout loads into the compact columns** (#600, ADR 0059 note, provisional). `load` with `bytes: true` and `graphForm: "compact"` (plain request: `op`, `bytes`, `scene`, `graphForm`, `maxFileBytes`, `verifyCrc`; no session cap) on a snapshot whose first layout is pending reads the whole graph (the `FULL` group) into `CompactBuilder` with the strings borrowed from the file's table (`arqlet_model::binary::decode_snapshot_compact`), without the typed lists, and reopens the deferred import from the columns. `load` now honours `graphForm` for the JSON snapshot as well (the session is compacted after the load, as after `import`), which is the reference the file answers byte for byte. A snapshot that is not pending, one with a source graph, a drawing, a scope or options of its own, a graph the columns do not carry, and every corrupt file go the typed way on the same bytes, so answers and refusals are the typed path's. Answers, snapshots and default fingerprints are unchanged.
- **Graph files and snapshot files travel as frames beside the JSON** (#600, ADR 0046 section 3.3, provisional). `dispatch_with` (stateless `import` of a graph file; WASM `lw_run_framed`, napi `dispatchFramed`, `run.framed`), `layout-command --framed [--sessions]` (a `u64` length before each frame; `badFrame` and `tooLarge` refusals), and `POST /api/frame` and `/api/session-frame` in the playground backend. A buffer beside a request that takes none is refused as `unexpectedBytes`. The JSON paths are unchanged.
- **The pages of `exportRows` and `diffRows` as a binary file, with a content key** (#600, #588, #592, ADR 0046 stage 3, provisional). With `format: "binary"` in a framed call the page is an `ARQB` file of kind 5 beside the answer (the rows in the columns of the graph file, a 128-bit hash per row, the cursor, `contentKey: true` adds the SHA-256 key, truncated to 128 bits, which a reader checks together with the hash of every row). `rowsToChange` with `bytes: true` reads the pages of a diff and makes the change the JSON rows make. Kind 3 was taken by the index file, so the page is kind 5. The JSON answers are unchanged; `tools/platform-parity.mjs` compares the pages across WASM and the Node module. A binary page carries a node's `apex` and polygon `points` (section `NODX`, exact bits, in the row hash), so binary rows equal JSON rows for such nodes. `rowsToChange` with `bytes: true` always checks the hash of every body (keyed or not) and limits the rows of all pages together to 1,048,576 (`tooLarge`).
- **A compact session writes its graph file from the columns** (#600 export half, ADR 0059, provisional). `export` with `format: "binary"` and `graph: true` (a framed call) on a session that holds the compact base (`graphForm: "compact"`) is served instead of refused: `arqlet_model::binary::encode_compact_graph` decodes one node and one edge at a time and writes the graph file (`kind` 1) without the flat graph and without making the layout the deferred session still owes. The bytes equal what a flat session of the same import writes, and the graph's own file when no edge was unresolved. The rest of `export` is answered on the plain whole graph as the flat session answers it (ADR 0054, S3), and so is the graph file after a write. The writer's string table (`Strings`) now holds borrowed or owned strings; the bytes of every other file are unchanged. Measured in `benchmarks/results/binary-rest-600-20261219.md`.
- **A graph file read in place, and the id index `LKUP`** (#600 step 5, ADR 0046, provisional). `arqlet_model::binary::GraphView` opens a graph file (kind 1) from bytes, checks it once, and then reads nodes and edges by number and finds an id by binary search without building a graph (`GraphRead`, so the query layer reads it). `export` with `graph` and `lookup: true` writes the optional section `LKUP` (the node and edge numbers sorted by id, 4 bytes an entity); a file without it answers the same. `query` with `bytes: true` in a framed call (feature `query`) runs a query over the file beside the request in place; a wrong `LKUP` order, a number out of range and a damaged or cut file are refused by name. At 200,000 nodes and 400,000 edges the peak is 19 to 22 MiB against 115 MiB after decoding (`benchmarks/results/graph-view-600-20261221.md`). Mapping a file is the host's and is not part of this change. A query over a file refuses what `import` refuses (an empty or repeated node id, a parent that is no node, a cycle of parents, a triangle as a parent, a repeated edge id, a weight of 0, an end that is no node, a wrong port), with `import`'s words (`GraphView::validate`); rows that name one long text cost no byte comparison each; a 32-bit build applies the claim check of `import` scaled to the view; `add_lookup` always checks the checksums; `export` accepts `lookup: false` for any file.
- **Overlays that add an aspect without moving the rest** (#708, provisional). `overlayAdd` (`show: {nodeKinds?, nodes?, edgeKinds?}`) shows what a `filter` hides: after a compacting filter the new boxes are placed beside the drawing and the new routes built around what stays (the in-place machinery of `localPatch` and the lens carry), and every box, route and port that was on screen is kept exactly; the answer lists `overlay.report` (`addedNodes`, `addedEdges`, `boxes`, `kept`, `moved`). Hiding the same things again with `filter` gives the earlier drawing back. `closeGaps` (`gaps: {nodeKinds?, nodes?}`) closes the room of the named hidden nodes and moves only the boxes behind them (`options.hidden.closed`, written by the engine). A stale request, a kind or node the graph lacks (named in the error), a node that would join a box on screen and views the in-place path does not cover are refused with the reason. Defaults are omitted from the serialized snapshot; the default fingerprints are unchanged.
- **`octilinearAspect` is now a bound the request sets** (#717, provisional). When set, the shelf width of an `octilinear` area of several connected groups is searched (at most 65 candidates) so that the drawing's width to height, boxes included, is the nearest to the value the groups allow (12 equal components reach 0.78, 1.43, 1.80 or 3.40, the nearest to the request); each group is still only translated. Omitted, the built-in 3:2 aim in lattice cells applies and the drawing is unchanged. The strategy switch of criterion 4 is the operation `strategy` (without `nodeId`), tested on a 12-component graph with the option.
- **Organic import with `start`: continue from the last drawing** (#723, provisional). An `import` with `start: {carry: true, snapshot, expectedRevision}` (an earlier snapshot; a snapshot of another revision is refused as `Stale start`) or `start: {nodes: {id: {x, y}}}` (centres by id; with `revision` and `expectedRevision` both given, a difference is refused) lays out the graph with the organic areas holding the boxes of nodes that have a place and putting each other node next to its neighbours (`organicWarmStart`, on for that layout only; the snapshot records the option as it was given). The answer is an import (revision 0) with `kept`, `moved`, `added` and `removed`; ids of `start` that are not nodes of the graph are ignored and listed in `removed` (a node the view leaves out by `limit` is in none of the lists; `kept`, `moved` and `added` cover all boxes of the answer, containers included). A stateless request needs one of the two forms. Refused by name: `start` in a session, a graph with no organic area, `omitSource`, `detailSecondGate: simplify`, `separateContainers`, a `start.snapshot` with its layout pending, and coordinates beyond 1e9. Without `start` the answers are unchanged. Measured on the organic corpus: [organic-start-723-20261219.md](benchmarks/results/organic-start-723-20261219.md).
- **Lens: organic and pack drawn as containers with a scene** (#726, ADR 0055 section 8, provisional). `render: {strategy: "organic" | "pack", as: "scene"}` draws the groups of a lens as containers with routes, like the layered rendering: organic with `organicMethod: constructive` on every area, pack with `packComponents`. The answer is the layered answer with `render.form: "scene"`. `toggle`, `containers` and `start.carry` on such a lens are refused with the reason. Without `as: "scene"`, `pack` and `organic` answer with the overview as before; the default and the layered answers are unchanged. The snapshot carries the marker `options.lensScene` and the answer's `render` names the forced options (`defaultStrategy`, `packComponents`); `start.carry` and `toggle` over the snapshot of such a lens are refused.
- **Lenses for every layout, the rest of #726: checked against the criteria** (provisional): a test that the layered lens (containers and a lens by kind) answers the same for any `threads` value (`lens_renderings::a_layered_lens_answers_the_same_for_any_thread_count`). Not built, and named in the specification: criterion 8 (demand for the members of a lens on a scope session, ADR 0055 L5) and criterion 5's cost clause (#1025).
- **Lens switch with carry: an addition, a mixed switch or a regrouping is laid out from the order of the old drawing** (#749, provisional). Where neither the append nor the removal applies (the append declines at 300 persons and more), a `lens` request with `start: {carry}` over a containers drawing lays the target lens out whole with `stableOrder`, continuing the ranks and the order of the old plans (the boxes keep rank and order and move by what the new drawing needs in room; the routes are those of a complete layout, so there is no routing beside full channels). The answer has `carriedBy: "order"` and `keptInOrder`, the number of boxes both drawings have that keep their rank and order (also those that did not move). `carry: "required"` refuses it, as it refuses the pins carry. Lanes and buses still go the pins way. A request without `start` is unchanged.
- **`openOverlay` follow-ups: a session form, real edges of opened children, member payload, an overlay in pieces and a refresh** (#836, provisional, all opt-in; the precomputed layer of the whole model of #650, not the overlay of #708). In a session, `openOverlay` with `open: true` holds the overlay and the blocks it has loaded, and a request without `overlay` continues on it (`expand` absent keeps the open groups); `held` on the answer. `realEdges: true` draws an edge of a visible child of an open group to a node outside that group from the child (`real` counts them on the scene edge). `withPayload: true` puts the payload of the shown nodes on them (blocks carry `payload: {nodes}` when demanded with `payload: true`; a resident `graph` takes the request's `payload`; `referenceBlocks` answers it). New session operations `overlayPiece` (an overlay delivered in pieces: the engine states the cursor, a wrong cursor is refused with `expected`, a piece of another revision is `stale`, `done` checks the whole) and `refreshOverlay` (a newer integer revision replaces the held overlay, drops its blocks, keeps the groups that are still there; an older or equal one is `stale`). The stateless operations refuse the two with `session`. Engine client: `overlaySessionWith`, `deliverOverlay`, and `realEdges`, `withPayload`, `payload`, `graph` in `openOverlayWith`. An `open` or a `refreshOverlay` is staged until its demand loop completes (the held overlay answers meanwhile; continue with `round` above 0; a refusal changes nothing); a delivery or refresh of an older revision than the newest one the session has is `stale` at its first piece and at `done`; a session with a cap counts the overlay, its blocks and a delivery and refuses growth with `tooLarge`; an `import` or `load` ends the overlay; the operations run beside an open batch; with blocks, links that count fewer edges than the blocks lift to are refused. Backend allowlist and parity lines added; no default output changes.
- **End-to-end example: writes through a part, the store's change feed, two processes on one file, lens latency against the store** (#837, example, provisional). `examples/e2e-store`: `commit(change, {within})` refuses a change that touches an element outside the members and stubs of a part (`outsideScope`, before anything is applied, ADR 0043); commits are logged by revision and `changesSince(revision)` serves them as the adapter's feed (`resync` when the log has a gap), and a replica session that applies the feed equals the store's rows; `GraphStore(file, {timeout})` opens a shared database file (WAL, busy timeout) and `concurrent.test.mjs` runs two processes on one file (one winner at the same revision, no lost update on a shared counter); `lens-latency.mjs` measures the lens phases with the adapter answering the demand rounds (`benchmarks/results/store-lens-latency-20261219.md`). No engine change.
- **Playground backend: an opt-in store sidecar** (#837, provisional). `server.py --store GRAPH.json` (or `ARQLET_STORE_GRAPH`) runs the end-to-end example's SQLite adapter as a Node process (`examples/e2e-store/sidecar.mjs`) behind `POST /api/store` (`info` and `blocks` only; 404 without the flag). In the split and backend-only modes the page reads a scope's blocks from it when it holds the graph shown. Without the flag nothing changes.
- **A structure-only import reads the request into the compact columns without the typed graph** (#839, #971, provisional). An `import` of text with `graphForm: "compact"`, `layout: "defer"` and a bound whose graph is plain (`nodes`, then `edges`; unique ids, parents and ends that exist, no open ends) is read one node and one edge at a time into `CompactBuilder` (`arqlet-model`, the steps of `CompactGraph::build_by`), the view is selected on the columns and prepared as before; any other request goes the earlier way on the same text, so the answer and every refusal are those of the flat path. Peak live heap of the import on 180,000 nodes and 400,000 edges (release, the request included): 429.2 to 282.8 MB (long shared-prefix ids) and 209.5 to 125.4 MB (short ids); the session holds the same bytes (`memory` total unchanged). `select_connected` has a core over edges read by position (`select_connected_by`). Answers, snapshots and default fingerprints are unchanged. Measured in `benchmarks/results/import-stream-839-20261218.md`.
- **Cross-source join, first read-only slice (#845, ADR 0058; provisional; existing answers unchanged).** The operation `join {reference, kinds?, by?, crossSessionOnly?, maxCandidatesPerKey?, maxRows?}` on a resident session resolves the references that its nodes carry as text (`reference`: `"label"` or `"payload:<key>"`, a text or a list of texts) against the lookup indexes of the other sources (`openIndex`) and answers the derived cross-source edges (from the referencing node, with `by` and `ambiguity`; every candidate of an ambiguous reference is an edge), the `unresolved` references, and the keys with more than `maxCandidatesPerKey` candidates (default 16), which make no edge and are counted in `droppedKeys` and `droppedPairs`. Read only: no graph changes. The order is the node ids, the references in the order of the value, and the candidates by source name and id, so the order the indexes were opened in does not show. A join over `maxRows` (default 10 000) is refused `overBudget` naming the limit, one over the session's byte cap `tooLarge`; nothing partial is answered. `session.join` and the types `JoinRequest` and `JoinAnswer` in `@arqlet/engine-client`; the same bytes on native, WASM and the Node module (platform parity "cross-source join"). Not yet: a join between two sessions with revisions and a cursor, the key forms `idSuffix` and case-folded `label`, payload `columns`, the derived edge layer, the incremental join and the combined view (ADR 0058 steps 3 to 7).
- **`join` names the indexes it read and refuses a stale expectation; `openIndex` takes base64 `data` (#845; provisional).** Every `join` answer carries `indexes` (per source, a 64-bit content key, `LookupIndex::digest`, equal for equal content on every platform, and the entries) and the session's state (`asOf`). A request may pass `expectedIndexes` (the keys of an earlier answer): a source asked whose key differs, is gone or is not named answers `stale` with `source`, `expected` and `current`, never an answer from another index. `openIndex {source, data}` takes the index file as base64 text where a framed call is not possible (the HTTP backend, `layout-command`), under the same `maxFileBytes`, decoder limits and byte cap. ADR 0058 is accepted and its order of steps amended.
- **`join` does bounded work (#845; provisional).** A distinct reference is resolved once; a key whose posting ranges hold more than `maxCandidatesPerKey` entries is dropped from the range lengths without collecting or sorting them (`droppedPairs` counts postings by field, so an entity found by two fields counts twice); `maxWork` (default 50 000 000: references read plus candidates materialised) refuses a join that would pass it with `overBudget` and `limit: "maxWork"`. 50 000 nodes labelled `x` against 50 000 entries named `x` answer at once instead of in quadratic time.
- **`payloadColumns`: payload columns per kind for a structure-only session, and `join` refuses a column that is not loaded (#845, ADR 0058 D2; provisional; existing answers unchanged).** `{op: "payloadColumns", load: [{kinds, ids, columns: {key: [value per id]}}], drop: [key]}` loads the values of named keys for nodes of named kinds (the columnar `payload` write with the `loaded` marks of on-demand content, checked first against the session's graph: `unknownKind`, `unknownId`, `kindMismatch`, shapes and reserved keys refuse the whole request and change nothing) and frees keys; each load is a write (it moves the content revision, is in the change log, and the session's byte cap applies). The answer lists every tracked column with `kinds`, `rows`, `bytes` and the content's `memoryBytes`; without `load` and `drop` it only reports. Once a session tracks what is loaded, `join` with `reference: "payload:<key>"` answers `{ok: false, error: "missingColumn", key, kinds, nodes}` for nodes whose column is not loaded, instead of finding no references (a session that never used `payloadColumns` answers as before). `join` is no longer refused as a whole on content loaded on demand. Same bytes on the native command line and WASM (platform parity "cross-source join"). Not yet: the framed bulk form of the load (ADR 0058 D2 names the bulk path of #913), the per-column listing in `memory`, `tooLarge` for a value, a load over a compact graph form.
- **Step 0 of ADR 0058: measurements of `openIndex` and `join` (#845).** `crates/runtime/examples/join_measure.rs` and `benchmarks/results/join-845-20261218.md`: about 45 bytes held per index entry; a join answer takes about 1.4 KB of heap per row (1.4 GB for 1M references: the answer is one JSON tree); a join refused at `maxRows` had built its rows first. Recorded on a loaded machine, so no times are claimed.
- **`join` charges the measured cost of an answer row against a session's byte cap (#845).** The model counted 96 bytes a row; an answer row holds about 1.4 KB of heap, so it counts 1,400 now: a join under a cap (`sessionLimit`) may be refused `tooLarge` earlier than before. A join collects its rows as indices and builds the answer after `maxRows` and the cap are checked, so a join refused at `maxRows` no longer builds its rows first (1M references: 259 MB peak instead of 1.5 GB). A `payloadColumns` request is one write (one content revision and change-log group); a load clears the key on nodes of its kinds that it does not list; a `drop` does not start the tracking of what is loaded.
- **Writes on a compact session go through a delta over the immutable compact base** (#856, ADR 0054 S3, provisional). A session opened with `graphForm: "compact"` now runs `patch` (add, change, move and remove nodes and edges; a clean small write by key), `exportRows`, `diffRows`, `export`, `fold`, `hold`, `release` and `holdBudget`; the answers are those of the same request on a flat session (the flat session is the oracle: `crates/runtime/tests/compact_delta.rs`, parity case `compact delta`). The base (`CompactWhole`) is never written: a write makes the next `CompactDelta` (`arqlet-model`, `compact_delta`), which holds the entries that differ from the base under stable `u32` keys (a base element keeps its position as its key, an added element takes the next key, which is never used twice), as flat `Node` and `Edge` entries. A revision is the base and its delta, so a held revision (`hold`) answers from its own delta whatever writes follow, and the base is shared by every revision. `memory` counts the delta (`parts.compactDelta`, and `delta` with the counts and the next keys), and, while they are held, what readers made of base and delta (`compactRead`: the folded columns that `query`, `find`, `neighbourhood` and `details` read; `flatForm`: the plain graph that `exportRows`, `diffRows`, `export` and a layout read; a one-shot read does not leave it behind). `fold` makes a new compact base from base and delta and publishes it as the next revision with an empty delta (no read changes; `emptyDelta` when there is none). A write the compact form cannot hold (more than 256 kinds, a node with an apex or polygon points) is refused with `graphForm` and applies nothing. A deferred `patch` of the clean shapes (new nodes and edges, `changeNodes` of kind, label and shape, `changeEdges` of kind and weight, `removeEdges`) costs what it changes: the ids of the base are found by a hash table made once per base (the first write after an import or a fold), the write is a few entries of the next delta, and no plain graph of the revision is made. Every other write, and `exportRows`, `diffRows`, `export` and the layout of pending patches, make the plain graph of the revision (O(N)) and answer as a flat session. The kind limit counts the live kinds; a write the form cannot hold, or whose result it cannot build, is refused and applies nothing; caps and hold budgets count in a portable model, whatever was read; `diffRows` with `base: {hold}` or `head: {hold}` works on held compact revisions. `payload`, `trace`, `queryWrite` and `change` stay refused on a compact session. Default answers, snapshots and fingerprints are unchanged. Measured in `benchmarks/results/compact-delta-856-20261219.md`.
- **A member that sends and receives on one bus has one tap, listing its edges (#883; provisional; a fix, every other answer unchanged).** The view of a bus line already kept one tap per member, and dropped the other edges, so the second direction was lost. The tap now carries `edges: [{id, toBus, kind}]` (on `Bus::taps` of the snapshot and on `busLines[].taps` of the scene) when the member has more than one edge on the bus (send and receive, or parallel edges), in the order of the graph's edges; `edge` and `points` stay the first edge's. A tap of one edge has no `edges` key. Every edge keeps its logical direction in the list; only the first is drawn (`Snapshot::busLines[].taps`). The hover path of `@arqlet/viewer` walks each listed edge in its own direction. Types `BusTapEdge` and `SceneTapEdge` in `@arqlet/contracts`. The kind filter hides a tap only when all its edges are hidden and keeps the visible ones; a collapsed container's tap lists the edges of its members; `trace` follows every listed edge; the lists survive the operations that continue a layout (`BusTapLayout::tap_edges` holds them while the snapshot is the layout's). The drawn tap lights for a path through any of its edges (`data-route-ids`). Not read: the tap's extra edges in `patch`'s hit count (only the drawn first edge).
- **Octilinear drawings with many bus lines are cheaper (#885; pure speedup, answers byte-identical).** The default router's repair built the outlines of all boxes again for every route that hits a box (routes times boxes); the outlines of the boxes that are not ends are now built once per repair, only the ends' per route. The corridor gaps found the routes through a corridor by a scan of every route for every pair of siblings, and the routes that overlap by testing every pair; they now use the segments sorted by coordinate and `PreparedRoutes::sharing_pairs`, and a leaf that blocked the last pair of a leaf is tried first. On generated networks of 128 bus bars (`benchmarks/bus_network.py`) octilinear takes 40 % fewer instructions (3.57e9 to 2.13e9), organic 5 % fewer (organic's cost is in the stress and the grid router, #722). Measured: [bus-cost-885-20261218.md](benchmarks/results/bus-cost-885-20261218.md).
- **A `patch` that removes edges or nodes on a session loaded from a binary record costs the delta, not the graph** (#965, provisional). The whole graph of a bounded view now marks removed entries dead in place (tombstones, as ADR 0053 slice 5 does for an unbounded session) instead of renumbering the entries behind them and making the id tables again; any request but a write compacts the tombstones first, so answers, exports and snapshots are those of the copying path (twin tests on cycles, self-loops, parallel edges, edges into collapsed containers, a removed id added again). Allocator bytes and calls of a patch that removes edges stay within 5 % across 10,000, 40,000 and 160,000 leaves (before: 20.6 MB at 10,000 and 68.8 MB at 160,000). `Snapshot::source_bounded` counts live nodes.
- **`nodeText` and `nodeRows` size the box of a node when an operation shows it: already so, now pinned by tests** (#966). `nodeText` of nodes inside a closed container, hidden by `levelOfDetail` or `filter` has been kept in the options since the block-diagram text of 0.18.0 (#772); `nodeRows` of such nodes since 0.19.0 (#926, #927). Tests now pin that `toggle`, `reveal` (also in part) and expanding all, in sessions and on snapshots, give the box the size it has when imported visible, that `start.carry` on a bus view still carries with these sizes (#916), and that unknown ids are handled as before (`nodeText` ignores them, `nodeRows` refuses them by name). No engine change; the default output is unchanged. Not changed: `separateContainers` is off while `nodeText` or `nodeRows` are set (the whole view is laid out).
- **Rotated and mirrored blocks: `nodeOrientation`** (#967, provisional, omitted by default). `options.nodeOrientation` gives a node `{rotate: 0|90|180|270, mirror}`. The sides of its declared ports are given in the block's own frame and turned by it (mirror first, then clockwise), with their offsets, so a mirrored block shows its inputs on the right; a block turned by 90 or 270 swaps the width and height of its default box (a size the host measured with `nodeSizes` is the scene's and stays); and, with the option `orientationBackEdges` (provisional, off by default), the ranking of the area treats an edge into a declared port on the trailing side of the flow (or out of one on the leading side) as a back edge, so a mirrored block does not pull its lines across itself; the edges keep their logical direction. A node the graph lacks, a rotation other than 0, 90, 180, 270, a container, a circle, a bus tap end, a node with row ports or forwarded ports, and a node in an area that is not laid out in ranks are refused by name, also by a patch, a shape change and `configure`; the sides the flow enters and leaves by come from the area's own orientation (`lr`, `rl`, `tb`, `bt`). Without the option the answers are unchanged. Measured on three mirrored block chains (4 blocks with 1 mirrored, 6 with 2, 6 with 3; crossings / bends / line-node hits): `nodeOrientation` alone 0/14/0, 0/18/0, 0/22/0 (54 bends); with `orientationBackEdges` 0/14/0, 0/22/0, 0/20/0 (56 bends); mirrored sides declared by hand without the option 0/14/0, 0/18/0, 0/22/0; unmirrored 0/12/0 each. The rule is therefore an option, off by default.
- **A preview inside a collapsed container** (#968, provisional): with `appearance.containerPreview: n` (the number of direct children a preview shows, 1 to 500, as `peek`'s `limit`), the scene lists in `previews` the contents of each collapsed container as `peek` lays them out (nodes with labels and routes), scaled (never above 1) and centred into the container's box, inside a margin and below its label, so every point lies inside the box. The preview is built from the snapshot the scene is of and carries its `revision`, so a write inside the container, or opening it, changes or ends it; a preview takes at most 128 nodes (its direct children shown, then what is inside them breadth first; edges to nodes beyond are not drawn), so a scene costs at most 64 such looks besides one pass over the graph; it is of the view's own graph (what `hidden` hides is not in it); every collapsed box without a preview (a box too small, more than 64 in one scene, one that is no container of the source graph, a look that failed) is counted in `previewsOmitted`, and a failed look never fails the scene. A `peek` of such a snapshot has no previews of its own. Off by default and omitted: scenes and snapshots without the option are unchanged. The columnar scene form (`columns`) does not carry previews and skips building them: its answer has `"previews": "rowSceneOnly"` when the option is on, and the previews are in the row-form `scene`.
- **The seal of a chunked build reads the buffer into the compact columns without the flat graph** (#971, provisional). `build` `seal` with `graphForm: "compact"` (new on `seal`: `seal` now honours `graphForm` and refuses a null or unknown value with `graphForm must be "flat" or "compact"`, the buffer left open; a build with a payload is sealed in the flat form, as a compact session refuses `payload`; absent: as before), `layout: "defer"`, a bound below the node count, no `options` and no byte cap feeds `CompactBuilder` straight from the buffer's chunks in the order of the ids (`import_stream::defer_seal_streamed`, the guard of the streamed text import) instead of handing `import` a flat `Graph`. A buffer with ports or edge ports, a fault `validate` finds (repeated or empty id, a parent or end that is no node, a cycle of parents), an edge with no target, an end that is no node or a weight of 0 (found before the node chunks are let go, so no transient peak above the flat seal's), a shape the columns do not carry, or a selection that fills the graph takes the flat way and gives its answer or refusal; a refused seal leaves the buffer open as before. Answers, `memory` and every read the compact session serves are byte-identical to the flat seal (`crates/runtime/tests/chunked_seal.rs`); peak live heap of a build at 180,000 nodes and 400,000 edges (release): the flat seal 144.5 MB, the streamed seal 124.5 MB (the import's 211.5 MB: 0.59, the 0.6 the issue aims at), the session 23.0 MB against 102.5. Measured in `benchmarks/results/chunked-seal-971-20261218.md`. Answers, snapshots and default fingerprints are unchanged.
- **Native module: eight `query` reads at once cost 1.1 times the CPU time of the same reads one after the other, not 8.7 (#977, no change of output).** The module's heap counter (`heapBytes`, `heapPeakBytes`) was one pair of global atomics updated on every allocation and free, so the readers' cores passed the same two cache lines back and forth. It is now sharded by thread (64 counters on separate cache lines, summed on read; `heapBytes` stays exact, `heapPeakBytes` is exact up to 1 MiB per thread). Measured on an Apple M3 (`benchmarks/results/parallel-reads-977-20261221.md`): 8 reads of a pass over all edges, 180k nodes, parallel CPU 10.3 s to 1.35 s (serial 1.24 s) and wall 1.85 s to 0.34 s; 1M nodes, CPU 16.8 s to 5.6 s (serial 4.7 s) and wall 3.0 s to 1.4 s. Instructions retired per read rise by 5 to 10 percent. `benchmarks/parallel-reads.mjs` takes `--mode` and `--kinds`.
- **Timings: the ports an import resolves before its single-pass completion are in `routing`** (#880). `portResolution` was counted in no other phase on this path, so an import of a bus network left 6.5 % of `total` in `other`; it is now 1.0 % (no lines, default strategy) and 3.3 % (explicit lines). Only the `timings` object changes; answers are unchanged. No new phase name.
- **Hover highlights the path through an element** (#984, provisional). `hoverPath(scene, target, {depth})` in `@arqlet/viewer/hover-path.js` walks the scene's routes before and after a hovered node or line, up to `depth` hops (default 4), each element once with its shortest hop (cycles end, a self-loop is one route, bundled and bus lines are lit whole), and marks the elements at the limit where the path goes on; `markHoverPath` draws it over a `renderSvg` drawing with an outer glow on the last hops. `renderSvg` takes `onHover`. The view controller gains the option `hoverPath` (its answer in `state.hoverPath`), `hover(target, scene)`, and `hoverFull` / `clearFullPath` (the engine's `neighbourhood` before and after the element over the whole graph, in `state.fullPath`; discarded when the view changed meanwhile). The playground has a *Hover path* checkbox and depth; the demo page's scene steps highlight on hover. No engine change; answers are unchanged.
- **Viewer: a `sketch` style preset with hand-drawn strokes, deterministic per element** (#1000, provisional). `STYLE_PRESETS.sketch` draws boxes, discs, polygons and routes twice, a little differently, in `renderSvg` and in the GPU far layer (`sceneBuffers`); rules and sheets can set `strokeStyle: 'sketch'`, `roughness` and (nodes) `hatch` per kind, and a sheet an optional `font` hint (no font is shipped). The jitter is seeded from the element's id (32-bit FNV-1a, `Math.imul`, no trigonometry), so a redraw gives byte-identical SVG; route ends, arrowheads and ports stay where the engine put them, and no drawn point is farther than `sketchBand(roughness)` (3 times the roughness) from the true route or outline. New module `@arqlet/viewer/sketch.js`. The default preset, the engine and the scene are unchanged.
- **More writes on a compact session by key** (#1013, ADR 0054 S3, provisional). A deferred `patch` that removes nodes (the named ones, everything below them and the edges at them), moves nodes to another parent, or adds again an id that was removed (a node or an edge of the base, removed by an earlier write or by the same patch) is now planned and applied by key, as the clean shapes of #856 are: a few entries of the next delta, no plain graph of the revision, and the answers of a flat session (`crates/runtime/tests/compact_delta.rs`, the flat session is the oracle, with `compact_fast_writes()` asserting the path). A removal reads the rows of an incidence table over the base (the edges at each node and the children of each, made by one pass over the columns at the first removal of a base, counted in `memory` as part of `compactIndex`, not by caps) and one pass over the delta's own entries. Not by key yet (they still take the plain graph, O(N), with the same answers): memberships, ports with forwards, ports, edge ports and buses together with a removal, new ends of an edge, a patch in an open batch or build, a layout that is not deferred, and a removal while change marks are asked for. Measured in `benchmarks/results/compact-delta-1013-20261220.md`.
- **Rows, memberships and armed marks on a compact session by key** (#1013, ADR 0054 S3, provisional). `exportRows` and `diffRows` (nodes and edges, JSON pages) on a session with `graphForm: "compact"` no longer make the plain graph of the revision: a page reads the rows after its cursor from the base (found by a binary search in the base's ids in order, made once per base and counted in `memory` as part of `compactIndex`) merged with the delta's added elements, so it costs what it reads, and an open walk holds no plain graph. A patch that changes memberships together with other shapes, or while a layout is pending, is planned and applied by key (the delta holds its own copy of the memberships), and a removal while change marks are armed is by key too (the nodes and edges it takes along are what the plan found). The answers are the bytes of a flat session's (`crates/runtime/tests/compact_delta.rs`, `compact_fast_reads()` and `compact_fast_writes()` assert the paths; parity group `compact delta`). Still by the plain graph (O(N), same answers): other row kinds (`kinds`), display `fields`, a binary page, a hold, `export`, a memberships-only patch that the flat session answers at once, ports with forwards, a removal in a graph with ports, edge ports, buses or memberships, an open batch or build, a layout that is not deferred. Measured in `benchmarks/results/compact-rest-1013-20261221.md`.
- **Layout option `trunks: "targetPort"` and `"ports"`: nets into a shared target port, and partial bundling past the trunk** (#1018, provisional). `targetPort` draws the edges into one target port as a net read outward (id `netin:<target>[:<port>]`, scene `fanIn: true`), `ports` does both ends; with these, an edge of a net also rides a neighbour's lane past its own turn over several ranks where that adds no crossing, no node hit and no foreign shared line. Off by default; the default output and the 15 fingerprints are unchanged. Measured in `benchmarks/results/port-bundles-1018-20261220.md`: 0 hits and fewer crossings in sum, but more bends in nested-tree-radial (112 to 135) with `sourcePort` and `ports`.
- **Layout option `borderOrderByPeers`: the ports at a node inside a container of another axis follow the order of the peers outside** (#1021, provisional). In single pass, `lateral_sides` moved the side nodes of a container into their leaf's rank in the order of the edge ids and so threw away the order the plan had given them by their peers outside; the ports along the leaf's side then crossed at the shared node (network-vlan: 20 of the 409 shared-endpoint crossings on the 15 fingerprint views at one switch). With the option the moved side nodes keep their order. Omitted when off; the default output, and the 15 fingerprints, are unchanged. Measured in `benchmarks/results/ports-plan-1021-20261220.md`.
- **`borderOrderByPeers` is on by default: the default drawing changes** (#1022, provisional). Single pass keeps the side nodes of a container of another axis in the order of their peers outside and places the view once more from the final plans, so a fan-in at a node inside such a container (a switch in a subnet) no longer crosses at that node. On the 15 fingerprint views (limit 100) the crossings go from 3343 to 3186 and the shared-endpoint crossings from 409 to 333; the bends go from 3877 to 3895 (workflow-dag +13, synthetic-2k +7, arqlet-pipeline -2; each of these views has fewer crossings), with 0 line-node hits and 0 geometry issues. The objectives rank crossings before bends. The option is omitted when on and written as `false` when off, which gives the 0.19 drawing; a snapshot without the field means on (a snapshot of an earlier engine is refused as before, so a host imports again). New default fingerprints: `benchmarks/results/fingerprints-20261221-default-0.20.0-border-order.jsonl`.
- **`borderOrderByPeers`: a second placement orders the side nodes by the peers' final order** (#1022, provisional). The placement reorders the peers' area, the dummies of long edges included, after the side order of a container was fixed. With the option, single pass now places the view once more from the final plans, so the side order and the ports follow the final order outside. The shrunk network-vlan case has 0 shared-endpoint crossings (20 without the option); on the 15 fingerprint views the shared-endpoint crossings go from 409 to 333 and all crossings from 3343 to 3186. Bends are 18 higher in total (workflow-dag +13, synthetic-2k +7, arqlet-pipeline -2); the option stays off. Default unchanged.
- **`uncrossTracks` (provisional, off by default)** (#1022). After single pass built its routes, two routes that share an end node and cross are tried with the track coordinates of up to three pairs of their parallel segments exchanged, and an exchange is kept when it gives fewer crossings and no more line-node hits, shared lines, near-node segments, near-parallel runs or bends. On the 15 fingerprint views (limit 100) the crossings go from 3186 to 3145 and the shared-endpoint crossings from 333 to 309, the bends from 3895 to 3893, with 0 line-node hits and 0 geometry issues; the 41 crossings of the away class on the 13 local views become 32. The default drawing is unchanged (default fingerprints identical). Import takes 0.16 s (workflow-dag) and 0.41 s (synthetic-2k) longer on a loaded machine. Measured: `benchmarks/results/away-crossings-1022-20261221.md`.
- **Port bundles: no view is drawn worse** (#1026, provisional). With `trunks: "sourcePort" | "targetPort" | "ports"`, each net the option infers is drawn in the form that adds no bend and no crossing with an edge outside the net (with lane rides, without them, or not at all, reported as `Bus ...: drawn apart`), and the lanes of a net are read from routes without redundant points (these gave diagonal shared lines in nested-tree-radial, +23 bends). On the ten frozen inputs and the reference set, no view has more bends or crossings than with the option off in any arm; the default output is unchanged. Measured in `benchmarks/results/port-bundles-guard-1026-20261221.md`.

Engine version: 0.20.0 (records of earlier versions are refused)

## 0.19.0 — 2026-12-18

A release about loading big graphs, holding revisions and drawing lenses. **Ingest build buffer, complete:** `build` has `status`, a process-wide byte cap, cancel, checkpoint and resume, a chunked buffer, column batches and an optional lookup index at `seal` (#838, #913). **Held revisions:** `hold` and `release`, `diffRows` against a held base or head, pinned reads that never delay a write, row hashes cached per hold and counted in `memory`, and the row kinds `membership` and `unresolvedEdge` (#788, #813). **Record and lens state:** the binary record is exported and loaded in chunks, carries lens definitions and overview places, and lens views and overviews open on a record without a graph (#905, #910, #911). **Layouts:** a layered `reveal` and a toggle on bus views keep the places of shown boxes (#916, #917, #918), `focusBlock` and a lens switch that keeps shared boxes (#749, #855), organic options (`organicMethod`, `organicRepair`, `organicWarmStart`, `organicFallback`), a work budget `layoutWorkBudget`, and shelves for metro drawings with `octilinearAspect`. **Costs:** a lower import peak and a smaller kept query index (#839), straight edges and bus lines found through grids (#885), no quadratic scans along deep container chains (#806), and phase timings that account for the whole time of an import (#880). Everything new is provisional and omitted by default; the default fingerprints are named in CLAUDE.md.

### Upgrading from 0.18

- **The engine version is `0.19.0`**: a snapshot from an earlier engine is refused by every operation that edits it (the rule of every release since 0.5), so import the graph again or lay it out again. A binary record of 0.18 is refused with `engineMismatch`.
- **`nodeRows` naming a node the view does not show are accepted (#904, #926):** 0.18 refused them with "Rows name an unknown node"; they now wait for the node. A host that relied on the refusal gets `ok` answers. The refusals that remain name the count per reason (#927).
- **A second `workerRun` or `workerRefineRun` on one worker throws (#881):** it used to mix request ids.
- **`strategy` without `nodeId` gives the drawing of a fresh import (#717):** a snapshot that fell back from single pass tries it again when switched back to the layered strategy.
- **Typed `import` through `handle_framed` and a typed request that carries a snapshot of its own are refused by name (#930).** Rust API: no name removed or renamed (#933).

- **Organic: provisional `organicMethod: "auto"`, the hybrid placement of ADR 0056** (#398; off by default, default answers unchanged: fingerprints 13 of 13). Per fresh organic area, the constructive placement (no simulation) when the area has at least 100 children and at least 1.5 links per child, else the default stress path unchanged; the layout diagnostics say `organicMethod auto (final attempt): N organic areas placed constructively, M with the stress`. The constructive placement now improves the cells of each group by moves and swaps (fewer bends and crossings). On the 76 requests of the organic corpus: 71 answers identical to the default, the five dense inputs without overlaps or line-node hits (default: 162 overlaps, 46,519 hits), 4.4 times fewer instructions in total. Record: `benchmarks/results/organic-hybrid-0056-20261217.md`.
- **Organic: provisional option `organicMethod` (`reserved`, `constructive`), spike for ADR 0056** (#398; off by default and omitted when off, default answers unchanged: fingerprints 13 of 13). `reserved`: sweeps of batch pushes off straight edges after the stress, repair of 20,000 scans. `constructive`: no simulation (pivot MDS, label-propagation communities, grid cells per group, group rectangles by area, repair of 1,500 scans). Results and verdict: `benchmarks/results/organic-spike-0056-20261217.md`.
- **Chunked source: the structure index is taken over when the flat form is made again** (#550 item 3, ADR 0054 S2 gate, provisional; no change to any answer). The layout or a `now` write after deferred writes of an unbounded session makes the flat source and its index; the parents and ends of the chunks no write touched are now taken from the index of before the writes (`GraphIndex::extended`), so only the touched chunks and the new entries are looked up. At 180,000 nodes and 400,000 edges `layout.materialise` falls from about 500 to about 140 ms (loaded machine) and a `now` write after six deferred writes from 1,381 to 1,260 M instructions; the copy of the lists remains (`benchmarks/results/chunk-reads-550-20261217.md`). The driver `regress_551` has the ops `chunkreads` and the variable `LIMIT`.
- **Lens expression: golden test for the `labels` rewrite** (#657, ADR 0050 section 3, log 4; test only, no engine change). `labels {kinds}` and `labels {kinds, anchors, hops}` (anchors of the kinds) answer as their expression spelling (a query seed, `expand {hops, nodeKinds}`) except for `rounds`; with anchors outside the kinds the `boundary` differs, so `labels` stays on its own path. The test helper of the expression tests also accepts blocks without `ids`.
- **Provisional option `octilinearAspect` for multi-component metro drawings (#717).** It sets the width to height that the shelves of an `octilinear` drawing with several connected groups aim at (default omitted: the built-in 3:2, so existing drawings are unchanged); each group's drawing is only translated. Switching the strategy of a snapshot (`relayout` with `strategy`) is still not offered.
- **Switching the root strategy of a snapshot (#717).** The operation `strategy` without `nodeId` now gives the drawing of a fresh import with that `defaultStrategy` in both directions: the switch tries single pass again, so a snapshot that fell back from it (an organic root) no longer keeps the legacy pipeline when switched back to the layered strategy. Default imports are unchanged.
- **Organic import of dense inputs takes less than half the work (#722).** The time of an organic import does not follow size because the geometric repair spends its whole budget of 200,000 scans on an input whose conflicts it cannot clear (200 nodes with 380 or more edges; 500 nodes with 1500 edges clear at once), and each scan resolved the ports of the moved node and its peers with string lookups per port. The resolution now takes the node, shape, binding and loop test of an end by index, asks only the edges at the selected nodes, and the neighbour pairs of a trial come in one pass of the spatial hash. Answers are byte-identical (the 13 small default datasets at limit 100, threads 1 and 4: 13 of 13 identical to `fingerprints-20261216-default-0.18.0.jsonl`; the organic-import inputs by hash). Instructions retired, release, same machine and interleaved: 200 nodes with 380 edges 94 to 43 billion, 200 with 506 edges 125 to 55, 200 with 1000 edges 311 to 125; 500 nodes with 1500 edges unchanged (it needs no repair). The budget itself is untouched, so 200 nodes with 2000 edges still spends it all; see `benchmarks/results/organic-dense-722-20261216.md`.
- **Organic force refinement: the edge push visits occupied cells only** (#722, speedup, answers byte-identical). `SpatialHash::query_bounds` looked up every cell of an edge's window in a `BTreeMap`; it now scans the occupied cells when the window has more cells than the hash has occupied ones, and one range per column otherwise. Under `scalableStress` the 200-node inputs with 1000 and 2000 edges cost 1.26x and 1.48x fewer instructions (3.19e9 to 2.54e9, 9.20e9 to 6.20e9); 76 organic views answer byte-identically.
- **Fallback to the scalable stress: `organicFallback: "scalableStress"`** (#722, provisional, default `none` and omitted). Only for a view whose areas are all organic; a mixed view keeps its answer and names the reason in its layout diagnostics. A fresh organic layout whose repair used its whole scan budget is laid out again with `scalableStress`; the answer keeps `scalableStress` in its options and names the fallback in its layout diagnostics. Measured on the 76 organic views: it fires on 5 of the 8 dense import inputs (advisor, works, all, d1000, d2000), where it removes all geometry issues (30 to 238 before) and line-node hits (77 to 28,694 before) at 2.9 to 26 times the area per node box and 0.56x to 0.66x the default's instructions (with the option set the first attempt's repair has a budget of 100,000 scans, not 200,000; the views that stay within their repair used at most 83,540); crossings fall on four of the five and rise on d2000 (219,419 to 298,815); the other 71 views are unchanged. Default answers stay byte-identical.
- **Organic layout: the second layout without forces is skipped when the forces changed nothing** (#722, speedup, answers byte-identical). `organicForces` lays an area out a second time without the forces when the first drawing keeps a geometry issue; when no area took its force continuation, that second layout is the same computation and is no longer run. Dense organic imports cost half the instructions (200 nodes with 380 to 2000 edges: 1.96x to 2.00x, for example 346e9 to 177e9 for 2000 edges); 76 organic views (the organic and default datasets, the vehicle views, the aspects and dense inputs) answer byte-identically, and the 13 default fingerprints are identical. Provisional counter `SearchCounters::organic_forces_taken`.
- **Straight lines without repair: `organicRepair: false`** (#722, provisional, default on and omitted). Off, the repair of organic areas does not move any box: the placement stands as drawn, and the overlaps and lines over nodes it leaves are reported as geometry issues (and counted by `metrics`), not resolved. With `scalableStress`, `edgeRouting: "straight"` and `straightDetours: false` this draws straight centre lines over nodes deliberately: on the five dense inputs 1.0 to 5.1e9 instructions against 1.4 to 10.8e9 with the repair, 0 node overlaps on the dense inputs measured (not guaranteed; mixed organic and layered views are not covered), and fewer line-node hits than d3-force, ForceAtlas2 and fcose on the same inputs (more crossings than d3-force on the three denser ones). Default answers stay byte-identical (76 organic views).
- **Organic drawings continue from the last drawing: `organicWarmStart`** (#723, provisional, off by default and omitted). With it, a `patch` or a compacting `filter` on an organic view keeps the boxes of the nodes the earlier drawing had (only the repair may move one, to resolve a conflict) and places each new node next to the earlier boxes of its neighbours, where an edit without it seeded the whole area again (0 of 200 boxes kept on a new node). A fresh import is byte-identical. Views that are laid out from scratch on every edit (buses, abstraction) are not affected. Numbers: `benchmarks/results/organic-warm-start-723-20261216.md`.
- **A lens request names its rendering, and a regroup reports its containers (#726, ADR 0055 L1 and L2, provisional):** the operation `lens` takes `render: {strategy, as}` as a key of the request; it replaces the lens's own `render` wholesale (the default of a stored lens, `lens: "name"` with `lenses`) for that answer and for the view it opens or switches, advances `lensVersion`, and leaves the lens definition as it was. Members, group ids and reference ids are the same in `layered`, `organic` and `pack`; a form the strategy does not allow (`organic` with `lanes`) is refused naming both, and a `render` that is not an object is refused. A switch with `start: {carry}` answers `containers: {kind, added: [{id, placed: "new", carriedMembers}], removed: [id]}`: the groups the new drawing has (`kind`: `containers`, `lanes` or `bus`) and the earlier one has not, and those that left (empty lists for the same lens again); without `start.carry`, and for a toggle, there is no such key. Measured: a regroup from kind to a relation and back costs 0.93 to 1.17 times a fresh request that parses the same snapshot and keeps no place at 100, 300 and 1,000 persons (`benchmarks/results/lens-regroup-20261216.md`). Requests without `render` and answers without `start.carry` are unchanged (13 of 13 default fingerprints identical). New types `LensRenderKey` and `LensContainersReport` in `packages/engine-client/session.d.ts`.
- **Several layered lens views side by side, and the union of their members (#726, ADR 0055 L3, provisional):** the operation `lens` of a session takes `view: name` (a named layered lens view; without it the one unnamed view answers exactly as before) and a lens takes `subgraph: {seeds, expand?}`, evaluated as in an overview lens (the members, before `filter`; without it the session's whole resident graph). The session's `memory` answer has `lensUnion`: the views, their members each once, `memberRefs`, `shared`, `counts` (how many members are held by one view, by two, ...), the model bytes of the members held once (`bytes`) against held apart (`bytesApart`), and per view its members and bytes; `parts.lensViews` has the drawings. `{op: "lens", close: name}` (`true`: the unnamed view) closes a view and answers `released` (members no other view needs), `kept` and the union that is left; re-defining a view adds before it releases, with `start.carry` as for any switch. Two views of one lens count twice. A view that would take a session with `maxBytes` over its cap is refused as `tooLarge` naming the cap, and no view is closed. Refused naming it: an empty `view`, a `close` of a view that is not open, a set operation in `subgraph`. Not built: the views live in the `EngineSession` (the move into the shared store, ADR 0055 6.9, is open), and a member is still copied into each view's derived graph, so the union is counted, not yet shared in memory. Measured in `benchmarks/results/lens-union-scope-20261216.md`. Tests `lens_union::`, parity cases `lens subgraph ...`.
- **A lens switch that only removes members or an edge kind keeps every shared box with `start: {carry}` (#749, criterion 2, provisional):** where the new derived graph only lost members, groups and edges, the earlier drawing is continued without them (`arqlet_layout::patch_in_place`): every box both drawings have keeps its place and size exactly (tolerance 0), and the answer says `carriedBy: "removal"`, `keptCount` and `kept`. A drawing with a route over a box, an overlap or a geometry issue that the earlier drawing did not have is not taken (by item, not by count); the switch then goes the pins way as before. A group that lost members keeps its size (no compaction). Every entry of `moved` has a `cause`. **Behaviour change:** `carry: "required"` now refuses a switch that only the pins could carry (it was answered by a layout around a few pinned boxes), with `carry was required and the switch did not keep the places: <why>`; ask with `carry: true` to get the pins carry. New public function `arqlet_layout::quality_items`.
- **A lens groups by the rows of a Cypher query: `{by: "query", query}` (#753, ADR 0049 addendum, provisional):** a grouping step of the `lens` operation whose query returns the columns `member` (a node) and `group` (a string, the group `query:<text>`, or a node, which is then the group). A member in several rows has its first row, in result order, as its primary place and the later rows as references; the host controls the order with `ORDER BY` (without one the query layer's deterministic order holds). A member without a row is in `none:<step>`, as for the other steps. The query runs on the query layer over the nodes the filter keeps and the edges between them, with its limits, and reads the model fields and the properties of the content as the operation `query` does (a session's content, or the request's `content: {nodes, edges}` for a stateless `lens`: `o.name`); it composes with the other steps (`group/kind:person`) and renderings. Refused, naming the column, the query layer's message or the missing cargo feature `query` of `arqlet-runtime` (parity builds have it): a missing `member` or `group` column, a `member` that is no node, a `group` that is neither a non-empty string nor a node, a write, a query over the limits, a syntax error. Lenses without the step answer as before; the lens oracle (`examples/lens/oracle.py`) states the rows of its queries itself.
- **The native adapter caps the full-pass reads in flight (#788, provisional).** On an idle Apple M3 more `query` reads at once than performance cores ran slower than one after the other (8 reads: 1873 ms on 32 read threads, 1135 ms on 4, serial 1291 ms; `benchmarks/results/parallel-reads-20261215-idle.md`). `sessionRead` now lets at most `ARQLET_HEAVY_READS` of the reads `query`, `exportRows` and `diffRows` run at once (default: the performance cores, `hw.perflevel0.physicalcpu` on macOS, else half of `available_parallelism`, at least 1); the others wait in the order sent and take no thread while they wait. `neighbourhood`, `details`, `find`, `trace` and a plain `content` are not held back. The rule is by operation, so a short `query` also waits behind full ones. Answers are unchanged (`packages/node/heavy-reads.test.mjs`). Before and after with `benchmarks/parallel-reads.mjs` on a machine under load 50 to 64 (not decisive): `benchmarks/results/heavy-reads-cap-20261215.md`. Step 1 of the issue (writes do not wait for reads) is not built; its acceptance tests are in `packages/node/pinned-reads.test.mjs`, skipped, with the plan in the same file.
- **Held revisions: `hold` and `release`, and `diffRows` against a held base or head** (#788, #813; ADR 0057 D1 and D4, slice 1, provisional; with no hold nothing changes and nothing is charged). `{"op":"hold"}` keeps the revision the session stands at and answers a key (`h1.<revision>.<content>.<sequence>.<epoch>.<serial>`), `bytes` and `expiresMs`. A read names it with `hold` (`exportRows`, `query`, `neighbourhood`, `details`, `find`, `content`) and answers byte-identical to the same read taken at that revision, whatever writes follow. `diffRows` takes `base: {hold}` and `head: {hold}` and equals the diff against the rows exported at that revision. `{"op":"release","hold":key}` lets go of it. A key that is gone is refused `{"error":"gone","reason":"released"|"expired"|"restarted"}`, never answered from a newer revision (`import`, `load`, a lost session and a restarted backend give `restarted`). Each hold has a key of its own (two holds at one state are two; a release ends one). A hold expires after 60 s without a read that names it, by the `nowMs` the host sends (a hold made before the first `nowMs` has `expiresMs: null` until then; a `nowMs` that is no whole number is refused) (`@arqlet/node` and the engine client add it). One budget counts kept and held revisions together (the store's `RevisionBudget`, or `holdBudget` for a session of its own; the default holds none): a hold over it is refused `overBudget`, a hold is never evicted (budgets are `u64` end to end, also in WASM; a hold that outgrows the budget as writes move on is reported as `overBudget` in the write's answer, every kept revision is evicted first, and a new hold is refused), and a write's `evictedRevisions` names unheld revisions only. `memory` lists `holds` with their bytes. Native Node, WASM (`session.hold()`, `releaseHold`, `holdBudget`) and the sessions process give the same answers (`tools/platform-parity.mjs`). Not in this slice: the per-revision row-hash cache (a held diff base is hashed again on each call), more row kinds.
- **Pinned reads never delay a write; a held revision weighs what it does not share; over the budget the oldest unpinned revision is evicted (#788 step 1, ADR 0054 S0, provisional).** The native adapter's `sessionRead` now takes the session's revision on the calling thread (an `Arc` clone, `SharedSessionStore::pin`) and answers from it (`run_at`), whatever is published meanwhile; the loader's `orderedCalls` lets a write pass the reads before it once they have pinned (a session that a write edits in place still makes reads wait, as before). A read that needs a structure only the writer can build is answered the usual way while its revision is the published one, and refused as `superseded` with its number when it is not. `SharedSessionStore::set_revision_budget({count, bytes})` (default: keep none) keeps replaced revisions for reads that name them (`expectedRevision`, a rows cursor, `expectedContentRevision`): such a read answers from that revision byte for byte as the same read issued serially at it; one that names an evicted or never-held revision is refused with its number (`error: "stale"`, `revision`, `publishedRevision`), never answered from a newer one. A kept revision weighs what it does not share with the published one, by part (`RevisionWeight`: unshared chunks, spines and tombstone bits, the flat form, the compact twin, the rest), and that weight counts in the session's book. Over the count or the bytes the oldest unpinned revision is evicted and the write's answer says so (`evictedRevisions`). `memory` answers `revisionsHeld` and `revisionsHeldBytes` when replaced revisions are held. Without a budget and without pinned reads nothing changes in any answer. Tests: `shared_sessions` (`a_pinned_read_answers_as_serially_at_its_revision_while_writes_go_on`, `over_the_budget_the_oldest_unpinned_revision_is_evicted_and_reported`, `a_kept_revision_weighs_what_it_does_not_share_by_part`), `packages/node/pinned-reads.test.mjs` (no longer skipped); measurement `benchmarks/results/pinned-reads-s0-20261216.md`. Review fixes: the engine alone decides what is pinned (`pin_read`, `is_shared_read`; a read with `timings` is not, and keeps the write behind it); `run_at` answers from the pinned `Arc` or lets the writer answer under its lock only while the session stands at that revision's key, else `superseded` with the number; with no budget nothing is kept for pinned reads; with a budget a pin that ends evicts at once and the next write reports it; a write's answer carries `overBudget` ({revisions, bytes}) when everything held is pinned; a named read while no revision is published is refused by number; weights are `u64`, and the compact twin no longer counts chunks it shares with its source (chunks shared between two held revisions are counted in each, so the sum is an upper bound). A node read that names a kept revision is pinned to it (`setRevisionBudget` on the native engine). Known limit: a pinned read whose structure is cold and cannot be built from the pinned revision alone (`prepare_read_shared` builds only into an empty store; a partial or stale store, an open build, a property index a query builds for itself) is answered by the writer under its lock, only while the session still stands at that revision, so it serializes with writes; otherwise it is refused `superseded` with the revision number. No writer-free build exists for those yet.
- **Row hashes cached per held revision; `flat`, `dense` and `hashes` counted in `memory`** (#788; ADR 0057 D3, provisional; with no hold nothing changes). The first `exportRows` or `diffRows` that names a hold makes a table of the row hashes of that revision; later reads and diffs against the same hold compute no hash, and answer byte-identical to the cold read. A write after the hold does not touch the table; `release` frees it. `memory` lists per hold `base`, `flat`, `dense` and `hashes` (sum: `bytes`) and `holdsBytes`; the table is charged to the hold budget whole, built or not, from the hold on, in the portable byte model (`u64`, the same natively and in WASM; 104 bytes a row), so a hold that would not fit with it is refused `overBudget` and a read cannot take the budget over. A repeated `diffRows` against a held base was 1.6 times faster with a live head and 4.1 times with a held head (loaded machine; `benchmarks/results/revision-caches-0057-20261218.md`). One table per revision (not per chunk).
- **Deep container chains: the geometry check no longer tests all pairs of nodes, and the route repair no longer compares ids per box** (#806; pure speedup, answers unchanged). `validate_geometry` found the unrelated pairs that overlap or come too close with a loop over all pairs of nodes (n squared); it now walks the containment in two subtrees at a time and does not enter two subtrees whose boxes are apart, so a valid layout costs steps linear in the nodes (a test pins the step count on a chain 2000 deep and compares the pairs with the old loop on random layouts). `repair_raw` (routing) looked up the containment span of the route's ends and of each box by id for every route and box; the spans of the boxes are read once and those of the ends once per route. Depth 5000 of the reproducer: 66.4 to 44.1 billion instructions retired. Measurements: `benchmarks/results/deep-chain-806-20261217.md`.
- **Nested containers thousands deep import without overflowing the stack, and without the quadratic scans along the chain** (#806; pure speedup and robustness, answers unchanged). A generated chain of nested containers at depth 3000 aborted the main thread (and a test thread) with a stack overflow in `place`, which recursed once per container level; it is now an explicit stack (`place_enter`, `place_after`). The scene's `absolute` walks up to a known rectangle and back down without recursion. Depth 3000 and 20 000 import on the main thread (native and WASM stack alike). The quadratic work along the chain is gone: `flow_axis` and the area of an edge (`edge_choices`) meet the two ancestor chains by their levels, `absolute_all` and `validate_geometry` walk over node indices (no set of ancestor ids per node, which was O(n x depth) memory), `fit_containers` finds each depth once, `Graph::nearest` reads the parents in one pass instead of a node scan per step, and the label and metric checks ask `Exclusions::excludes` instead of building the set of containers of both ends per route. Measurements: `benchmarks/results/tree-scans-806-20261216.md`.
- **More row kinds: `membership` and `unresolvedEdge`** (#813; ADR 0057 D5, provisional; without `kinds` every answer is unchanged). `exportRows` and `diffRows` take `kinds` (default `["node","edge"]`). `membership` rows are the (dimension, group, node) pairs; `unresolvedEdge` rows are the unresolved edges a session kept (the import's `appearance.openEnds` not `hidden`), else the read is refused `kind not kept` with the omitted count. A base row of a kind not asked for is refused. `rowsToChange` applies pairs as replaced groups of `memberships`; a group the session does not declare and every unresolved edge row answer `{ok: false, expressible: false}`. Graph-level data stays a refusal (`kind graph is not built`; ADR 0045 open question 14). `RowPageRequest.kinds` and `RowKind` in the engine client types. Same answers on native, WASM and Node.
- **Row export: the cost of a page measured at 500 thousand elements** (#813; no engine change). `exportRows` pages (limit 1000) take a median 6.8 ms and `diffRows` against the whole export 0.77 s on a loaded Apple M3, release build, so the per-page scan needs no index on this evidence. Driver `benchmarks/row_page_scan.py`; record `benchmarks/results/row-page-scan-20261217.md`.
- **Build buffer: progress, cancel and a process-wide cap** (#838, ADR 0045 I12, I5 and S4; provisional; existing answers unchanged). `build` has two new actions: `status` answers the counters of the open build (`next`, `nodes`, `edges`, `bytes`, `cap`; the same request gives the same answer), and `limit {processBytes?}` sets (a number), removes (`null`) or reads the cap on all open builds of the process together, with what they hold (`held`). An `append` that would take the sum over it is refused `tooLarge` with `scope: "process"`, `cap`, `held` and `wanted`, and the build is unchanged; a build gives its bytes back at `seal`, `abort` or when its session is dropped. `append` and `seal` look at the call's cancel flag (the Node adapter's `CancelToken`) before they change anything and answer `cancelled`, the buffer as it was, so the same batch or seal can be sent again; WASM cannot set the flag during a call. `session.build.status()`, `session.build.limit()` and a `signal` on `build.append` and `build.appendColumns` in `@arqlet/engine-client`. The measured size above which a host reloads instead of applying a delta is in `docs/specification.md` (`benchmarks/results/reload-threshold-838-20261217.md`).
- **Build buffer: checkpoint and resume, and a chunked buffer** (#838, ADR 0045 I4 and I7, ADR 0046; provisional; existing answers unchanged). In a framed call (WASM `runFramed`, native `framed`; the backend's HTTP has none) `build` `checkpoint {meta?}` answers the open buffer as a file beside the answer and leaves the build open and unchanged: an `ARQB` file of kind 4 with the entities sorted by id (bytes), the ports, the payload the build holds and the host's text (`meta`, up to 4096 bytes), so the same content gives the same bytes whatever the order and the size of the batches were. `build` `resume {bytes: true}` reads such a file and opens a build that holds what it held (`build.resumed`, `build.meta`; `budget`, `maxFileBytes` and the process-wide cap apply to what the file holds; a damaged or foreign file is refused `badBinary` and opens nothing); `append` goes on with `seq` numbered from 0 again. A build checkpointed after any batch and resumed in another session seals to the same answer, `export`, `exportRows`, `content` and snapshot file as the straight build. `session.build.checkpoint()` (`answer.file`) and `session.build.resume(file)` in `@arqlet/engine-client`, with their types. The buffer keeps its nodes and edges in the chunked lists of the source form (no spare room of a growing vector); the result, measured on a loaded machine, is in `benchmarks/results/chunked-build-838-20261217.md`.
- **Lookup index over several sources (#838, ADR 0045 I10 and S2; provisional; existing records and answers unchanged).** `build` `seal` takes `index: true` or `{source?, name?, qualified?}` (`name` and `qualified` are `"label"` or `"payload:<key>"`) and makes a compact read-only index of the sealed nodes: id, kind, name and qualified name, about 75 to 78 bytes per entity in memory (`benchmarks/results/lookup-index-838-20261217.md`, loaded machine). The operation `lookup {text, by?, limit?}` finds the entities that carry the text as id, name or qualified name (exact bytes: no case folding, trimming or separator rules) in the session's own index and in every index it opened, and answers `count` and `ambiguity` (the number of carriers), `perSource` and the `matches`; an index of an earlier state of the session (a write moved the source) is not asked and is named in `stale`. `openIndex {bytes: true, source}` (a framed call) opens an index file or a snapshot record, reading only the index, in a session that holds no graph; `closeIndex {source}` drops it; `exportIndex` writes the session's own index as a file of its own (`ARQB` kind 3). The binary record carries the index as the optional section `LIDX` (not `REQUIRED`; written when the session's own index describes the state exported, restored as `self` by `load`); a record without one is the same bytes as before. `arqlet_model::lookup` (`LookupIndex`, `MultiIndex`) and `arqlet_model::binary::{encode_index, decode_index}` have no dependency, so the query crates keep their isolation. `session.lookup`, `session.openIndex`, `session.closeIndex`, `session.exportIndex` and `session.build.seal({index})` in `@arqlet/engine-client`. `storeChangesSince` (ADR 0042) needs no engine operation: `changesSince` and `change` serve and apply it, shown by `store-changes-since.test.mjs`. Opened indexes are charged to the `sessionLimit` byte cap (`tooLarge`), `lookup` builds only the rows of its `limit`, and the record is written from the shared index without a copy. Not yet: a `kinds` filter, a `GraphStore` over the index, an index kept current by writes, case-insensitive keys, the join of ADR 0058.
- **Kept query index: no position per edge** (#839, #605; provisional): `ModelIndex` stored `(position in the graph, source, target)` for each resolved edge, 12 bytes; it now stores `(source, target)`, 8 bytes, and the positions only as a list once an edge was left out (unresolved) or a patch renumbered them (while every edge is at its own place, the position is the edge's number). `arqlet_query::EdgeRow::ends` is `&[(u32, u32)]` (was `(u32, u32, u32)` with the position unused). Answers are the same (the tests of both crates, including the patched-against-rebuilt comparison). `queryCache` of the 180,000-node generated graph after the six reads 24,345,876 to 22,745,876 bytes (-6.6 %), the session's `memory` total 45.67 to 44.07 MB. Figures: `benchmarks/results/import-peak-839-20261217.md`.
- **Import peak: the selection reads ranks, not id strings** (#839): `select_connected`, which chooses the nodes of a bounded import, kept a map of every id to a set of cloned neighbour ids (190 MB of the peak on 180,000 nodes and 400,000 edges); it now reads the ids by reference and the neighbours as a sorted pair list by rank in id order. The selection is the one by ids (a test compares it with the earlier code on graphs with cycles, self-loops, parallel edges, ties and isolated nodes). Peak live heap of the import of the 180,000-node generated graph 618.0 to 429.2 MB (-30.5 %), of the same shape with short ids 287.7 to 209.5 MB, flat and compact; what the session holds is unchanged. Figures: `benchmarks/results/import-peak-839-20261217.md`.
- **Focus set as one block of the single-pass placement, behind `focusBlock` (#855, provisional, off).** With `focusSet` and `focusBlock: true` the view derives one container of the root area (`focus:block`, kind `focus`, no label) that holds the set's top-level members, so the single-pass arrangement reserves its space before it places the others: no non-member can stand inside the set's area (by construction), the view stays on single pass, and a graph with bus lines is no longer refused (bus lines drawn as buses, taps complete, 0 line–node hits on the checked views). The scene shows the block as a container node; members are its children and are not faded. Growth through `configure` holds the members' places across the flow exactly; along the flow the single-pass arrangement sets the rank bands, so members can move and the `start: {carry}` answer lists them in `moved` (the old path of #843 keeps tolerance 0). A host pin on a member is refused with `focusBlock`. Without `focusBlock`, output and the refusal on bus graphs are unchanged. With `focusBlock` there is no fallback to the earlier path: a request whose members are not all held (a member nested in a container or in `groups`, selected out of the view, or fewer than two members, also on graphs with bus lines) is refused by name, as is a real node with the id `focus:block` and a host pin on a member or on `focus:block`; with `communities` that absorb members the request is refused by name too (found at 10 and 30 on a 60-node ring; held at 100). The block exists only in the view: the source graph, the digest, `find` and `exportRows` do not have it. Clearing the set (or shrinking it to two) leaves no stale place.
- **Hold the layers of the old members, measured and dropped (#855 step 2, option A).** Keeping the layer of every member that a growing focus set already had (new members take layers beside them) gave zero movement in 8 of 25 growths against 6 without it, with smaller shifts in 10 but area worse by up to 48 % in some views; no option is added, the record is `benchmarks/results/focus-hold-layers-20261216.md`.
- **A fold for the chunked source and a compaction that removes its tombstones: the host asks for them, the answers of the writes recommend them (ADR 0054 S1, provisional).** The new operation `fold` publishes the chunked source of an unbounded session (the graph after the fifth deferred write of a stretch) as the next revision with an empty delta: every read (`query`, `find`, `neighbourhood`, `details`, `exportRows`, `diffRows`, `export`, `digest`, `content`) answers byte for byte as on a session that did not fold, the content and the digest stay, the revision number advances. The fold keeps the tombstones and every position, so it rebuilds no chunk (every chunk keeps its `Arc`, also after removals spread over the whole list; O(chunks), 240 M instructions at 1M). `fold` with `compact: true` also removes the tombstones: the live entries are numbered from 0, the id tables follow, the chunks in front of the first tombstone keep their `Arc` and every chunk behind it is rebuilt (about 3.5 G instructions at 1M whatever the delta; #890). The answer's `fold` says what happened: `delta`, `compacted`, `tombstones` (left) and `tombstonesRemoved`, and per list the chunks `nodeChunks`, `nodeChunksTouched` (changed by the writes since the last fold) and `nodeChunksKept` (the same allocation as before the operation), likewise `edgeChunks*`. A fold runs in the writer beside the readers and publishes in one step; a read pinned to the previous revision keeps answering from it (S0). `expectedRevision` is checked as a patch checks it. A session whose source is not chunked, or has no delta (and, for a compaction, no tombstone), is not folded (`folded: false`, `reason: "notChunked"` or `"emptyDelta"`, nothing published). The engine never folds or compacts on its own: the answer of a write to a chunked source that asks for them (`recommendations: true`; without it every answer is what a flat source gives) carries `foldRecommended: true` once the writes since the last fold touched 5 % of the live elements (`FOLD_RECOMMEND_PER_MILLE`) and `compactRecommended: true` once the tombstones reach 5 % of the positions (`COMPACT_RECOMMEND_PER_MILLE`; both set from `benchmarks/results/fold-s1-20261216.md`), and `memory` with `recommendations: true` answers `fold` (`delta`, `base`, `recommended`, `tombstones`, `positions`, `compactRecommended`) while the source is chunked. No default answer changes. A plain fold keeps the query store and the weights; a compaction drops them and, under a `maxBytes` cap, is refused with `tooLarge` when the new source beside the old one would not fit. A cursor of `exportRows` or `diffRows` made before a fold is refused as stale (the fold publishes a revision). The JS session has `fold({compact?, expectedRevision?})`, `patch(…, {recommendations})` and `memory({recommendations})`, with types. Tests: `crates/runtime/tests/fold.rs`, `patch::fold_tests` (pointer identity on random write streams against the flat twin); the parity case `fold session` of `tools/platform-parity.mjs`; measurement driver `crates/runtime/examples/fold_cost.rs`.
- **Acceptance tests and a measurement for writes by index on the `now` path (ADR 0054 S2, first slice, provisional).** `crates/runtime/tests/now_path.rs` and a case of `tools/platform-parity.mjs` pin what a `patch` with `layout: "now"` and `changeNodes`, `changeEdges`, moves, `removeEdges` or `removeNodes` must answer: the rows, digest and exported graph of a twin that took the same writes deferred and of a fresh import of the result, pinned readers (S0) unaffected beside the writes, no write seen half applied, and every refusal named with the session unchanged. No engine behaviour changes: a change by index still copies the list a published revision holds (about 185 M instructions for the nodes and 590 to 630 M for the edges at 180,000 nodes and 400,000 edges); moving that copy into the delta needs layout loops on chunks (#550 item 3). The patch phases `apply.changes` and `apply.drop_edges` are recorded, and `regress_551` has an `s2` operation. Measurement: `benchmarks/results/write-s2-20261216.md`.
- **Browser worker: streaming compile and a `ready` message** (#879). `worker.js` compiles the engine while it downloads (`WebAssembly.compileStreaming`) when the server sends `application/wasm`, and falls back to the buffer path otherwise, with the same answers. Before the first answer it posts `{ready: true, startMs, streaming}` (typed as `WorkerReady`): the engine's own start time. The integration guide says the HTTP cache applies only with validators or a cache lifetime on the module.
- **Phase timings account for the whole time of an import** (#880, provisional). `timings` gains `reroute` (the routes made after the layout), `assembly` (a pass's setup and the snapshot made of its placement), `corridorGaps` (the corridor-clearance gaps), `edgeStyles` (straight and octilinear edges, the orthogonal routes around them), `exchange` (reading the request, writing the answer), `prepare` (an import's selection and first projection), `finishing` (labels, bundles, ports and boundary crossings of the finished routes), `abandoned` (a single pass that failed and was laid out again) and `other` (what no phase accounts for). `buses` now includes the bus lines' own steps (roots, nodes, bars and lines), which ran outside every timer, so it is no longer about 0 where bus lines are drawn. `repair` no longer counts the placements it makes again (they are `placement`). The answers are unchanged. Test `timings_accounting.rs`: on generated bus networks, `other` is at most 5 % of `total`.
- **A second `workerRun` on one worker is refused** (#881). One `workerRun` serves any number of sessions and overview sessions, whose requests run in the order sent; `workerRun` and `workerRefineRun` on a worker that already has a wrapper now throw instead of mixing request ids. Rule in the typings and the integration guide.
- **Routes that stand for several edges count them by kind** (#882, provisional). A scene route that stands for collapsed content (communities, closed containers, lens groups) carries `kinds`, the number of its edges per edge kind (`{"calls": 3, "reads_from": 2}`, keys sorted); the counts add up to `weight` (the edges in the route's own direction); `backKinds` counts the edges the other way by kind and adds up to `backWeight` (omitted when there are none). A route that stands for one edge omits the key, so answers without aggregated routes are unchanged. Overview `mergedEdges` entries carry `kindCounts` (edges per kind, adding up to `count`). The columnar scene encoding does not carry `kinds` or `backKinds` yet.
- **A work budget for a layout: `layoutWorkBudget`** (#884, provisional, default none and omitted; named apart from the `workBudget` of refine, estimate and overview requests). A layout option counted in deterministic units (never wall time, so every platform and thread count answers alike): the repair's scans, the router's steps and the work units of an `octilinearRefine` refinement, each phase against the same number. A layout that reaches it is refused, not answered with a partial drawing: `{"ok": false, "error": "layoutWorkBudget: reached in repair: N scans of M", "code": "workBudget", "phase": "repair", "work": N, "budget": M}` (phase `repair`, `placement` or `routing`); the request's snapshot or session stays as it was, so the host can lay the view out with a cheaper strategy. One budget per layout: a failed single-pass attempt and the layout after it, the areas of an octilinear layout and, with `separateContainers`, the containers (added per level in the level's order, so any thread count refuses alike) count together. A budget the layout stays within gives the answer of no budget (the options carry it). The other placement code is not counted. With `organicFallback` the refusal comes first (the fallback does not run).
- **Bus lines: drawing the bars and taps no longer scans every box and edge per bus and per tap** (#885; pure speedup, answers byte-identical). `bus_line::draw` found a bus's edges by a scan of all edges, and checked each bar lane and each tap candidate against all boxes (string set lookups first); it now indexes the edges per bus and the boxes in a grid, and tests geometry before membership. On generated networks of `busLine` buses (`benchmarks/bus_network.py`, 8 ECUs per bus) the octilinear drawing of 100 buses takes 33.5e9 instructions instead of 9.8e9 after the first step and 7.0e9 after the grid, of 200 buses 152e9 instead of 30e9; organic 200 buses 59.8e9 to 39.0e9; layered 200 buses 29.3e9 to 23.1e9.
- **Bus lines: the exact middle of a bus network is found by searches over indices** (#885; pure speedup, answers byte-identical). A bus network without a gateway (no node on three buses) takes the member whose farthest member is nearest as its root, one breadth-first search per member; each search built maps of strings and sorted the neighbours of every member. The searches now run over integer indices (a level does not depend on the order of the neighbours). On generated networks of `busLine` buses without a gateway (`benchmarks/bus_network.py`, 8 ECUs per bus), 200 buses (about 1,700 nodes) take 2.0e9 instructions instead of 23.1e9 layered, 8.6e9 instead of 29.7e9 octilinear and 18.0e9 instead of 39.0e9 organic.
- **Octilinear star: the spread of a node (its distance sum) is computed once** (#885; pure speedup, answers byte-identical). Choosing the middle of a group compared the spread of nodes, a search over string maps per comparison; it is now one search over indices per node, memoized.
- **Straight edges: `apply_straight_edges` looks up ports, routes and parents once, and finds the nodes a straight edge may enter in a grid** (#885; pure speedup, answers byte-identical). It searched the port list, the node list and the route list for every edge and tested every node against every straight segment; it now builds the lookups once and takes the nodes whose box meets the segment's box from a grid (`box_grid`, shared with the bus bars). Metro-style views (explicit buses, straight routing): 200 lines 17.1e9 to 15.7e9 instructions octilinear, 38.4e9 to 35.7e9 layered; the rest of its cost is the findings it formats for edges that pass nodes in the intermediate drawings.
- **Straight edges: the findings for a segment that passes through a node, and the detour of a blocked segment, look at the nodes along the segment** (#885; answers byte-identical, tested on 40 generated bus networks). `styles::apply_straight_edges` tested every straight edge against every node (and built the text of a finding for each pair) and pulled blocked routes taut around all nodes; with `straightDetours` (on in these requests) that was edges times nodes. Now the grid (`BoxGrid::near_segment`) gives the boxes in the cells the segment passes. Metro networks (`--style lines`, 200 lines, 1,142 stations): 3.3 times fewer instructions layered, 5.2 times octilinear, 2.6 times organic; bus bars unchanged. Record: `benchmarks/results/bus-cost-885-20261217.md`.
- **Marks of what changed since a revision** (#886, ADR 0023 and ADR 0054, provisional; answers without the option are unchanged). `changesSince` with `marks: true` answers `{ok, sequence, since, marks: {nodes, edges}}` with the ids added, changed and removed since the revision `sequence`, sorted bytewise and netted over the writes (added then removed is nothing; removed then added is changed). A host can badge them, filter to a changes-only view, or list or draw the removed items as ghosts from the scene it drew before (a removed item is listed by id only). The first `changesSince` with marks arms the recording: from then on a write that removes nodes records beside its group what the removal took along (the nodes below, the edges at them: one pass over the graph, only for such a write); before it, writes cost what they did, and a marks range that contains a removal made before is refused by name (ask for marks at the baseline, then write). The marks themselves read the log only, so they cost the size of the change. A revision the log no longer holds, or never had, is refused with its number (`revision`). A view over a shared source answers it from its source without catching up. `session.changesSince(sequence, {marks: true})` in `@arqlet/engine-client` (typed). A `clear` or `dropKeys` of the content marks the nodes and edges whose properties it took (found when the write is made, once armed); `loaded` and `evict` mark nothing (they say what the session holds in memory of content its host keeps, not what the content is). What writes took along is kept in a budget of its own (16 MB), apart from the change log's: a large removal never makes the log forget a group, so a replica on the plain `changesSince` is told what it was told without marks; a write whose cascade does not fit is refused for marks only, by name. The arming belongs to the session object: a `load` into the same session keeps it (the log starts over), a new session starts unarmed. Not netted by value: an item changed and changed back stays changed. Tests `crates/runtime/tests/change_marks.rs` (expected answers from a diff of `exportRows` of the two revisions), platform parity.
- **Playground: a click on the empty background or Escape clears the selection.** The single selection, the multi-selection and the selected route are cleared together, so the dimmed routes are drawn normally again (the layout view, also from afar; the cluster overview clears its selected cluster with Escape). A pan that ends over the background keeps the selection.
- **Engine client: a binary snapshot record loads on the native engine** (#902). The client finds the framed call of a session as `runFramed` (WASM) or `framed` (`@arqlet/node`), so `createSnapshotRecord(..., {binary: true})`, `exportBinary` and `restoreBinary` no longer answer "The engine has no framed call" on the native engine. A test makes and loads the record on both engines and compares the answers.
- **Engine client: `batch` and `diff` on a resident session loaded outside the wrapper** (#903). `createSession(() => handle, {resident: true})` over a handle that was loaded with a raw `load` (a binary record) refused `batch` and `diff` with "Nothing imported yet." The wrapper now sends them to the engine, without an expected revision where it holds no state, and the engine answers as for the raw request.
- **`filter`: rows of a node that a compacting filter hides are ignored** (#904). `nodeRows` naming a node that the filter takes out of the view answered "Rows name an unknown node"; the rows now wait for the node (they apply again when it is shown). A refused `filter` changes nothing: a test sends refused filters through `dispatch` and a session, and the next request answers as if they were never sent. The default output is unchanged.
- **Provisional: `overview` on a session loaded from a snapshot or a binary record needs no graph (#905).** A session that has no overview of its own yet takes the source graph of its snapshot (shared, not copied) when the request carries none, so a host never sends the graph JSON again after `load`; `start.nodes`, lenses and options work as with a graph, and the answer equals that of a session sent the graph (unresolved edges are not in the snapshot's source, as at import). A snapshot without its source graph, or a compact or partial one, is refused by name. Not yet: `openSource` from a record (lens views on a record).
- **Provisional: `openSource` from a binary snapshot record, so lens views on a record need no graph either (#905).** `openSource(null, {record, lenses?, id?})` (WASM engine, worker and native Node module; `SharedViewStore::open_source_record`, WASM export `lw_source_open_framed`) opens a source on the whole source graph of a record made by `export` with `format: 'binary'`; its views, lens views included, answer as those of a source opened from the graph, and its weight is the same. A record made lean, a compact or partial one, a record with `graph` or `lensSet` beside it, and a file the engine refuses are answered by name; nothing is opened then. The record's drawing and content are not taken. `record` is typed in `OpenSourceOptions`.
- **Overview: `canonicalOrder` makes the overview independent of the session's history (#906, provisional)** The overview option `canonicalOrder: true` orders the graph's nodes and edges by id before the overview is made, so the same graph and start give the same bytes whether the source was patched from an earlier graph or opened at this one (lens views too; test `overview_history::`). Without it nothing changes: the overview follows the lists' order, and a patch appends what it adds. Import and layout answers do not read the option. Cost: one copy and sort of the graph per lens.
- **Overview: `start.settle: "changed"` settles only what changed (#907, provisional)** An overview started from the previous revision (`start.nodes`) grew its root radius every revision, and `start.settle: true` kept the size at the cost of nearly a fresh layout. With `settle: "changed"`, only the containers that gained, lost or moved nodes, and their ancestors, settle: in each of them the children that kept their radius stay exactly where they are, the new ones and those that changed radius settle among them (a short, cool simulation), and the container is centred on its children again. Unchanged containers cost nothing, so the work follows the change. Without the option nothing changes (`true` and `false` as before). Measured in `benchmarks/results/overview-bounded-settle-907-20261217.md`.
- **Lens parent rows and a groups delta (#908, #909).** A lens may give its hierarchy as `parents: {nodes: [[nodeId, parentId]], containers: [[id, parentId, label]]}` (host containers that exist in that lens only) with the answers of the same hierarchy as `groups`; `setLenses` takes `{parentsDelta: {nodes?, removeNodes?, containers?, removeContainers?}}` for a registered lens. Open views keep their definition until opened again.
- **A groups delta for `setLenses` (#909).** An entry `{parentsDelta}` changes the parent rows of a registered lens (changed parents, added and removed containers) instead of sending the whole definition again; the result is the full definition's key and answers, a refused delta changes nothing, and open views are not changed (they must be opened again).
- A `parentsDelta` merges the sorted typed rows with the delta (no JSON value of all rows is made); the cost is still O(rows) for the merge and the key hash, not O(delta). Duplicate ids in a delta are refused, and `[n, null]` is no row.
- **Provisional: lens definitions and overview places in the binary snapshot record (#910).** `export` with `format: 'binary'` takes `lenses` (name to definition) and `overviews` (lens name to the columns `ids`, `x`, `y`, `r`, `parent` of an `overview` answer; `exportBinary({lenses, overviews})` in the session client) and writes them as the optional sections `LENS` (JSON) and `OVWP` (binary columns: ids as indices into a string block of the section's own, so it streams with #944's writer and reader and gives the same bytes either way; positions as raw f64, parents as indices; bit for bit what was given; a place that is its own ancestor is `badBinary`; the reader keeps indices, not a string per place, and the section counts in the byte cap), which are not `required`: a record without them is the record of before byte for byte, and an engine of the same format major that does not know them ignores them (no format number moves, ADR 0046 section 7). `load` answers `lensState` and the new operation `lensState` (`lens?`) gives the definitions or the places as `start`; `openSource(null, {record})` registers the lenses (the request's own go over them, by name), answers `record`, and `source.lensPlaces({lens?})` gives each lens's places as `start` for the next revision. Nothing is laid out; views are not stored. Ids the graph no longer has are ignored and listed in `continuation.ignored`. Columns of different lengths, a lens the overview does not read and a JSON export with these fields are refused by name. Typed in `wasm-client.d.ts` and `session.d.ts`.
- **The binary record is exported and loaded in chunks, without a buffer of the whole file** (#911, provisional). The file is the same, byte for byte. Rust: `EngineSession::export_stream(request)` answers the `export` with `format: "binary"` (with `size`) and a `RecordWriter` that gives the file with `next_chunk(max)`; `EngineSession::record_loader(request)` gives a `RecordLoader` (`feed`, `finish`) and `run_loaded(request, decoded)` ends the `load`; in `arqlet_model::binary`: `RecordWriter`, `encode_snapshot_chunks`, `SnapshotReader`, `Crc32c`. The writer writes the string table and the layout state again from the snapshot instead of keeping them, so it holds one section at a time and a copy of the snapshot as it was (its graphs are shared). The reader keeps the string table and the section it is reading; it refuses as soon as the file shows it (the request's `maxFileBytes` at the header, the byte cap once the table is in, another engine version at `META`) and needs `META` and `STRS` first and the sections of one graph together, as every writer of this crate writes them (`decode_snapshot` reads any order). WASM: `lw_record_export_open`, `lw_record_export_next`, `lw_record_export_close`, `lw_record_load_open`, `lw_record_load_feed`, `lw_record_load_finish`, `lw_record_load_close`, and `exportChunks` and `loadChunks` on the session handle of `@arqlet/engine-client` (a chunk copied through linear memory at a time, at most 1 MiB for a load). `@arqlet/node`: `session.exportChunks(request, {chunkBytes})` resolves `{answer, size, chunks}` with `chunks` an async iterable of `Buffer`s, `session.loadChunks(request)` gives `feed(chunk)`, `finish()` and `abort()`, on the native engine and on the WASM fallback. Peak memory against the buffered path: `benchmarks/results/record-stream-911-20261217.md`.
- **Record streams are guarded and bounded** (#911 review). `export_stream` answers `badRequest` for anything but `{"op": "export", "format": "binary"}`; a session holds at most 16 open record streams (exports and loads together), another is refused as `tooManyRecords`; closing a session drops its open streams (native and WASM); the native `next` and `feed` tasks catch a panic like the other calls; in `@arqlet/node`, `feed` and the export's `next` go through the session's queue, so a `feed` that is not awaited is not overtaken by `finish`.
- **Memory estimate of an import from counts** (#912, provisional): `{op: "estimate", counts: {nodes, edges?, columns?, lenses?, idBytes?}}` answers `{ok, estimate: {kind: "counts", residentBytes, peakBytes, residentBytesHigh, peakBytesHigh, counts, model}}` before there is a graph, through `dispatch`, a session and the engine client's `session.estimateCounts(counts)` (typed `ImportCounts`, `ImportCountsEstimate`). A model per node, per edge and per id byte, fitted to 28 measured imports (the 13 benchmark datasets, synthetic, code and full graphs, and generated shapes up to 1,000,000 nodes and 2,200,000 edges): measured over model 0.78 to 1.64 (resident) and 0.86 to 1.73 (peak), so the `High` figures (the model times 1.65 and 1.75) were at or above every measured import. Columns and lenses are added from earlier measurements, not from the sweep. Integer arithmetic: the answer is the same on every target (parity cases `estimate from counts`). Error per dataset and what the bounds do not cover: `benchmarks/results/memory-estimate-912-20261217.md`. The estimate of a request that carries its graph is unchanged.
- **A full reload as a bulk import: column batches for the build buffer** (#913, ADR 0045, provisional). `build` `append` takes `columns`, the columns of `arqlet_model::GraphColumns` by name (`nodeIds`, `nodeKinds`, `nodeLabels`, `nodeParents`, `edgeIds`, `edgeKinds`, `edgeSources`, `edgeTargets`, `edgeWeights`; the one column contract for TypeScript, Python and Rust hosts, in the integration guide), and `ports` and `edgePorts` rows; `begin`, column batches, `seal` gives the session `import` of the same graph gives, byte for byte, for any batch size. A framed `append` with `bytes: true` takes the batch as a binary frame (one string table and little-endian `u32` columns, `crates/runtime/src/build_frame.rs`), written by `encodeColumnBatch` and sent by `session.build.appendColumns` (WASM `runFramed`, native `framed`, JSON columns over HTTP); Rust hosts call `EngineSession::build_append_columns` with a `GraphColumns`. Refused by name: a column of the wrong length (`Column length mismatch`), a damaged frame (`badBinary`); a duplicate id across batches and an unknown end are refused at the seal as `import` refuses them. Time and peak memory against the import of the JSON: `benchmarks/results/bulk-columns-913-20261217.md`.
- **Tests: an additive `patch` on a session loaded from a binary record costs the same on any graph size** (#914). The allocator bytes and calls of the second request stay within 5 % at 10 000, 40 000 and 160 000 leaves (18 MB, 180 000 calls). A patch that removes edges still pays a base that follows the graph (about 300 bytes per node), pinned as before; an overview after a patch on a loaded record equals that of the patched graph sent whole.
- **Pinned: the cost of a small delta on a session loaded from a binary record** (#914, test only, no engine change). `crates/runtime/tests/delta_on_loaded_record.rs` counts the allocator's bytes and calls (not time, so it holds under load) of `patch` and of `batch` (begin, write, commit) on a record of 20,000 and of 80,000 leaves: the part that follows the delta (a delta of 1 % less a tiny one) is the same on both graphs (ratio 1.03 to 1.07), and the whole request grows by 1.8 to 2.2 times in bytes and 2.1 to 2.8 times in calls for a graph four times larger. Not "by the delta alone": `patch` and `commit` build the structure of the whole graph and let it go (about 300 bytes per node), so a base that follows the graph remains.
- **Overview from the previous revision: determinism, `continuation` per lens, expected time (#915, provisional)** The integration guide now states that an overview is deterministic for the same graph, `start` and options, and independent of the source's history with `canonicalOrder: true` (#906); that `continuation` (`continued`, `anew`, `ignored`) answers per request and per lens view where the request has `start.nodes` (the lens's groups count like nodes); and the expected time of a restart against a fresh overview for a change of about 1 % (generated graph of 100 000 nodes, three lenses; `start.nodes` took 0.06 to 0.16 of a fresh layout's CPU time on a loaded Apple M3). New: the test `overview_restart::`, the script `benchmarks/overview-restart.mjs` and `benchmarks/results/overview-restart-915-20261217.md`. No change to answers or defaults.
- **`start.carry` on views with bus lines** (#916, provisional): a toggle or reveal that opens containers in a view with bus lines (`Bus::taps`) makes room as in any other view: the boxes keep their places by id and the bars and taps are drawn again from them. Where the drawing still cannot be continued, the `declined` reason names what blocks it (the pinned nodes, a bus of shared routes with the nodes at the ends of its edges, straight edges, hub nodes, bundles, memberships) and a box without a place is named too.
- **Opening a large container with `start.carry` reuses the routes of its area** (#917, provisional): make room (#828) laid the opened container out as an area and then routed every edge inside it again around the kept ones (3,975 routes for a 400-bus network, 5.4 s against 0.37 s for the fresh import of the same view). An edge inside an opened container now keeps the route of its area layout, moved with the area, where its ends are on the ports the view gives its nodes and no moved or grown box lies on it; only the edges that cross the container's border and those whose ports differ are routed again. A 400-bus container opens with carry in 0.50 s instead of 4.15 s (fresh import 0.32 s; `benchmarks/results/open-container-917-20261217.md`).
- **`reveal` with `start: {carry: true}` keeps shown nodes in place over repeated single-node reveals in a layered view** (#918, provisional): make room (#828) now accepts a container that was already open and gains children (the next page of a partly shown container): its old children keep their places, the new ones are placed below them and the container grows. A box that a pushed box lands on is pushed too (the ripple decided "beyond" by the pushed box's new centre, so a box above it was left under it). The routes made again are given their tracks one by one: a route that runs on one line with another moves an inner segment aside, and the drawing is declined when more route pairs share a line than before. On a layered 6 x 4 x 4 fixture, eight single-node reveals are all accepted (before: the third was declined by a route over a box and the view laid out whole), no shown node moves more than 500 px (a whole layout: 596 px; later reveals at most 222 px), and the geometry has no issue, no route over a box and no shared line (`benchmarks/results/layered-reveal-918-20261217.md`). Requests without `start` are unchanged.
- **Bounded import by the host's order** (#919, provisional): `options.importOrder`, a list of node ids best first, makes an import with a `limit` keep the first `limit` of them instead of the engine's most connected neighbourhoods (a shorter list is filled by the engine's selection; an unknown id is refused by name; not combined with an abstracting view under the limit). It is a request input and is not written to the snapshot. Without it the import is unchanged. Hidden nodes (`options.hidden`) are passed over and do not count against the limit; a container in the list is one node; views of a shared source and a sealed build take the list too.
- **Rows of a node the view does not show wait for it** (#926). `nodeRows` naming a node that a bounded import cuts (`limit`), a closed container hides (`toggle`, collapse of all containers) or `filter` takes out answered "Rows name an unknown node" and failed the whole call; they are now accepted and kept, and apply when the node is shown (`toggle`, `reveal`, expanding all, showing again). Rows of an id the graph does not have are refused by name, by an import and by `configure`; the row ids and sizes of a hidden node are checked with the call. A refused call changes nothing. The default output is unchanged.
- **Refusals of rows and ids say why and how many** (#927). A refusal of `nodeRows` or of a pin, order hint or layer hint names per reason (unknown, hidden by `levelOfDetail`, cut by `limit`, collapsed, filtered) the count of refused ids and up to three examples, in the error text (no new field).
- **A graph from columns** (#929, provisional): `Graph::from_columns(GraphColumns, ports, edge_ports)` builds the graph from a host's arrays (node ids, kinds, labels and parents; edge ids, kinds, sources, targets and optional weights; ports and edge ports as rows) without a `serde_json::Value` per node. The columns are slices of `&str`, `String` or anything `AsRef<str>`; a column of another length than its node or edge count is refused by name. The graph equals the one the JSON of the same lists reads as, and a session answers from it byte for byte as from the JSON import (test `column_import::`); `Session::handle(Request::Import { .. })` (#930) takes it without JSON text. Time and peak memory against the JSON path at 100k and 500k nodes: `benchmarks/results/rust-column-import-929-20261217.md` (example `column_import_bench` of the `arqlet` crate).
- **Typed requests on a resident session** (#930, provisional): `Session::handle(Request) -> Response` and `handle_framed(Request, &[u8])` (binary answers beside the buffer) run the requests of `protocol::Request` on a session's own snapshot, with the answer `run` gives for the same request as JSON, byte for byte (test `typed_session::`: import, patch, toggle, `memory`, `export`, a stale request, `query` with the feature, and the framed binary export). The graph of an `import` moves into the session as it is, and no JSON text is written or parsed. `Edit::resident(revision, layout_version)` names the versions an edit expects (its snapshot is a placeholder the session never reads); new requests `Request::Memory` and `Request::Export` (only a session runs them) and the answer `Response::Answer(Value)`.
- **Typed session requests: review fixes** (#930, #929): `handle_framed` refuses a typed `import` by name (`badRequest`); a typed request that carries a snapshot of its own is refused by name (use `Edit::resident`); `run` and `handle` share one `pre_refusal` (compact graph, open build), so an open build refuses an import before the session is touched on both routes. `typed_session::` compares `handle` with `run` byte for byte with a byte cap, `timings`, a compact, a bounded, an open-build and a pending-layout session; `column_import::` covers duplicate ids, a parent cycle and unresolved edges. The query job of CI also runs `typed_session::`.
- **A binary record made by the crate loads in `@arqlet/node`, and the reverse; the docs say which versions refuse it** (#931). `docs/releasing.md` and `docs/stability.md` state that a record made by `arqlet` x.y loads in `@arqlet/node` x.y (native and WASM) and which record is refused with which error (another engine version: `engineMismatch`, `Incompatible snapshot`; a newer format: `unsupportedFormat`; a damaged or cut-short file: `badBinary`). The test `packages/node/record-handoff.test.mjs` (CI job `wasm-js`) makes a record with the crate (`crates/arqlet/examples/record_handoff.rs`) and loads it in the Node package on both engines, makes one with the package and loads it in the crate, and compares the answers.
- **Rust hosts: the installs of the Node adapter in the crate** (#932, provisional; no change to any answer). `arqlet::runtime::host` has `install_clock` (phase timings), `guarded` (a panic becomes an error answer) and `run_session` (a request on a session of `SharedSessionStore` under the guard and a cancel flag); with the store's limit and per-session byte cap that is all `@arqlet/node` installs, and the adapter now calls these functions. A test file (`examples/fixtures/host-parity.json`) runs the same requests through a Rust host and through `@arqlet/node`: timings present, `tooLarge` at the cap, `cancelled` with a set flag.
- **Rust API: the host API of the facade crate is named** (#933, provisional; no name removed or renamed). The crate documentation and README of `arqlet` list what a Rust host may build on across the patch releases of a minor version (`dispatch`, `Session`, `protocol::{Request, Response, Edit, handle}`, `model::{Graph, GraphPatch, Snapshot, LayoutOptions}`, `host`, `shared_sessions`); a change of one in a minor version is listed under "Rust API" in the upgrade notes. `arqlet::host` and `arqlet::shared_sessions` are new re-exports. The re-exported `layout`, `routing`, `view`, `topology`, `reference` and `runtime` are `#[doc(hidden)]` (still usable under the same names) and outside the promise. `docs/releasing.md` has the check; the test `crates/arqlet/tests/api.rs` compiles import, patch, overview and export record against the host API alone.
- **Engine client: `source.info` is the same object in the WASM client and the native Node loader** (#942, provisional). The WASM client kept the `ok: true` of the open answer in `source.info`, the native loader stripped it, so a host saw two objects for the same call. Both now answer `info` without `ok`, as `SourceInfo` documents; `tools/platform-parity.mjs` compares the whole answer again, and `packages/node/source-parity.test.mjs` runs the same source calls through both loaders.

## 0.18.0 — 2026-12-16

A release about serving processes, session memory and the display of layouts. **Snapshots for serving processes:** a cheap ping of the source cache (#824), `expandAll` and `collapseAll` (#825), a source digest that does not depend on the view limit (#826), and an export with the layout pending and the binary file as a warm-start record (#827). **Session memory:** the compact graph form with its query index and reads (#605, #583), a breakdown in `memory` (#766) and a lower peak of the import (#839). **Layout display:** a lens switch that carries places (#749, #750), details inside the box (#725), labels on aggregated routes and in lenses (#714), overview text rows and label geometry (#712, #830), bus lines from a relation and buses as the overview's top level (#829), a toggle that makes room (#828), metro components on shelves (#717), and a speedup of the tree check (#806). **Query and trace:** `trace` over a set of nodes (#844). **Provisional:** a focus set (#843). Default layouts are unchanged: the 15 default views give the same geometry as 0.16.0 (`fingerprint_compare.py`: see `benchmarks/results/fingerprints-20261216-default-0.18.0.jsonl`). Figures in the entries below were measured on loaded shared machines and are indicative; each names its results file.

### Notes

- Hosts that run many heavy reads at once can set `ARQLET_READ_THREADS` to the number of performance cores (measurement `benchmarks/results/parallel-reads-20261215-idle.md`: 8 parallel `query` reads take 1135 ms instead of 1873 ms).

### Upgrading from 0.17

- **The engine version is `0.18.0`**: a snapshot from an earlier engine is refused by every operation that edits it (the rule of every release since 0.5), so import the graph again or lay it out again.
- **Warm-start records of bounded views from 0.17 are refused with the reason `digest` (#826):** the source digest of a bounded import is now that of the whole imported graph, not of the selection. The source is imported again; stored digests of every other snapshot stay valid.
- **`start.carry` of a toggle on small views carries instead of declining (#828, #846):** `toggle` (open) and `reveal` keep every box the opened container does not touch, also below `liftEdgesFrom`; the answer lists `kept` and `moved` where it used to say `declined`. Requests without `start` are unchanged.
- **Multi-component octilinear (metro) drawings change (#717, #858):** the components are packed on shelves instead of one row; each is only translated, so crossings, bends and line-node hits are unchanged. One component, or components that fit a row, are unchanged.
- **`focusSet` is refused on graphs with bus lines (#843, #855, provisional):** the pinned layout draws their taps through nodes. The option is new, so no earlier request is affected.
- **`openScope` with `open: true` refuses `options.visibleNodeBudget` (#698):** the refusal names `levelOfDetail.nodes`. `visibleNodeBudget: 0` and imports are unchanged.
- **A toggle of a lane collapses it (#727):** 0.17 refused it naming a lane. A request that relied on the refusal now changes the drawing; the state is the new option `collapsedLanes` (omitted when empty).
- **Collapsed containers with `edgePorts` (#769):** route ends bound to a declared port end at that port, and the automatic ports of lifted ends carry `standsFor` (`ResolvedPort`, the scene, the snapshot); such drawings can differ in their ends.
- **Rust API (provisional):** `Graph::nodes` is a `SharedVec<Node>` (a `Graph` literal needs `.into()`; `clone_with_nodes` takes `impl Into<SharedVec<Node>>`, #521) and `ViewStructure::source` is an `arqlet_model::Whole` (`source.flat()` gives the shared graph). `ScopeSpec` in `@arqlet/engine-client` is a union of `NeighbourhoodScope`, `SubtreeScope` and `LabelsScope` (#764).
- **New options, operations and fields, all provisional and omitted by default:** `focusSet`, `trunks`, `layerHints`, `nodeText`, `collapsedLanes`, `graphForm`, `busRelation`, `nodeRows` for every leaf shape, `labels.place`, `export` with `layout: "pending"`, the operations `build`, `exportRows`, `diffRows` and `rowsToChange`, `trace` with `nodeIds`, `expectedContentRevision`.

- **`sparseRepairGrid` leaves fewer routes through boxes on views over the router's grid bound (#203, provisional, only with the option on).** Two causes of the routes it still drew through boxes are fixed: boxes that touch (the layout leaves exactly the clearance of both boxes between siblings) leave a channel of no width, and a route that has no other way now runs along the edge the two boxes share (a second search with a line on every such edge, only for routes the first search finds no way for); and a port closer to a neighbour's clearance than the shortest stub (3 units) now gets a stub shorter than the gap, or none, instead of giving the route up. On the 24 generated views the router's routes through boxes go from 52 to 0 (lines through nodes 0 on the views without buses; the bus taps remain, #220); shared line pairs rise in sum by a quarter over the default, since routes that share a channel share its line (`benchmarks/results/sparse-repair-grid-20261215.md`). Views within the bound and the default (option off) are byte-identical.
- **A bounded first view of a large hierarchical source does less work in two places (#310, provisional, byte-identical output).** `hierarchy_order` (`Model::descend`) looked each edge of a bundle up by a scan of its container's edge list towards one neighbour, quadratic in the bundle; the lists are now indexed once per container and neighbour (the first entry of an edge, as the scan found it). `constructive::dependent_order` (the sifting of a channel's lane changes) looks at a change again only after a change it shares a nonzero cost with has moved; the others cannot change the decision. Answers are byte-identical (FNV-1a of the `import` response at 20k, 80k and 160k source nodes, the default fingerprints); the growth from 80k to 160k source nodes is not removed (`benchmarks/results/bounded-first-view-speedup-20261215.md`).
- **The channel span of the abstract realization reads each rank once (#461, pure speedup, small).** `Geometry::main_span` scanned the elements of two ranks (two string-keyed map lookups per element) at every call, and the joint and continuity coordination ask for it once per edge section. Each rank's start and end along the flow are now kept per geometry, so a rank is scanned once and a span is two reads. Responses are byte-identical (snapshot hash of the dense view; the default fingerprints of 13 datasets are "metadata only"). On the 2,592-box, 21,902-route dense view the process retires 1.1 % fewer instructions (714.3 to 706.1 billion) and 4.3 % fewer cycles; the wall and CPU times of the loaded machine varied by more than that (`benchmarks/results/dense-view-speedup-20261215.md`).
- **Dense numbers instead of edge-name lookups in the joint and continuity coordination of the abstract realization (#461, pure speedup, small).** `joint::compact`, `joint::demand`, `joint::reserve_once` and `continuity::solve` asked `failed.contains_key(&edge)` (a string-keyed `BTreeMap`) once per bend, per constraint and per predecessor; they now read a flag vector indexed by the rank of the edge's name (`erank`, already used for the sweeps). The port-lead test of `reserve_once` compares ranks instead of names, `Overlaps::forget` too, and `continuity::assign` tests "the channel has an assignment of this edge" in a set of ranks per channel instead of a scan over the channel's assignments. `Geometry::rank_extent` no longer allocates a key per lookup (by area, then by rank). Iteration orders and tie-breaks are unchanged, and responses are byte-identical (dense view `snapshotHash`, the bounded first view at 80k and 160k nodes, default fingerprints "metadata only"). On the dense view the process retires 1.5 % fewer instructions (733.2 to 722.6 billion); the bounded first view does not reach these paths (57.21 to 57.21 and 122.80 to 122.72 billion). Measurements and what is left: `benchmarks/results/realization-int-ids-20261215.md`.
- **A deferred write that adds, changes or removes nodes edits the source graph in chunks on the unbounded path (#521, #528, #580, ADR 0053 slice 4, provisional).** An unbounded session whose view is its source (no communities) keeps the whole graph as a `SourceGraph` while deferred writes are pending: the first four deferred writes of a stretch take the flat path as before (a stretch of 1 or 2 writes per layout costs what it did), the fifth makes the chunks (O(N), once), the ones after it copy only the chunks they touch and extend the id tables by the new ids, and the flat source graph is made again (O(N)) by the first request that needs the lists as slices, the layout included. Chunk lengths are 1 024 nodes and 2 048 edges (`benchmarks/results/chunk-size-sweep-20261214.md`); documents, snapshots and answers are byte-identical, checked by twin tests against the flat path (cycles, self-loops, parallel and unresolved edges, removals with subtrees, removal then the same id again, a held older revision). `layout: "now"`, sessions with communities, and every write the plan does not read keep the flat path. Removal is not tombstoned: it still scans the lists and renumbers, O(N) (its own issue). Measurements: `benchmarks/results/node-writes-chunks-20261214.md`.
- **A patch that leaves the nodes alone no longer copies the node list of the revision a reader holds (#521, #580, provisional).** `Graph::nodes` is a `SharedVec<Node>`, as `Graph::edges` was: revisions share the list until a write touches it. Patches of edges only (new edges, `changeEdges`, `removeEdges`, memberships) on the unbounded path of a `copy` session are about 17 % (`layout: now`) and 27 % (`layout: defer`) fewer instructions at 180 000 nodes and 400 000 edges (`benchmarks/results/structural-sharing-521-nodes-20261214.md`). Documents, snapshots and answers are unchanged. Rust API: `Graph::nodes` derefs to `Vec<Node>` as before; code that builds a `Graph` with a literal needs `.into()`, and `clone_with_nodes` takes `impl Into<SharedVec<Node>>`.
- **The source of a structured view is a `Whole` on the unbounded path (#521, ADR 0053, provisional).** Rust API: `ViewStructure::source` has type `arqlet_model::Whole` (always `Whole::Flat` for now) instead of `Arc<Graph>`; use `source.flat()` for the shared graph. Documents, snapshots and answers are unchanged.
- **The tree, radial and octilinear placements no longer recurse along a chain of children (#529).** `width`, `place`, `count`, `spread` and `size_of` in `crates/layout/src/tree.rs` walk the forest with an explicit stack, so a chain of a million children no longer overflows the stack (native threads or WASM), and `width` is computed once per node instead of once per visit (it was quadratic on a deep chain). Outputs are byte-identical: the default fingerprints, and the snapshots of the structure fixtures, `tree-100` and `mixed-layouts` under every tree orientation, radial and octilinear, are the same before and after. Test: a chain of 1 000 000 children through `tree_arrange` and `radial_arrange` (run in debug too), and a 10 000-node chain through `dispatch` (`crates/runtime/tests/deep_tree.rs`, the import limit). Still quadratic on very many containers: `check_tree_areas` and `area_links` scan every node once per container (own issue).
- **A `copy` write that only appends nodes or edges no longer copies the node or edge list (#580, ADR 0053 amendment).** `SharedVec::append` writes behind the end of a list that a held revision shares and keeps each revision's own length, so adding nodes or edges with `layout: "now"` on a shared session costs O(added) for the list instead of O(N) (180,000 nodes, 400,000 edges: add 10 nodes 920 to 666 Minstr, add 10 edges 1,251 to 700, `defer` adds 334 to 79; `benchmarks/results/now-writes-chunks-20261215.md`). Changes by index (`changeNodes`, `changeEdges`), removals and moves still copy a held list. Output is unchanged (answers byte-identical on the #551 harness; `copy` equals `inPlace` on random write streams).
- **A smaller kept query index (#583, #605, provisional).** The id tables of `ModelIndex` (`arqlet_model::ids::Table`) hold a position and a one-byte tag a slot (5 bytes, was 8) and, for a graph read through columns (the compact form), 1.7 slots an id instead of a power of two of at least twice the ids (`Table::first_dense`, `last_dense`; a patch builds such a table anew, as it does a full one). The index's vectors give back the room their pushes reserved (`shrink_to_fit`). On `graph180k` (580,000 elements) the kept index of a compact session shrinks from +34.1 MB to +24.3 MB (live heap after the reads 50.8 to 41.0 MB), and that of a flat session by 6.8 MB; answers are byte for byte the same, the reads of `benchmarks/results/compact-index-20261215.md` are not slower (single runs, loaded machine). `memory` counts the smaller tables.
- **The build buffer of a session: `build` with `begin`, `append`, `seal` and `abort` (#588, ADR 0045 I1 and I3, provisional).** A host loads a graph in batches and publishes it at `seal` as the first revision, the result of `import` of the same graph (nodes and edges sorted by id, the payload applied after). `begin {budget: {bytes}}` opens the buffer and answers its `buildId`, which `append`, `seal` and `abort` carry (a late request of an aborted build is refused); every other request, reads included, is refused until `seal` or `abort`. `append {seq, nodes, edges, payload}` takes one batch, all or nothing: `seq` counts from 0 without gaps, a repeated number with the same content (counts and a hash) is taken once (`build.duplicate`), with other content it is refused, a later one is refused (`sequenceGap`), and a batch that would take the buffer over its budget is refused with `tooLarge` (`scope: "build"`, `cap`, `held`, `wanted`) and changes nothing. Edge ends and parents may arrive in a later batch, so batches come in any order and size; `seal` checks them as `import` does (a dangling end or a duplicate id refuses the seal and leaves the buffer open (as does a refused `limit`, `options` or `layout`; only `abort` clears it); an edge with no target is left out and counted) and takes `limit`, `options` and `layout` as `import` does. Also `session.build.begin/append/seal/abort` in `@arqlet/engine-client` (a sealed session cannot be recovered), the backend operation list, and a platform parity line. First slice: the buffer is plain vectors and `seal` goes through `import`, so its peak is the buffer plus the import (see ADR 0045 as built); no chunked build, process-wide cap, progress, memberships or ports. No default answer changes.
- **`rowsToChange`: the row diff as a change (#588, ADR 0045 S2, provisional).** The session operation `rowsToChange {rows}` (also `session.rowsToChange` in `@arqlet/engine-client`) turns the rows of `diffRows` (all pages, in order) into `change: {patch, payload}`, the body of a `change` that takes the session holding the base to the head: adds, changes in place and removes, the new properties set and the ones the new row lacks unset. Read only; the host sends the change. A row that is not a diff row, an id twice, and a changed node with `apex` or `points` are refused. Applying it leaves the session equal (rows and content) to the import of the head. Not yet: memberships, graph-level data, unresolved edges. No default answer changes.
- **Row diff with content hashes and a paged export of the source graph (#592, #588, ADR 0045 I2, provisional).** The session operations `exportRows` and `diffRows` (also `session.exportRows` and `session.diffRows` in `@arqlet/engine-client`) answer the nodes, then the edges, in id order (bytes), `limit` rows (1 to 10000, default 1000) to a page with an opaque `next` cursor. Each row has its content hash (`hashVersion: 1`: the first 128 bits of SHA-256 over a canonical encoding of kind, label, parent, shape, ends, weight and properties; 32 hex digits, the same on every platform; floats in properties have one canonical text, `1e21` and `1e-7`) and the row a store writes. `diffRows {base}` takes the `{kind, id, hash}` rows the host's store holds and answers `add`, `change` (with `from`) and `remove` rows; `base: null` is a full export. A cursor is bound to the graph it was made on (revision, content revision, change-log sequence, counts and the hash of its last row), so one from before an import or load, or from another session, is refused (`Stale cursor`), as are `expectedRevision` and `expectedContentRevision` that do not hold, a `base` without `hashVersion: 1` or with a hash that is not 32 lowercase hex digits, and a scope session, a bounded import or on-demand content. Read only; no default answer changes. Not yet: a held earlier revision as the base (the host sends the hashes), memberships and graph-level data in the rows, the build buffer (`begin`, `append`, `seal`) of #588.
- **`query` on a `graphForm: "compact"` session (#605, ADR 0048 stage 2, PR 6 slice 1, provisional).** A session that holds its whole graph as the compact base now answers `query`: the query store is built for the request over the interned columns (`GraphRead`, no flat copy, nothing kept) and dropped with it, so `memory` is the same after the reads; the answer is byte for byte that of a flat session. `query` with `view: true` and `queryWrite` are still refused with `{error: "graphForm"}`, as is every other operation but `memory`, `import`, `load` and `sessionLimit`. Cost: each request builds its index (about 0.4 s for an index-bound request on 580,000 elements, loaded machine, `benchmarks/results/graph-form-reads-20261215.md`). Default (flat) answers are unchanged.
- **`find`, `neighbourhood` and `details` on a `graphForm: "compact"` session, and a kept query index (#605, ADR 0048 stage 2, PR 6, provisional).** The three reads answer on the compact base through `Reads` over owned nodes and edges (`ReadGraph`: the columns decode a node or edge per access, nothing is thawed), and the session now keeps the id and adjacency index over the columns (and the tree and the view's structure) as a flat session keeps its `queryCache`, built on the first read; `query` uses it. The answers are the text a flat session gives (`tests/graph_form.rs`, parity `graph form`). `trace`, `query` with `view: true`, `queryWrite` and everything else stay refused with `{error: "graphForm"}`, and so do a `find` or `details` that would read the whole graph as borrowed nodes (a grouping priority, properties loaded on demand, buses given as data, two nodes with one id). A deferred first layout, which these reads trigger, keeps the compact base. Measured (`benchmarks/results/graph-form-reads-20261215.md`): after the reads the session holds 55.5 MB against 246.5 MB flat on 580,000 elements; the kept index is as large as the flat one (+34 MB). Default (flat) answers are unchanged.
- **`graphForm: "flat" | "compact"`: the compact base in the structure-only session (#605, ADR 0048 stage 2, PR 5, provisional).** `import` (and `openScope`, which imports its members) of a resident session takes `graphForm`. `flat` is the default, is never written into an answer and changes nothing: every answer, snapshot and fingerprint of the default path is as it was. `compact` holds the whole graph of a bounded, deferred import (`limit` below the graph's size, `layout: "defer"`: the structure-only session) as the interned columns of `CompactWhole` (new in `arqlet-model`; `Snapshot::compact_whole`, never serialized) instead of the chunked lists. The import answers what a flat import answers. The boundary (the conservative reading of ADR 0048 section 6 and ADR 0053: the compact base is immutable, writes belong to the delta of PR 6): a session that holds the compact base serves `memory`, `import`, `load` and `sessionLimit`, and refuses every other operation with `{ok: false, error: "graphForm", op, graphForm: "compact", message}` without converting or changing the session (a silent conversion would hold the flat copy again); a shared read is declined, so the host takes the exclusive way, which refuses. A request for `compact` that the session cannot honour leaves it flat and `memory` says why (`graphFormRequested`, `graphFormReason`: `unbounded`, `layoutNow`, `tooManyKinds`, `tooLarge`, `shapeGeometry`); scope sessions (members imported whole) therefore hold the flat form and answer alike in both forms. `memory` names `graphForm: "compact"` and `parts.compactGraph` while the base is held. A stateless `import` with `graphForm` is refused (a form belongs to a session); a value other than the two names is refused. Tests: the scope-session suites once per form through the environment switch (cargo feature `graph-form-env`, off by default, `ARQLET_GRAPH_FORM=compact`), and `tests/graph_form.rs`. Typings: `GraphForm`, `SessionMemory.graphForm`, `import` and `openScope` `graphForm` in `@arqlet/engine-client`. Measured on a generated graph (`benchmarks/results/graph-form-20261215.md`). Upgrade note: `arqlet_model::Snapshot` has a new public field `compact_whole` (skipped by serde, `None` by default): code that builds a `Snapshot` with a struct literal adds `compact_whole: None`.
- **The end-to-end example gets the ingest path and the delta write (#607, example only, provisional).** `examples/e2e-store/ingest.mjs` builds a revision from SQLite rows through the session's build buffer (`build.begin/append/seal`), reads `exportRows` and `diffRows` by pages, and `RowStore` writes only the delta rows (add, change, remove) in one transaction against the content hashes it keeps. `ingest.test.mjs` takes the expected rows from the seeded generator, edited by hand: ingest and write-back equal the source, the delta written is exactly the rows that differ, `rowsToChange` plus `change` bring a live session to the rows of a fresh build, and the refusals (stale cursor, stale revision or sequence, `tooLarge` build cap) are handled. No engine change.
- **The end-to-end example gets a write path (#607, example only, provisional).** `examples/e2e-store/writes.mjs` is a reference commit over SQLite (`node:sqlite`) for ADR 0042: one change in one transaction, one revision per commit, `expectedRevision` (`conflict`), store constraints (`rejected`, all or nothing), `requestId` with `commitStatus` for a lost answer. `writes.test.mjs` takes its expected state from the same patch on a whole-graph session and the independent oracle, and brings scope sessions to the new revision with `refreshScope`. No engine change.
- **Fix: `session.exportRows`, `diffRows` and `rowsToChange` of `@arqlet/engine-client` return the engine's answer, and `build.seal` is no longer answered as stale (#607, #588, #592).** The session turned every answer with a `revision` into a state and dropped `rows`, `next` and `change`; and `seal` raised the session's generation inside its own step, so the seal that had succeeded answered `The session was reset.` Found by the end-to-end example's ingest scenarios.
- **A read can pin the payload revision (#647, ADR 0049 section 3a, provisional, opt-in).** `details`, `find`, `query` and `content` accept `expectedContentRevision`: at another revision the answer is `{ok: false, error: "stale", contentRevision}` and carries no values (exclusive and shared reads alike). A payload write moves `contentRevision` and nothing of the structure. Without the member every answer is unchanged.
- **Engine-client: `openOverlayWith(run, overlay, loadBlocks, init)` runs the demand loop of `openOverlay` (#650, ADR 0049 section 5a, provisional).** `@arqlet/engine-client/overlay.js`, typed in `overlay.d.ts` (`Overlay`, `OverlayNode`, `OverlayLink`, `OpenOverlayInit`): the top level is demanded first, opening a group (`expand`) demands that group's children only; `blocks` of the answer are passed back to open another group without loading the top level again. The engine operation itself is unchanged.
- **`openScope` with `open: true` refuses `options.visibleNodeBudget` (#698, provisional).** On a 3,000-member scope the option did not finish (N = 1000 over 400 s, N = 500 minutes; N = 100 took 8 to 17 s for a `toggle`). The refusal names `levelOfDetail.nodes`, the same first-view budget, which takes 32 ms for 500 nodes on that scope. `visibleNodeBudget: 0` and imports are unchanged.
- **The overview places a label rectangle for each group and leaf (#712, provisional, opt-in).** A request with `labels: {place: true, font?: {size}, measure?: {id: {width, height}}, drop?: true}` answers `placedLabels` entries of kind `group` and `leaf` (the node's id, its text, absolute `bounds`) after the edge labels of `options.edgeLabels`, which no node label overlaps. Unmeasured text is 7 units per character, 15 per line and 4 padding on each side at font size 12 (as `fields.text`, #725), in proportion for another size. A group's rectangle lies inside its disc (the children's discs are avoided where possible); a leaf's inside its box when it fits, else beside its shape. Nodes are taken shallower first, then larger, then in `ids` order; with `drop: true` a label that finds no room is listed in `labelsDropped` (`{id, reason: "no room"}`, lowest priority first), without it the request is refused. Without `labels` the answer is byte-identical; native and WASM answer the same (`tools/platform-parity.mjs`; tests `crates/runtime/tests/overview_node_labels.rs`).
- **Count labels on aggregated routes, and edge labels in lens views (#714, provisional, opt-in).** `options.edgeLabels["aggregate:count"]` sizes a label (kind `aggregate`, the route's id, `{n} edges` or the given template) on every route that stands for several edges: a collapsed container with lifted edges, a lens route, a bundle leader, an edge with a `weight`. It is placed beside the route's longest segments, clear of nodes and other labels, and named in `labelsOmitted` when it finds no place. The `lens` operation takes `render.edgeLabels` for the layered rendering (organic and pack are refused by name). Without the option every answer is unchanged.
- **A metro (`octilinear`) drawing of several components is packed in rows (#717, provisional).** The groups of an octilinear area were placed side by side in one row (12 components of 5 stations: 8,160 by 510 units, aspect 16). They are now placed on shelves, tallest first, in rows about as wide as a 3:2 drawing of all of them would be (the same 12 components: 2,688 by 1,878, aspect 1.43). Each component's drawing is only translated, so crossings, bends and line-node hits are unchanged (0 hits, no box overlaps; `crates/runtime/tests/metro_components.rs`). One component, or components that fit one row, give the same output as before. Other strategies, and the default fingerprints (13 of 13 "metadata only"), are unchanged. Not done: a `targetAspect` option and a strategy switch on a snapshot (the other criteria of #717).
- **Details inside a node box (#725, provisional, opt-in, defaults unchanged).** A session `scene` with `fields: {nodes: {person: ["years", "field"]}, text: true}` turns the loaded display values of the nodes of those kinds into the text of their boxes (one line `key: value` per field, a null value has no line; `options.nodeText` of #772, sized at 7 units per character and 15 per line plus 4 on each side; a host that measured its text sends it itself): the boxes grow, the routes end on them, the scene lists the lines as a label of kind `node` inside the box, and the answer carries the new `revision` and `layoutVersion`. A stateless `scene` with `fields.text` is refused (it has no content payload). `measure` accepts `nodeText` (`{id: {text, width, height}}`, several lines) and sizes the boxes by it; an unknown node or a size that is not positive is refused. Without `fields.text` nothing changes.
- **A lane collapses (#727, ADR 0022, provisional).** `toggle` of a group of the first `groupingPriority` criterion drawn `as: lanes` (its id or its box `membership:<dimension>/<group>`) collapses the lane into one aggregated box of kind `lane` in its band (`hiddenCount`, edges to and from it aggregated with `weight`, logical direction kept; an edge inside the lane is hidden), and toggles it open again to the scene it had; `containers: [ids] | "all" | {depth: 0}` with `to` takes lanes and equals the toggles one by one. The state is the new option `collapsedLanes` (omitted when empty, so the default output is unchanged). A lane toggle lays the view out whole: with `start.carry` the answer says `declined` and reports every box `kept` or `moved`. Refused naming the reason: a lane dimension, a lane of a criterion other than the first, a grid with phases (a second criterion as lanes).
- **The collapsed state of a lane follows `collapsedLanes` (#727, provisional).** An import or `configure` that carries `collapsedLanes` is collapsed, a lane that is none any more (grouping priority changed, group gone) leaves no state, a real node with the id of a lane group is toggled as the node (the lane by its box id), a node with the id of a lane's box is refused naming it, and `all` / `{depth: n}` count lanes by depth in the dimension (a group collapses its own nodes only).
- **A lens switch with `start: {carry}` that only adds whole new groups keeps every box where it was (#749, provisional).** The drawing of the new lens is the old one with the new top-level boxes placed beyond its last rank and the new routes built around what stays (`arqlet_layout::append_in_place`, the in-place machinery of ADR 0040 step 4), so a shared box does not move at all (tolerance 0) and the answer says `carriedBy: "append"`. Where that does not apply (a member or edge removed or changed, a member joining a group the drawing has, lanes, buses, a collapsed group, or a completion over its work budget or with route pairs it cannot separate) the switch holds the places by pins as before, and the answer says `carriedBy: "pins"` and `appendDeclined: reason`; `keptCount` is the number of kept boxes. Measured: it applies at 100 persons (127 of 127 boxes kept, 13.4 against 17.2 ms for a fresh request) and declines at 300 and 1000 persons, where the declined attempt makes the switch dearer (243.6 against 81.4 ms at 300) (`benchmarks/results/lens-carry-20261215.md`); the cost clause of criterion 7 and the keeping of places on removal are not met. The routes of an appended drawing may differ from a fresh layout's (the router draws the new ones). Default answers without `start` are unchanged.
- **An overview switch with `start.carry` no longer leaves a group's disc loose around members carried from far apart (#750, provisional).** A container with carried children whose reach about its pivot (the first anchor, which keeps its place and so `focusHeld`, else the centre of what it holds) exceeds `LOOSE_CARRY` (1.5) times the radius of the area its children need has them drawn together about the pivot to that radius before the forces and the separation run. On a generated switch of 2,813 nodes into 58 groups the largest disc fell from 2.50 to 1.14 times the same group's disc in a fresh overview (1.39 with `focus`; `benchmarks/results/overview-carry-disc-750-20261215.md`). Requests without `start.carry` are byte-identical; carried members of such a container start nearer each other, so they may move more than before (the answer's `movement` says how far).
- **Typings for the `subtree` and `labels` scopes (#764).** `ScopeSpec` in `@arqlet/engine-client` (and the facade) is now a union of `NeighbourhoodScope`, `SubtreeScope` and `LabelsScope`. A demand block (`ScopeDemandBlock`) and an answered block (`ScopeBlock` = `ScopeAdjacencyBlock | ScopeKindBlock`) can be the adjacency with `children` (subtree scopes) or `on: "kind"` (labels scopes), as the engine already accepted them. Types only. Code that reads `anchors` or `hops` of a `ScopeSpec`, or `counts` of a `ScopeBlock`, now narrows by `kind` or `on` first (or names `NeighbourhoodScope` / `ScopeAdjacencyBlock`). A type-level check (`packages/arqlet/scope-typings.check.ts`) runs in `pnpm -r typecheck`.
- **Partial graphs: a whole subtree in one demand round (#765, ADR 0043 addendum, provisional).** A host that answers blocks `on: "subtree"` says so with `subtreeBlocks: true` in `openScope`, `expandScope` or `refreshScope` (`ScopeInit` in `@arqlet/engine-client`, also in `openScopeWith` and the other `...With` methods). The engine then demands `{on: "subtree", root, depth?}` once instead of one containment level a round, so a drill-down costs one store query where it cost one per level (a chain of 20 levels: 1 demand round, not 20; see the ADR addendum). The block is an adjacency block with children for every id of the subtree; one that is incomplete or whose ids are not the root and its descendants is `blockMismatch`, one of another store revision is `stale`, and nothing is applied. `referenceBlocks` answers the demand, and the SQLite adapter of `examples/e2e-store` answers it with a recursive query. Without the announcement the protocol and every answer are unchanged.
- **`memory` answers a breakdown of the session's bytes (#766, provisional).** A new field `breakdown` beside `parts`: `ids`, `idCopies` (`parentId`, `source`, `target`), `kindsAndLabels`, `records` (the node and edge structs), `adjacency`, `indexes`, `layoutState`, `changeLog`, `caches`, `content` and `other`, which add up to `total` to the byte. `parts`, `total`, `nodes` and `perNode` are unchanged. `SessionMemory.breakdown` in `@arqlet/engine-client` types it. The figures are the estimate's, not RSS: `benchmarks/results/memory-breakdown-20261214.md` measures the gap (JSON text, the request copy, the parsed typed graph and its list slack, allocator granules, pages the process keeps) on generated graphs of 180,000 and 1,000,000 nodes, and ranks the levers.
- **`exportRows`, `diffRows` and a plain `content` run in parallel with the other reads of one session, against the revision they were sent at (#767, ADR 0041, ADR 0053, provisional).** Since 0.17 `query`, `neighbourhood`, `details`, `find` and `trace` of one session ran at the same time on a held revision; the rows and the content ran alone and made every read wait (and, on a chunked source, made the flat source graph for the session). They are now shared reads: the engine answers them from the published revision (`EngineSession::run_shared`), the loader of `@arqlet/node` sends them on the read threads, a read waits for the writes sent before it and a write waits for the reads sent before it, and a write that is running does not change what an earlier read answers. The bytes are those of the serial answer, a stale `expectedRevision` or cursor is refused as before, and a shared read leaves a chunked source as it is (the flat form is made, once, only when a request needs the drawing). `content` of some nodes (`nodeIds`), with `marks` or with display `fields`, `memory` (it reports the writer's own state), and the same requests on a lens view stay on the exclusive way. WASM keeps its serial behaviour. Default answers are unchanged. Measurements: `benchmarks/results/parallel-reads-20261214.md`.
- **Query: the edge ids of a variable-length path in the plain spellings take the breadth-first plan (#768, provisional).** `UNWIND [x IN relationships(p) | id(x)] AS i` and `UNWIND [x IN r | id(x)] AS i` (lowered to `UNWIND list AS x` and a projection of `id(x)`), and a list named before the `UNWIND` (`WITH relationships(p) AS rs UNWIND rs AS e`, `WITH r AS rs`, `WITH p`) now go the way of `UNWIND r AS e RETURN DISTINCT id(e)` (#404): the same rows, linear steps, and below a step limit that the path walk runs into at 6 hops and more. A spelling that also reads the path, the list or the end node keeps the walk; `RETURN DISTINCT [x IN relationships(p) | id(x)]` returns one list per path and stays on the walk. `EXPLAIN` shows the fused step; `docs/query-support-matrix.md` lists the two spelling families (`edge-ids-listed`, `list-renamed`); oracle cases `edges-09` to `edges-13`. The host's `MATCH (a)-[*0..h-1]-(b)-[r]-(c) RETURN DISTINCT id(r)` (a prefix, then one relationship of the same direction and types, nothing else read or constrained) is lowered to `MATCH (a)-[l*1..h]-(c) UNWIND l AS r` and so takes the same plan (the edge set is the same: checked by the oracle on cycles, self-loops and parallel edges, undirected, both directions and h-1 = 0). `id(r)` on a list of edges is refused with a message that names `UNWIND r AS e RETURN DISTINCT id(e)`.
- **Declared ports of a collapsed container keep their host ids (#769, provisional).** A collapsed container's route ends bound by `edgePorts` to one of its ports end at that port. An edge lifted from a member port that a container port feeds (an edge between the two ports) ends at the container port, on its declared side. A lifted end without such a port gets an automatic port. Each of these ends names the member ports it stands for in the new `standsFor` of the resolved port (`ResolvedPort`, in the scene and the snapshot; omitted when empty). `EdgePorts` has the projected-view fields `sourceStandsFor` and `targetStandsFor` (omitted when empty). `@arqlet/viewer`'s SVG names side and member ports in the title of a port and sets `data-stands-for`. The columnar scene carries `standsFor` as `portStandsFor`. A graph with member `edgePorts` but no declared container ports now gets `standsFor` on the automatic ports of lifted ends; a graph with no ports at all is unchanged.
- **Block diagrams: the edges of one source port as one trunk with branches and junction points (#770, provisional).** New layout option `trunks: "sourcePort"` (default `"off"`, omitted, so every default output is unchanged: stored refinement fingerprints, metadata only). The edges that leave one source port (an explicit `edgePorts` source port, else the node's one implicit output) are drawn as a net: one trunk from the port, branches to the destinations. Every edge keeps its own route in `routes`; the scene adds `nets` (trunk, branches with their edges, junction points, the branches of each edge). `@arqlet/viewer`'s SVG renderer draws each line of a net once and the junctions as dots. Measured on ten frozen inputs: no line-node hit, 4.6 % less ink, crossings 2299 to 2282 and bends 2787 to 2725 in sum (crossings up on four views, bends on one; `benchmarks/results/nets-20261214.md`). Not free: import takes 1.0 to 1.5 times as long on the inputs and 1.7 times on a random graph of 1500 nodes and 4435 edges (release build, Apple M3, loaded). A toggle or patch with the option takes the full layout. Rust API: `LayoutOptions::trunks`, `Trunks`, `Graph::effective_buses_with`, `Scene::nets` (`SceneNet`, `SceneBranch`, `SceneNetEdge`).
- **Node shapes beyond boxes: `triangle` and `polygon`, with ports and routes on the outline (#771, provisional).** A node's `shape` accepts `triangle` (with `apex`: `right` by default, `left`, `up`, `down`) and `polygon` (with `points`: at least three `[x, y]` in unit space over the node's box). Their ports lie on the outline at their side, routes start and end on the outline and enter no outline, and the scene node carries `apex` and `points` (the columnar scene as `nodeShape` 4 and 5 and `nodeGeometry`). A `polygon` without valid `points` and `points` on another shape are refused; an unknown shape is refused naming the accepted ones. `@arqlet/viewer` draws both shapes in the SVG and the WebGL buffers (`outlineOf` in `style.js`). `apex` and `points` are omitted at their defaults, so default output does not change. Not yet: the binary graph and the compact store refuse a node with `apex` or `points`; collisions between nodes still use the box; containers with these shapes.
- **Block diagrams: host text on nodes and edges, every declared port, label measurement in the viewer (#772, provisional, opt-in).** `options.nodeText` (`{nodeId: {text, width, height}}`, `text` of several lines) grows a leaf's box and puts the block in `scene.labels` as kind `node` inside the box; `edgeLabels[id].anchor: true` gives the placed label an `anchor` on its route; `appearance.declaredPorts: true` lists every declared port, also those no edge uses (empty `edgeId` and `endpoint`), in `scene.ports`. `@arqlet/viewer` draws node text without a cut, edge labels with a leader to their anchor and unbound ports as hollow dots, and `@arqlet/viewer/measure.js` (`createMeasurer`, `measureText`, `measureLabels`) measures text with canvas, SVG `getBBox` or a deterministic width table, so a host need not. The engine does not measure. Default output is unchanged (the refinement fingerprints of 14 views at threads 1 and 4 are identical to a fresh `origin/main` run). The columnar scene carries the `unbound` port flag and `labelAnchors`.
- **Layered layout: a hint puts nodes in the first or last layer of their container (#773, provisional).** New layout option `layerHints`, a map from a leaf node to `"first"` or `"last"` (default empty, omitted, so every default output is unchanged). A hinted node stands in the first (or last) layer of its container in a layered area, in every direction, nested containers included; several nodes with the same hint share the layer. Edges against the hints (into a `first` node, out of a `last` node) are turned for the layout like back edges and keep their logical direction in the output; cycles, parallel edges and self-loops work. `configure` refuses a hint on a container, on an unknown node, or with another value; a hint in a container that is not laid out in layers is ignored and named in `layoutDiagnostics`. Local patch and toggle take the full layout while hints are set. No scene change. Rust API: `LayoutOptions::layer_hints`, `LayerHint`.
- **Removal of nodes on the chunked source costs what it removes, not the size of the graph (#778, ADR 0053 slice 5, provisional).** While an unbounded session holds its source graph in chunks (deferred writes, see #521), `removeNodes` and `removeEdges` mark the entries dead in their chunks (tombstones) instead of rebuilding the lists: positions stay where they are, the id tables keep their slots and pass a dead position by (`Table::get_live`; an id removed and added again is found at its new position), and a small index of what is at each node (made by the first removal of a stretch, kept up by the writes after it, checked against the entries on every read) finds the subtree and the edges of a removed node without a pass over the lists. A request that reads the lists by position (`query`, `payload`, `content`, `exportRows`, the layout, and every other operation but `patch`, `change` and `memory`) first drops the tombstones (the live entries are numbered from 0 as in the flat form, the id tables are renumbered in place, O(N) once) and the layout makes the flat graph as before; a revision that is held with tombstones is read in its compact form (`SourceGraph::dense`). Output is unchanged: answers, `exportRows`, queries, snapshots and scenes are byte-identical to the flat path, checked by twin tests (cycles, self-loops, parallel edges, containers with descendants, an id removed and added again, a removal at the switch point, a held older revision, refusals after removals, random removal streams). `memory` counts the tombstones (strings, records and bits stay in the estimate until the lists are compact; `breakdown` still adds up to `total`) and names them in `tombstones` while there are any. Measured at 180k nodes / 400k edges (release, instructions retired, Apple M3, loaded machine; whole stretch of W writes that each remove K nodes, then the layout): 100 writes per layout of 10 nodes -62 %, of 1,000 nodes -67 %; 1 write unchanged; `benchmarks/results/chunk-tombstones-20261214.md`. A refusal while the session is chunked still takes the copying path (one flat copy per revision); telling a refusal from a shape the plan leaves to the whole-graph path is not done.
- **A container port can name the member ports it forwards (#781, provisional).** A declared port takes `forwards: [{node, port}]` (`Port.forwards`, new `PortRef`; omitted when empty): nodes below the port's node, at any depth, and ports declared at them. A collapsed container's port with `forwards` matches exactly those member ports, whatever feed edges exist (#769), and `standsFor` names them; a feed edge never joins it to another member port. The link is followed through nested containers. A port without `forwards` matches by feed edge as before; without any `forwards` the output is unchanged. An unknown node, a node outside the container or an undeclared port is refused at import, at `restore` and at `patch` (a removal or move that would leave a link dangling), with nothing applied. A bounded patch declines to the whole-graph path when a port has `forwards`. Views, selections and filters carry ports without `forwards`. The viewer title already names `standsFor`; `Port` in `@arqlet/contracts` has `forwards`.
- **Overview in 3D (orbit) with the galaxy style no longer flickers (#789).** The small per-point part of the depth was computed from the position after the cosmic motion, so it changed with every frame, and glows jumped in depth, size and place. It is now taken at the resting position, in both the WebGL and the WebGPU shaders. Between two frames 16 ms apart, 8.2 % of the pixels changed before and 0.18 % after (0.10 % flat).
- **The view controller tells how many undo entries `back` holds, and hands `hide` back in one form (#795, provisional).** `state.backDepth` is the size of the `back` stack: a `filter` that changes the view or a `reveal` of new ids adds one, the same `filter`, a `reveal` of shown ids and `select` add none, `back` removes one. `state.hide` is always in a canonical form (keys and lists sorted), after `filter`, `back`, `forward` and opening a bookmark. Engine output is unchanged.
- **The generated `Graph` and `Intent` types name `organic` in `defaultStrategy` and `containerStrategies` (#796).** The union was written by hand in the model and lacked `organic`; it now lists every strategy the import takes (`none`, `tree`, `radial`, `organic`, `octilinear`, `auto`, or a list). `shortest` stays out on purpose: it is an optimization criterion and the import refuses it there (test `strategy_values`; type check `packages/arqlet/strategy-typings.check.ts`). Documents and output are unchanged.
- **Lens renderings: pack, organic and buses in a layered lens (#803, ADR 0049 addendum, provisional).** The operation `lens` accepts `render: {strategy: "pack"}` (`"overview"` is its other name) and `{strategy: "organic"}`, besides `layered`. Both answer with the overview of the same resolved lens in place of a scene: the same members, group ids and reference ids as the layered rendering, the groups as boxes of the pack, the edges between boxes aggregated with counts (`overview.links`). `organic` is the fallback of A2 decision 7 until organic inside containers exists (#724): the pack of the groups with the members set by looser forces; the answer names it (`render.form: "pack"`, `render.inside: "organic"`). A pack or organic view has no `toggle` (refused naming the operation and the strategy), no `snapshot` in the stateless answer, and no `start.carry` to or from it (#749). A layered lens with `render.busStyle` and/or `render.trunks` (the layout options of the same names) draws the graph's explicit buses and the 1 to N nets: a bus keeps the edges the lens draws and is left out, counted in `dropped.buses`, when it keeps none. Without these keys every answer is unchanged. Rust: `lens_render::Strategy`. Typings: no engine-client method for `lens` exists, so none changed.
- **The tree check no longer scans every node once per container (#806).** `check_tree_areas` built each area's children and links with a scan of all nodes and a walk up the parents for every edge endpoint, so a deep chain of nested containers cost quadratic to cubic time; the children of all areas and the link of each edge (in the area just below the lowest container that holds both endpoints) now come from one pass. On a generated chain of 1000 nested containers (import through `dispatch`, release build) the instructions retired fall from 566.5 billion to 34.5 billion; answers are byte-identical, and the default fingerprints of the 13 small views are unchanged (`benchmarks/results/tree-scans-806-20261216.md`). The remaining time on such chains lies in other phases; a chain of 3000 overflows the main thread's stack in other recursion (not measured on the code before this change).
- **The source cache's ping is O(1) (#824, provisional).** `changesSince` no longer makes the flat source graph of a session whose source is chunked after deferred writes or a `query`; the ping (`session.ping()`, sent before every `use` with `recovery` on) is one request answered from the change log's counter. It still finds a lost session and a write. A series of short reads through the cache no longer pays an O(N) flattening per read. Answers are unchanged.
- **`expandAll({depth?})` and `collapseAll()` on the view controller (#825, provisional).** One request (`toggle` with `containers`, #748), one layout and one `back` entry; the scene equals the one after the same toggles one by one, and a stale answer is refused as for every change. Typings in `view-controller.d.ts`. `expandAll({depth})` opens the levels 0 to depth-1 (also the inner ones a closed container hides); the engine's batch toggle takes `containers: {below: n}` for it (provisional).
- **The source digest does not depend on the view limit; the first checkpoint of a recovery session is lazy; `scene: false` of `load` is documented (#826, provisional).** The `digest` operation and `sourceDigest` of `export` with `omitSource` are of the whole imported graph for a bounded import (before: of the selection, which changed with the limit); for every other snapshot they are unchanged, so stored digests stay valid, and a bookmark of a bounded view written before still matches. With `recovery` on and the policy `auto`, an import takes no checkpoint until the first change, so a session that is only read does no full export. The typings and the integration guide say that `load` answers the whole scene unless `scene: false` is given. Only the digests of bounded imports change: a warm-start record of a bounded view made before is refused with the reason `digest` and the source is imported again (tested).
- **Warm start from a stored snapshot without laying out the view, and from the binary file (#827, provisional).** `export` takes `layout: "pending"` (JSON and `format: "binary"`): a first layout that is pending stays pending, the file holds the source graph, the options, the revisions and the view limit but no drawing, the answer says `layoutPending` and the source graph's `digest`, and `load` makes a session whose layout is pending again (it lays out on first use, with the answers of a session that laid out before the export); before, `exportSnapshot` and the binary export laid out the view first (seconds and gigabytes at the default view limit). The record form of the binary file: `createSnapshotRecord(session, {binary: true, pending})` gives `{revision, binary, options, limit, bytes?, digest}`, `session.exportBinary` and `session.restoreBinary` carry the file, `StoredSnapshot.binary` is accepted by `loadSnapshot` and the warm start (and continued by `diff`), and `createSourceCache` takes `snapshotFormat: "json" | "binary" | "pending"` for the records it stores. Reads after a warm start from either form are identical (`warm-start-binary.test.mjs`, `export_pending.rs`, platform parity); a session started from a file is recovered from the file, and a stateless request with a pending snapshot is refused as `layoutPending` (`benchmarks/results/warm-start-binary-20261215.md`).
- **A toggle that makes room (#828, provisional).** `toggle` (open) and `reveal` with `start: {carry: true}` keep every box that the opened container does not touch and push only the others, in layered and organic views of any size, also below `liftEdgesFrom` and without lifted edges. The opened container is laid out as an area of its own and keeps its top-left corner; a sibling whose area it overlaps moves right or down (whichever clears it with the smaller shift) to `nodeSpacing` from it, boxes that a moved box comes within 12 units of move on the same way, and the parents grow to the right and down up to the top. Routes of boxes that moved together are shifted with them, routes of the others stay, and the routes that touch what moved or grew are routed again around the kept ones. The answer lists `kept` and `moved` as before; where a route would run over a box or boxes would overlap, the view is laid out whole and says `declined`. `reveal` takes `start` like `toggle` does. Requests without `start` are unchanged.
- **A lens can draw the groups of a relation as bus lines (#829, provisional).** `render: {strategy: "layered" | "organic", as: "bus"}` over a lens with one grouping step by relation answers one bus line per group (id and label the group node's) with each member tapped on it; the tap is the member's own edge of the relation, so its id and direction are the graph's. A member of several groups is one box with a tap on each bus, or with `members: "perGroup"` a reference box on each further bus. Members without a group are drawn alone. Any other strategy, a grouping by kind or by several steps, and a toggle are refused naming the reason. Default answers and the other renderings are unchanged. Taps through boxes remain #220.
- **The overview can take the buses of a relation as its top level (#829 part 2, provisional).** `busRelation: {relation, container?, members?}` on the `overview` request draws one bus line per group of the relation with its members tapped on it, in a row (`busLines`, `busRows`), instead of clusters; `members: "perGroup"` draws a member once per bus. It needs the graph in the request, and is refused with `options.groups` or a lens. A request without it is answered as before.
- **The overview takes `nodeRows` for discs and boxes, and answers the rows (#830, provisional).** `nodeRows` was refused without `leafShape: "ports"`; now any leaf shape takes it. A leaf with rows is as large as its rows need (ADR 0011): a box as in import views (`boxWidth`, `boxHeight`), a disc with the half diagonal of that box as its radius, so the rows are the rectangle inscribed in it. The answer's new `rows` (`node`, `ids`, `label`, `x`, `y`, `width`, `height`, as columns) places each row of the shown leaves; discs, boxes and containers stay without overlap. Requests without `nodeRows` are byte-identical. Label geometry for groups (#712) is not part of this.
- **An import that names `graphForm` no longer parses the request into a JSON value tree, and a deferred bounded import no longer copies every id into the chunks (#839, provisional).** The import with `graphForm: "compact"` went the general way and held the whole request as a `serde_json::Value` (peak live heap 1,082 MB on a 65 MB, 580,000-element input, 3.5 times the flat form's); it is read straight into its types like any other import, and its peak equals the flat form's (287.7 MB). The placeholder snapshot takes the graph's nodes and edges into the chunks instead of copying them (peak -7 %), and the compact base is built from the chunks without a flat copy. Answers unchanged. Record: `benchmarks/results/import-peak-20261216.md`.
- **A focus set (#843, provisional).** The layout option `focusSet: [ids]` (an import option, or a `configure` option) lays a host-given set of top-level nodes out close together: the set is laid out alone (the edges between its members) and its places are kept in the derived option `focusPlaces`, which the layout reads as pins for that layout only (the host's `pins` are never written; a member the host pinned keeps the host's place and the rest of the set is laid out around it). The whole view runs the pin pipeline (pins written over the layout, not single pass); no node overlaps a member, but one may stand inside the set's bounding area. Every node outside the set is `faded: true` in the scene (omitted for false; the host draws the fade); a member inside a collapsed container is represented by that container, and when no member is in the scene (a lens or overview with ids of its own) nothing is faded. `configure` with a changed `focusSet` keeps the places the members that stay had in the snapshot (a drag or a direction change counts) and lays only the new members out beside them; any other change of the layout options lays the set out afresh; `focusSet: []` or `null` clears the set and its places, a smaller set drops the others. With `start: {carry}` the answer reports `kept`, `moved`, `added` and `removed`. Refused by name: a graph with bus lines (the pinned layout draws their taps through nodes, #220). Refused naming the id: an unknown id (known in the source graph but not in the view is fine). An empty `focusSet` (`[]`, or null in a `configure`) means no focus, in an import as in a `configure`. A direction, strategy or routing change lays the set out afresh too. Without the option the answers are unchanged (the default fingerprints).
- **`trace` over a set of nodes: everything on the paths between its members in one call (#844, provisional).** `trace` takes `nodeIds` (at least two different ids) instead of `from` and `to`, with an optional `hops` limit (0 to 1000, default none) and the usual `edgeKinds`, `maxSteps` and `overBudget`. The answer is the one of `trace` and is the union of the pairwise traces in mode `all` over all ordered pairs of members, with edge direction kept, cycles, self-loops and parallel edges included; `length` is the shortest path between two members and `found` is false when none joins two members. It is computed by one search forward from all members and one backward to them (each node keeps its two nearest distinct members), not by a trace per pair. A budget cut is reported as for the pair (`truncated`, or the refusal). An empty set, one member, an unknown id, `from` or `to` beside `nodeIds`, and `mode: "shortest"` are refused by name. It works on stateless snapshots, resident sessions and scope sessions (with `completeness`); `session.traceSet(nodeIds, {hops, ...})` in `@arqlet/engine-client`. Requests without `nodeIds` are byte-identical.

## 0.17.0 — 2026-12-14

A release about lenses and their latency. **Lenses:** a lens is drawn as a layered view (the operation `lens`, #726), with groups as
containers or as lanes, grouping by a relation, a primary place and references for multiple membership, and a switch that carries the
places both drawings share; the lens key `subgraph` restricts a scope by an expression (#657) and an overview session caches the
restriction (#740); a large scope is drawn coarse by default (#693), with the progressive first lens (ADR 0051), open ends of a scope
that count only the edges it follows (#716), and the loading of a reachable context (#447, #448). **Toggle:** `toggle` keeps the places
and collapses or expands a set of containers in one request (#727). **Binary formats:** the snapshot (`export` and `load`, #600 stage 1)
and the graph (`import` and `export`, stage 2) without JSON, opt-in. **Query:** continuation of a walk in the store with a `progress`
record (ADR 0052, #651), a query executor that reads the index in place (#314), and interning of compact graphs
(`GraphRead::indexed()`, ADR 0048). **Overview and filter:** edge labels in the overview and `labelsOmitted` (#714), merged lines that
name their edges (#731), `filter` with `dropOrphans` (#709), and the refusal of unknown keys (#710). `openOverlay` answers an overlay from
its top-level groups (#650), and changelog entries are now fragments in `changes/unreleased/` (`tools/changelog.mjs`). Default
layouts are unchanged: the 15 default views give the same geometry as 0.15.0 and 0.16.0 (`fingerprint_compare.py`: metadata only;
`layerweave-code` is regenerated from the source and is not comparable). Figures in the entries below were measured on loaded shared
machines and are indicative; each names its results file.

### Upgrading from 0.16

- **The engine version is `0.17.0`**: a snapshot from an earlier engine is refused by every operation that edits it (the rule of
  every release since 0.5), so import the graph again or lay it out again.
- **Requests that passed before are refused now (#710):** `filter` with a key in `hide` that the filter does not know (the accepted
  ones are `nodeKinds`, `nodes`, `edgeKinds`, `compact`, and `dropOrphans` since #709), and `options.hidden` of an import or
  `configure` with such a key. The refusal is `ok: false`, names the key and lists the accepted ones; nothing is applied. Snapshots
  and bookmarks that hold a hidden set load as before.
- **A `toggle` of a lane** (a container of a lens drawn with `as: "lanes"`) is refused naming it a lane, instead of "Container is not
  visible". Collapsible lanes are not built (0.18).
- **A large scope is drawn coarse by default (#693):** `openScope` with `open: true` over 1,000 members or more gets
  `liftEdges: true` and `levelOfDetail: {nodes: 1500}` unless the request names those options. To keep the old drawing send
  `options: {liftEdges: false, levelOfDetail: null}`. Scopes below 1,000 members and whole-graph imports are unchanged.
- **Open ends of a scope (#716):** an edge of a kind the scope's `edgeTypes` do not follow is no longer an open end (`boundary`,
  `boundaryCounts`, stubs, the scene's open ends); scopes without `edgeTypes` answer as before.
- **Free areas with `defaultDirection: "auto"` (#720):** route ends that lay off their boxes now lie on them, so such a drawing's
  routes can differ.
- **Answers that gain fields only when the problem or option is present:** `scene.labelsOmitted` (an answer with `portLabels` or a bus
  label may now carry it when a label is not placed), `mergedEdges` of an overview with `leafShape: "box"` and merged lines, and the
  `page`/`progress`/`scopeDefault` records of the entries below. Requests without the new options are otherwise byte-identical.
- **New options, operations and fields, all provisional:** the operations `lens` and `openOverlay`, `containers` and `start.carry` of
  `toggle`, `format: "binary"` and `bytes: true` (and the framed entry points), `demand.continuation`, the lens key `subgraph`,
  `hide.dropOrphans`, `options.edgeLabels` of `overview`.

- **Edge labels beyond the layered import (#714, provisional).** `scene.labelsOmitted` names the labels that were asked for
  (`edgeLabels`, bus and port labels) for an element in the drawing and found no place (ascending; absent when none, so every
  answer without the problem is unchanged). Scope sessions keep `options.edgeLabels` through `openScope`, `expandScope`,
  `evictScope` and `refreshScope`: the labels of edges that are not resident yet wait and are placed when the edge arrives
  (`crates/runtime/tests/edge_labels.rs`). `overview` accepts `options.edgeLabels` (it refused it as an unknown option) and answers
  `placedLabels` (`{id, kind, text, bounds}`, a box per labelled drawn edge on the middle of its visible segment, beside the line
  where that is taken) and `labelsOmitted`; a request without `edgeLabels` is byte-identical. "Unchanged" holds for answers with no
  label option set: with `portLabels` or a bus label, a default answer may now carry `labelsOmitted` when one of them is not placed.
  The columnar scene describes `labelsOmitted` (when non-empty) and the scene filter narrows it to what is drawn. The list holds
  ids only (an edge, a bus and a port with one id show as one). Not yet: labels of aggregated edges or of the count they stand for. Types: `Scene.labelsOmitted`, `Overview.placedLabels`,
  `Overview.labelsOmitted` in `@arqlet/contracts`. See `docs/configuration.md`.

- **The open ends of a scope count only the edges it follows (#716, provisional).** A scope with `edgeTypes` (a neighbourhood,
  or the rule of an expression) used to list every edge across its cut in `boundary`, `boundaryCounts`, the stubs and the scene's
  open ends, whatever the kind, so an end saying 14 edges out could open one box. Now an edge of a kind the scope does not follow
  is not an open end of it, at `unresolved` and at `all` alike (it is not a stub reason either); the edges among the members keep
  every kind. `expandScope` and `evictScope` keep the rule (the declared `edgeTypes`), and an edge of another kind between a new
  member and an old one is an ordinary edge, not a `blockMismatch`. An `expandScope` with `edgeTypes` of its own follows those
  kinds for that step only: it does not extend the scope's followed kinds, so the open ends of the new members stay those of
  the declared `edgeTypes`. A query (`demand: {structure: true}`) and the other reads on such a scope do not read edges of the
  other kinds (a block may list them without a `blockMismatch`), and their `completeness` carries `edgeTypes`, the kinds that
  were read. Scopes without `edgeTypes` answer as before. A scope whose
  `edgeTypes` name a kind the graph lacks is not refused: the blocks of a store do not list its edge kinds.

- **Query continuation in the store and the `progress` record (ADR 0052, #651, provisional; opt-in).** With `demand: {structure: true, continuation: true}` a query on a
  scope session whose walk meets open ends and is of the form `MATCH (a {id: $a})-[:T*1..n]->(b) RETURN DISTINCT b...` (or `<-[..]-`, with an optional end label, and a
  deduplication before any `SKIP`/`LIMIT`) is lowered to a `reach` step plan: the demand answer carries `demand.continue: {token, plan, limit?}` beside `blocks`. A host
  whose store can walk (the reference adapter's `continue`, a recursive query) runs it and repeats the query with `continued: {token, rows, more?, ran}`; the engine checks the
  query (`q`), the plan hash and the rows (`continuationMismatch`) and the store revision (`stale`), demands blocks for the row ids only, and answers the rows of the full graph.
  A host without the capability, a store that answers `unsupported` and a query outside the subset load blocks as before; the final answer says which path ran
  (`continuation: {used, reason?}`). Every answer of such a request carries `progress: {phase, reason?, round, pending, store?, estimate?}` (exact facts; an estimate is a lower
  bound and never exact; no times). Requests without `continuation: true` are answered byte for byte as before (a test compares them). New: `arqlet_query_cypher::reach`,
  `arqlet_query_json::progress`, the key `continued` of `session.query` and the types `ContinueStep`, `ContinuedRows`, `QueryProgress` in `session.d.ts`; the e2e harness gets
  the host loop `queryContinued`. No performance is claimed: nothing was measured. **Upgrading:** nothing without the opt-in.
- **A binary snapshot, `export` and `load` without JSON** (ADR 0046 stage 1, #600; provisional, opt-in). `export` with `format: "binary"`
  (and `content: true` for the session's content) answers the snapshot as an `ARQB` file beside the JSON answer, `load` with
  `bytes: true` reads it; the default stays JSON and every JSON answer is unchanged. The file has a header, a section table, CRC-32C
  per section, one string table, nodes and edges as little-endian columns, and the rest (constraints, options, the layout state,
  the scope record, the content) as canonical JSON written once through the serde types. A damaged, cut, wrong-version, over-cap or
  foreign file is refused (`badBinary`, `unsupportedFormat`, `engineMismatch`, `tooLarge`) before anything is built, and the session
  stays as it was. Entry points: `EngineSession::run_framed`, the WASM export `lw_session_run_framed`, the Node addon's
  `sessionRunFramed`, `session.framed(request, bytes)` in `@arqlet/node` and `@arqlet/engine-client`. The same bytes natively and in
  WASM (`tools/platform-parity.mjs`). Measurements: `benchmarks/results/binary-snapshot-20261213.md`. Not yet: the framed mode of
  `layout-command` and `server.py`, graph import in binary (stage 2).

- **`options.hidden` of an import or `configure` refuses a key the filter does not know (#710).** As `filter` does for `hide`
  (`ok: false`, the key named, the accepted ones listed: `nodeKinds`, `nodes`, `edgeKinds`, `compact`), instead of ignoring it.
  Only requests are checked: a snapshot or bookmark that holds a hidden set loads as before.
- **A line of the overview that merges edges names them (#731, provisional).** With `leafShape: "box"` the overview draws one
  line per ordered pair of nodes; `edgeWeight` added the edges up, but the
  line kept only the first edge's kind and the answer did not say which edges it stood for, so edges of different kinds between
  the same two nodes looked like one. The answer now has `mergedEdges: [{edge, edgeIds, kinds, count}]` for each line that
  stands for more than one edge (`edge` is the line's index in `edges`, `kinds` each kind once in order of first use, `count`
  the number of edges; the line's `edgeWeight` adds up what those edges stand for, so it is larger when an edge has a weight of its own). The counts are unchanged and agree with the layered scene; the two directions
  and self-loops stay lines of their own. An answer without a merged line has no `mergedEdges` and is byte-identical to before.
  With `leafShape: "ports"` the lines that are split by port pair are not named (only those that are not split), and the
  lines a `nodeBudget` aggregates below a shut container are not named either (they are counted by `edgeWeight` only, and
  those answers are unchanged).

- **`filter` refuses a key of `hide` it does not know (#710).** `hide: {edgeKinds: [], where: {...}}` or a misspelt `edgeKind` was
  answered `ok: true` with the unknown key ignored. It is now refused (`ok: false`, nothing applied, the revision unchanged) with
  the key named and the accepted ones listed (`nodeKinds`, `nodes`, `edgeKinds`, `compact`). The accepted keys answer as before.
  Top-level keys of the request are not checked: they are shared by every operation (`scene`, `snapshot`, the expected revisions).

- **Overlays without the whole model: `openOverlay` (#650, ADR 0049 section 5a, provisional).** A new stateless operation answers the
  scene of an overlay (a layout of the whole model that the host made earlier: the grouping tree with a box per node, and the edges
  lifted to the outermost differing containers with counts) from its top-level groups, at the overlay's places. The first demand
  (`openScope`'s shape, answered by `referenceBlocks`) names the top-level ids only; `expand: [ids]` opens groups and demands their
  children only. With `graph` in the request the content is the resident model and the answer is the same. A request or block of
  another revision than the overlay's is `stale`; a block that contradicts the overlay is `blockMismatch`. Added fields and a new
  operation only: every other answer is unchanged. Tests: `overlay_scene::` and "openOverlay" lines in `tools/platform-parity.mjs`.
- **Fixed: route ends lay off their boxes with `defaultDirection: "auto"` (#720).** A free area (`auto`, strategy `compact` or `shortest`) arranges both orientations and keeps one; the state the layered plan is built from (port and lane offsets, border orders, capacity seeds) was left by the arrangement made last (top to bottom), also when left to right was chosen. The routes then followed the offsets of a drawing that was not the one shown (in a flat star, 63 units below the boxes). The state of the first arrangement is now set aside and restored when it is chosen. Fixed directions (the default `lr`, `tb`) do not take this path: their output is unchanged. The output of free areas changes: those that choose left to right (they were drawn with the other arrangement's routes), and with `abstractRouting` also those that choose top to bottom (their capacity seeds held both arrangements' seeds, now only the chosen one's). Test: `crates/runtime/tests/scene_route_ends.rs`.
- **Behaviour change: a large scope is drawn coarse by default (#693, ADR 0051 section 6, provisional).** `openScope` with
  `open: true` over a scope of 1,000 members or more now gets `liftEdges: true` and `levelOfDetail: {nodes: 1500}` unless the
  request names those options (a present key wins: `liftEdges: false`, `levelOfDetail: null`, a budget of its own). The first scene of
  such a lens has collapsed containers and weighted routes instead of every box and every edge; the answer carries
  `scopeDefault: {members, threshold, liftEdges?, nodes?}` so a host can show "coarse" and offer the detail. To keep the old
  drawing send `options: {liftEdges: false, levelOfDetail: null}`. `expandScope` and `refreshScope` follow the rule: a scope that grows
  across the threshold (no `layout` named, no such option in the request or the session) is drawn again fresh with the default, and
  a coarse scope's patches stay coarse; the applied defaults persist in the session's options. Fix: a fresh re-import of a scope
  (`expandScope` or `refreshScope` with `layout: "fresh"`, or a refresh that is not a patch) used to start from the default options
  and so dropped the session's other options (for example `selfLoopClearance`); it now starts from the session's options, the
  request's `options` over them key by key. Scopes below 1,000 members and whole-graph imports are unchanged
  (the default fingerprints are identical). The threshold and the budget are provisional and to be checked against real data.

- **The query executor reads the index's CSR rows in place** (#314, provisional). A defaulted method on `GraphStore`,
  `edge_row(node, direction) -> Option<EdgeRow>` (a borrowed slice of edge ids plus the edge table), lets a store that
  keeps prebuilt rows for `Out` and `In` say so; `ModelStore` does (the CSR of `ModelIndex`, which a patch already carries over), and
  the executor then neither allocates its per-run cache for those directions nor copies the edges of each node it meets. `Both`
  stays on the per-run cache (the merged row is made per run), and so does every other store (the defaults answer `None`). Rows,
  their order, errors and the steps counted are unchanged (`crates/query-model/tests/csr.rs`: random graphs with parallel edges,
  self-loops, cycles and unresolved edges, and after random patches, against the per-run cache and a fresh index). Measurements:
  `benchmarks/results/query-csr-20261213.md` (instructions retired against main: anchored typed walks 17 to 31 % fewer, hub expansions 4 to 9 % fewer, the two-hop over all nodes 4 % fewer).
  **Upgrading:** nothing for an implementer of `GraphStore`; a wrapper that forwards the seeks should forward `edge_row` as well.
- **Open ends in layout and scene: the levels of `appearance.openEnds` (#447, ADR 0032 addendum A1, provisional).** The boolean
  becomes `"hidden"` (default, omitted: every default scene, snapshot and fingerprint is unchanged), `"unresolved"` and `"all"`
  (`true`, `false` and `null` are refused, with an error that names the three levels). `"unresolved"` draws the edges without a target and the edges to an id the graph does not have as a short
  segment from the known end, in the flow direction, with a thick end point, a count and the missing ids (`scene.openEnds`), now
  also for a graph imported whole: with the option, an import keeps those edges in the new `Snapshot.openEdges` (an edge to a
  missing id is no longer refused at that level; `sourceGraph` and `graph` do not contain those edges: they are those of the import
  without the option, and the edges live in `openEdges`, which `export`, `load` and every operation that makes a snapshot carry;
  an edge whose source is missing is refused as ever, and a patch that touches an open edge is refused with the reason). `"all"`
  also draws the stubs of a scope session as greyed nodes at their place in the store's hierarchy, with their edges, listed in the
  new `Scene.stubs` (the marker a host loads them by); the stubs are no longer segments. New: `OpenEnds`, `Scene.stubs`,
  `Snapshot.openEdges` (contracts regenerated), the SVG viewer greys the stubs. Not built: aggregation of stubs inside one outside
  container, caching of the second layout, `openEdges` through edits and shared-source views.
- **Demo page: browser walk, light theme, intro and a hero image (ADR 0047, #608, provisional; no engine change).** `apps/demo/browser-walk.mjs` walks every tour step (and the lens buttons and the drill-down) in a real headless Chrome over the DevTools protocol, with no new dependency (the client of `apps/playground/browser-checks`), under `serve.mjs` and under `python3 -m http.server`, in both themes. It fails on a console error or warning, an exception, a CSP violation, a failed or 4xx/5xx request, a step whose result area says it failed, an empty drawing, a missing hero image or intro, a failed theme toggle, and on low contrast of text, the stub boxes and the edges; `build.sh` runs it after the smoke test, so the CI job `demo` does too. The page is light by default and dark by `prefers-color-scheme` or a toggle remembered in `localStorage` (`theme.js`); the scene viewer uses its light sheet in the light theme. A new intro says what Arqlet is and lists its capabilities with a link each and which the tour shows. The hero image is the engine's own output: a Wikidata extract (CC0, doctoral-advisor relations in Sommerfeld's academic family, `apps/demo/data/wikidata-physicists.json`, fetched by `apps/demo/fetch-wikidata.mjs`, record in `datasets.json`) laid out with the strategy `octilinear` and `octilinearRefine` and drawn by `renderSvg` in the metro style at build time, inlined with CSS variables for both themes. A dataset that cannot be fetched now says which file and that the server may have stopped; `serve.mjs` answers a malformed URL with 400 instead of failing.
- **`GraphRead::indexed()`; the query index reads the columns of a compact graph** (ADR 0048 stage 2, PR 3 part b; provisional). A new
  defaulted method `fn indexed(&self) -> bool { false }` says that the column methods (`ends`, `parent_of`, `node_id_str`, ...) answer in
  O(1); `CompactGraph` returns `true` and `&T`, `Arc` and `Box` forward it. `ModelIndex::new`, `apply_patch` and `apply_appended` use the
  columns when it is `true` (no `Node` or `Edge` is decoded) and the tables as before when it is `false`, so flat graphs are
  unchanged (a graph with a repeated node id reads through its edges in both cases). Building the index over a compact graph of 100,000
  nodes and 300,000 edges took 1.5 to 2.9 s before and 65 to 226 ms now (loaded Apple M3). No answer changes. **Upgrading:** nothing
  for an implementer of `GraphRead` (the method has a default); one that keeps O(1) columns overrides `indexed` to say so.
- **Lens expression: `order: degree` leaves unresolved edges out; `sceneWithDemand` (ADR 0050, provisional).** The degree of a
  candidate counts the edges as stored (parallel edges each, a self-loop once) and no longer counts an edge without a target or to an
  id the store lacks, so an expression that orders by degree can take its members in another order than before (an expression without
  `order: degree` is answered as before; `scope_golden` is unchanged). The `bound` of a cut stays its own key, never a `completeness`
  reason (pinned by a test). The engine client's `session.sceneWithDemand({fields, round?})` gives `{scene, demand?, demandSize?}`
  from one answer; `scene()` is unchanged. Docs: rule for structural against content demands (integration guide, ADR 0049), the
  reserved key `weight`, and the decision log of ADR 0050 (`q` not normalised, `labels` on its own path, the scope owns the subgraph).

- **`memory` counts the query index of a session in the shared store (#583, provisional).** `parts.queryCache` was missing from the
  `memory` answer of a session run by `SharedSessionStore` after its first read: readers build the index into the published revision,
  the writer takes it over, and the figure that leaves out what other holders share read the revision's hold as "not ours". `memory`
  now names what the session's store holds (`heap_bytes`): 28.0 MB at 180,000 nodes and 400,000 edges after a `neighbourhood` read (the
  live heap grew 32.0 MB; `benchmarks/results/first-view-rss-20261213.md`), so `total` grows by it (the store's byte limit counted it already, through `heap_estimate`). A session run
  alone reported it already and is unchanged. The new key appears in `parts` only after a read; no other answer changes. The first
  view's under-count (23.7 against 31.6 MB live) has no missing part: no field of the snapshot beyond the counted ones holds more than a few bytes, the
  difference is in the JSON-length stand-ins of `layeredPlans` and `snapshotRest`. Also: the first view's peak and where it comes from
  (`benchmarks/results/first-view-rss-20261213.md`; measured, not changed).
- **The engine-client forwards the display fields of a lens** (ADR 0049 section 3, #681 follow-up; provisional). `openScope`,
  `expandScope`, `refreshScope` (and their `...With` forms) take `fields` in their init, and `session.scene({fields})` asks the scene
  with them (not cached). The `ok` answer of a scope method carries `demand` and `demandSize` for what the scene marks `missing`; the
  client does not load it: the host loads with `payload` and asks again. Without `fields` nothing is sent.

- **`session.openScope` passes `payloadBudget` on** (#662 follow-up). The engine-client declared `payloadBudget` in
  `session.d.ts` but did not send it; a scope opened through the client was unbounded. Now forwarded as given.

- **A view's descriptor normalizes commuting edits** (#425; provisional). A run of `direction`s of a view is reduced to the last one per
  container, a run of `toggle`s of containers that do not contain one another to the nodes toggled an odd number of times (only
  where a toggle draws from the state alone: no `visibleNodeBudget` or `localToggle`, and with `localToggleAuto` (the default) only in a
  selection too small for its rule to ever continue the drawing, and only in a list with no `configure`, `filter`, `reveal` or
  `restore`, since the final state cannot tell what each toggle ran under; otherwise toggles keep their order and only adjacent pairs of one node
  cancel), both in the order of their ids. A toggle, a direction or any other edit ends the run of the others. So
  `toggle d0, toggle d1, toggle d0` and `toggle d1`, or `toggle d0, toggle d1` and `toggle d1, toggle d0`, give one `viewKey` and
  one cached view instead of two. Toggles of nested containers, a toggle and a direction, and every other edit keep their order. No answer changes except the
  `viewKey` (and the `descriptor`'s `edits`) of a view with more than one toggle or direction. **Compatibility:** a `viewKey` that a host stored from an earlier version for such a view is no longer the key the same edits reach now: `openView({viewKey})` finds no view (a miss, as for any unknown key), and `openView({descriptor, viewKey})` with the stored pair is refused (`The viewKey … is not that of the descriptor`); the stored descriptor without the key opens the view and gives the new key. Keys of views with at most one edit, or only edits of one kind already in the sorted order, are unchanged.
- **Lens expression, step 1: the lens key `subgraph`** (#657, ADR 0050 sections 1 and 4, proposed; provisional). A lens (or an
  `overview` request) may carry `subgraph: {seeds, expand?}`, the form of the expression scope: seeds `{subtree, depth?}` or
  `{query, params?, column?}` and the closed rule `expand {hops, direction, edgeTypes, nodeKinds, order, limit}`. It is evaluated
  first, over the graph the overview lays out (the scope resolver runs in rounds against that graph), then the grouping and the
  rendering see the members and the edges among them only: a lens with `{seeds: {query: "MATCH (n) WHERE n.kind = 'person' RETURN
  n"}, expand: {hops: 0}}` answers an overview with persons only. The answer adds `overview.subgraph: {q, members, edges, bound?}`
  (`q` the hash of the expression, `bound` the rule's `limit` apart from anything incomplete). A request without `subgraph`, and every
  lens without one, answers byte for byte as before. A query seed reads the kind, label, id and parent of the nodes (an overview
  holds no properties) and needs the cargo feature `query`; `community` and `search` seeds, set operations, a graph with buses or
  memberships, and the evaluation on a scope session with a token that names the expression are refused or left (see ADR 0050).
- **Lens expression, step 1** (#657, ADR 0050 sections 1 to 5, proposed; provisional). `openScope` accepts
  `scope: {kind: "expression", seeds, expand?}`: seeds `{subtree, depth?}` or `{query, params?, column?}` (a query is read over the graph
  of the session, needs the cargo feature `query`), and the closed rule `expand {hops, direction, edgeTypes, nodeKinds, order,
  limit}` (breadth first by level, ties by id, induced edges). The answer adds `q` (hash of the expression) and, with a `limit`,
  `bound` apart from `completeness`. The `neighbourhood` and `subtree` kinds go through the same resolver; their answers are
  unchanged. Not yet: `community` and `search` seeds, set operations, `order` by a node property, a query
  seed on a scope session, and `expandScope`, `evictScope` and `refreshScope` of an expression scope (refused).
- **Display fields of a lens** (ADR 0049 section 3; provisional, optional). A request that answers a scene (`openScope` with `open`,
  `expandScope`, `refreshScope`, `scene`, any edit) may carry `fields: {nodes?: {kind: [key]}, edges?: {kind: [key]}}`. Each scene node
  and route of a named kind then has `fields: {values, missing}`: a loaded key in `values` (null where the store has no value), a key
  not loaded yet in `missing`, never an empty value. What is missing is demanded in the same answer (`demand: {columns, rows, round}`,
  `demandSize`, the shape of the payload's demand; the answer stays `ok`), the host loads it with `payload` and `loaded`, and the next
  answer carries the values. A demand over `maxDemand` is not made (`demandSize` and `maxDemand` say so) and the fields stay missing.
  Loading respects `payloadBudget`: an answer that carries all its fields makes those elements the most recently read and then evicts
  the oldest until the payload is within the budget. The list belongs to the request, not to the session; without it every answer is
  unchanged, and a malformed list is refused before anything changes. A container or collapsed box (`aggregate`) has no fields.
  `SceneNode` and `SceneRoute` of `@arqlet/contracts` gain `fields?: SceneFields`.
  A payload budget smaller than the fields of one scene makes every scene request demand again (the values are in the loading
  answer, then evicted): keep the budget above one view's fields. This is the first `ok: true` answer with a `demand`: a host looks
  for `demand` in ok answers too. A request with `scene: false`, or an op that answers no scene, ignores `fields`.
  Not yet: default fields declared by the host per
  kind, the key in the lens (`subgraph`), the members of a bundled route, and the engine-client (`session.openScope` does not forward
  `fields`, as it does not forward `payloadBudget`).
- **A byte budget for the payload of a scope session** (ADR 0049 section 3, first slice; provisional). `openScope` with `open: true`
  takes `payloadBudget` (portable bytes of the properties of nodes and edges, as `Side::model_bytes`; absent: unbounded, nothing
  changes). The session then loads its payload on demand, and a `payload` request that says what it loaded (`loaded`) is accepted on a
  scope session (the answer to a property demand; a plain write is still refused). After each `query` answer with rows, the least
  recently read elements go (a payload change `{evict: {nodes, edges}}`, in the change log; ties by side and id, the same on every
  platform) until the payload is within the budget; a later read demands the properties again. The structure is not touched. `memory`
  reports `payload: {bytes, budget, evicted}` apart. Not yet: a payload revision independent of the content revision (an overlay).
  **Behaviour change for hosts:** a scope-session `query` with `demand: {structure: true}` over content that loads on demand
  (`payload` with `loaded`) now answers a property demand (`error: "demand"` with `columns` and `rows`) where it used to read every
  unloaded property as null and answer rows from that; a host that loads on demand and sends `demand.structure` must serve it, as
  it does for a query without `demand`. A scope session accepts a `payload` only as the answer to a demand (`op`, `set` and
  `loaded` and nothing else; not `loaded: {complete: true}`); `unset`, `clear`, `dropKeys` and `evict` stay refused. A query whose
  answer reads more payload than the budget keeps is answered and then evicted at once, so the next identical query demands it
  again; reads through a range or ordered filter are stamped like any other (an on-demand session does not use property indexes).
- **The hierarchy index is carried across the structural patches that can be derived exactly** (#531; provisional). After a write that
  adds nodes, appends edges or changes nodes in kind, label or shape, the next revision's derived data starts with the base hierarchy
  of every plain lens (no groups) made from the old one and the patches, instead of empty; any other patch (a removal, a move, a change
  of an edge's ends or weight, memberships) or a base it cannot prove (groups, buses, ports, a gap in the write log) builds it again
  as before. The clustered hierarchies (communities, satellites) are not carried: their detection reads the whole graph. Answers are
  byte-identical to a fresh build (tests `overview_index_carry::`: one per patch kind and a seeded random mix against a source opened
  on the patched graph). Measured: `benchmarks/results/overview-index-carry-20261213.md`.

- **A carried switch into clusters made now arranges those clusters anew** (#255). With `start.carry`, the nodes inside a cluster
  made by this layout are no longer carried from their scattered old places (the cluster's disc still starts at its members' old
  centre), and a container holding such clusters settles at full temperature. On a regrouped switch to `communities: 40` the largest
  move at 10,000 nodes drops from 255 % to 216 % of the old root radius (a fresh layout: 235 %), the root disc from ×2.24 to ×1.68.
  `continuation.carried` counts only the groups still carried then (e.g. 1 instead of 161; `anew` unchanged). Layouts without
  `carry`, and carried switches without new clusters, are unchanged.

- **A session without an engine session reuses clusters only when the detection options are the same** (#265). `createOverviewSession`
  (non-resident) took `communityAlgorithm` and `communityResolution` out of its decision to continue on the last clusters, which the
  engine's hierarchy key includes; a request that changed only one continued as if the clusters were the same. It is now refused as
  for any other cluster option (`The clusters changed since the last overview; lay out without start.`). The defaults written out
  (`louvain`, 1) count as unset. Documented: a small `workBudget` can make the engine rebuild where the client converts.

- **The open batch counts in the session's weight, and a batch can be limited** (#509; provisional, opt-in). The overlay of a
  batch (touched entities, payloads, net change) is part of `heap_estimate`, so the session store's and the shared book's byte limit
  and eviction see a long batch; it is updated per write from the entries that write changed (no recount), and `memory` names it
  `batch` while one is open. `begin` takes `maxWrites` and `maxBytes`; a `write` over one is refused with `{ok: false, error:
  "batchTooLarge", limit, max, wanted, writes, bytes}` and the batch stays as it was. Without them nothing changes, and no answer
  has a new field. `session.batch.begin({maxWrites, maxBytes})` in `@arqlet/engine-client`.
- **`GraphRead` returns its nodes and edges through associated types** (ADR 0048 stage 2, step 1; provisional). `node(at)` and
  `edge(at)` return `Self::NodeRef<'_>` and `Self::EdgeRef<'_>` (`Deref` to `Node` and `Edge`), so a compact graph can later answer
  by value. The flat types and the wrappers return `&Node` and `&Edge` as before. `ids::Table` takes ids through `Fn(usize) -> S`
  with `S: Deref<Target = str>`. No answer changes. **Upgrading:** an implementer of `GraphRead` outside this workspace adds
  `type NodeRef<'a> = &'a Node where Self: 'a;` and `type EdgeRef<'a> = &'a Edge where Self: 'a;`.
- **`GraphRead`: the iterators yield the associated types; `CompactGraph` is a `GraphRead`** (ADR 0048 stage 2, PR 2; provisional).
  `node_iter`, `edge_iter` and their `_from` forms yield `Self::NodeRef<'_>` and `Self::EdgeRef<'_>` instead of `&Node` and
  `&Edge`: for every flat or chunked type that is the same type, so callers and implementers that name `&Node` keep compiling.
  `CompactGraph` implements `GraphRead` with owned `CompactNode` and `CompactEdge` (decoded, `Deref`). Nothing is wired into a session: no answer changes.
- **`GraphStore` lends labels and ids as `Cow<str>`; `ModelStore` and `arqlet-query-json` take any `GraphRead`, `CompactGraph` included**
  (ADR 0048 stage 2, PR 3; provisional; API change of the published `arqlet-query`, `arqlet-query-model` and `arqlet-query-json`).
  `GraphStore::node_label` and `edge_type` return `Cow<'_, str>` (borrowed from a store that holds the string, owned from one that
  decodes it), and so do `ModelStore::node_id` and `edge_id`. `GraphRead` gains four methods with default bodies (`node_id_str`,
  `edge_id_str`, `node_kind_str`, `edge_kind_str`; the flat and chunked types and the wrappers borrow, `CompactGraph` borrows kinds
  and decodes ids). `LendingRead` (and its `node_lent` and `edge_lent`) is gone. No answer changes: a `ModelStore` over
  `CompactGraph::build` of a graph answers every oracle case as over the flat graph. **Upgrading:** an implementer of
  `GraphStore` changes `fn node_label(&self, n: NodeId) -> &str` to `-> Cow<'_, str>` (and `edge_type` likewise), returning
  `Cow::from(the_str)` (or `.into()`); a caller that needs a `&str` takes `&*store.node_label(n)`; a comparison with a `String`
  compares with `.as_str()`. Code that bounded a generic reader by `LendingRead` (the entry points of `arqlet-query-json`, `ModelStore`)
  bounds it by `GraphRead`. A `GraphRead` implementer needs nothing (the defaults clone) and may override the four methods to borrow.
- **Added: the graph as a binary file, `import` and `export` without JSON (ADR 0046 stage 2, #600; provisional).** `import` with
  `bytes: true` reads an `ARQB` graph file (`kind` 1: string table, node and edge columns, the graph's constraints, ports and buses as
  one JSON value) that comes beside the request instead of `graph`, and `export` with `format: "binary"` and `graph` writes one
  (`graph` as an object: that graph as it is, unresolved edges included; `graph: true`: the session's source graph). The session
  answers, exports and lays out as after the JSON import; the same bytes natively and in WASM; every refusal of stage 1 applies
  (`badBinary`, `unsupportedFormat`, `tooLarge`, a snapshot file given as a graph is refused naming its kind) and leaves the session
  as it was. Through the framed call of stage 1 (`lw_session_run_framed`, `sessionRunFramed`, `session.framed`); JSON stays the
  default and the reference. Measured: `benchmarks/results/binary-graph-20261213.md`.
  Refused with `badRequest`: `maxFileBytes` or `verifyCrc` of the wrong type (also for `load`), `graph` with `bytes: true`; with an
  `error` naming the form: `export` `graph` that is neither an object nor `true`; `partialSession`: `graph: true` of a scope session.
- **`filter` hides the nodes a hide leaves without an edge (#709, provisional).** `hide: {dropOrphans: true}` also hides a node that had an edge and lost its last visible one through the hide (a hidden edge kind, or a hidden node at the other end), so "awards off" leaves no award boxes; nodes that never had an edge stay, and one pass only. Off by default and omitted from snapshots when off, so answers without it are unchanged; a value that is not a boolean is refused.
- **Fixed: `renderSvg` shows the whole label of a leaf that fits its box (#713).** A leaf label was cut at 23 characters whatever the
  box width. It is now cut by the box width: the whole label when it fits, else a prefix with an ellipsis, with the full label in a
  `<title>` (the node's `aria-label` already had it). The option `labelWidth(text, fontSize)` gives a font metric (provisional);
  the default is 7 units per character, so a default box of 180 cuts where it did (the golden SVGs are unchanged).
- **The operation `lens` draws a lens as a layered view (#726, provisional, ADR 0049 addendum step 1).** A lens `{grouping?, filter?,
  render: {strategy: "layered", as: "containers"}}` makes containers of its groups: `grouping` is an ordered list (later steps nest),
  `{by: "kind"}` or `{by: {relation, container}}`, where the node at the far end of the relation is the group (one box with its own
  label, id `parentId/id` when nested) and a member without a value is in `none:<step>` ("No group"). A node in several groups has a
  primary place and a reference in each other group (`ref:<group>:<node>`); `filter` drops members and edges. `toggle` of a group
  with `start: {carry: true}` continues the drawing (ADR 0037) and the answer lists `kept` and `moved` (`declined` where it could
  not); `carry: "required"` refuses instead. Without a session the operation answers from `graph` (or a lens `snapshot` with
  `toggle`) and `dispatch` stays stateless; a session keeps the lens view, follows its source (`patch`) and counts a `lensVersion`.
  `revision`, `layoutVersion` and `lensVersion` of an older value are refused naming both. Every other strategy, `as: "lanes"`,
  `by: "containment"` and explicit `groups` are refused naming them, as are a lens that would draw over 200000 boxes (references
  multiply) and a group id that is a member's id. The answer's `dropped` counts by reason what the lens left out (filtered nodes, group
  nodes whose own places in other steps are not drawn, unresolved edges, edges of the grouping relation, of a filtered kind, or with
  an end that is not a member); a lifted route stands for all the edges of its pair of boxes (`weight`, `backWeight`, the first
  edge's id). A session's lens view ends with every `import`, `load`, `recall` and `restore`, and a re-asked lens notices a changed
  label or kind, not only structure. The fixture and its independent oracle are in `examples/lens/`.
- **Added: a lens as lanes, collapse in one request, switching a lens with carry (ADR 0049 addendum, step 2, #726; provisional).**
  `render: {strategy: "layered", as: "lanes"}` draws one lane per group of the lens (one grouping step; members in their lane, a
  reference box in each further lane; the lanes come from a transient memberships dimension of the lens view, never of the source).
  The `lens` operation also takes `containers: "all" | {depth: n} | [ids]` with `to: "collapsed" | "expanded"` (the shape of the general `toggle`), answered as one scene
  equal to the toggles one by one. Provisional: a `lens` request with `start: {carry}` over an open lens view (or over `snapshot`, `graph` and
  `lens` statelessly) switches the grouping or filter, pins the boxes both drawings have and answers `kept`, `moved`, `added`,
  `removed`, `declined`. Collapsing a lane is refused naming #727. Measured: the carry does not keep the places at 300 to 1000
  persons and costs about twice a fresh request, so no guarantee or speedup is claimed (`benchmarks/results/lens-switch-20261213.md`).
- **`toggle` keeps the places, collapses or expands a set of containers in one request, and names lanes (#727, provisional, ADR 0049 addendum A5).** `start: {carry: true | "required" | {tolerance}}` continues the drawing (the local toggle, ADR 0037, for this request only) and the answer adds `kept`, `moved` (`id`, `dx`, `dy`), `added`, `removed` and `declined` (the reason, where the view was laid out whole); `"required"` refuses instead; the shape is that of `lens`. `containers: "all" | {depth: n} | [ids]` with `to: "collapsed" | "expanded"` replaces `nodeId` and answers one layout, equal to the same toggles one by one. Without these keys the answer is `{ok, snapshot}` as before; a stale request is still refused. A toggle of a lane (`as: lanes`) is refused naming it a lane; collapsible lanes are not built.
- **Fixed: an overview session keeps the restriction of a subgraph lens (#740).** `OverviewSession` evaluated the lens's `subgraph` on every request and built new derived data, so the result cache never hit. It now keeps the last restriction (the members, their derived data and the report) keyed by the expression's hash `q` and the graph it was restricted from; the same lens again, or only another grouping, reuses it, and another expression or a new graph evaluates anew. Answers are unchanged. On `code-100000` (17 193 members) the second request of the same lens takes 2.6 ms instead of 3.4 s (`benchmarks/results/subgraph-cache-20261213.md`). A query seed with no hit stays refused (ADR 0050).

## 0.16.0 — 2026-12-12

A release about partial-graph sessions, memory and lenses. **Partial-graph scope sessions (ADR 0043, 0044; provisional):** a scope
session opens without a layout (`layout: "defer"`, `scene: false`; #598), refuses a scope over the view limit before it resolves it,
evicts members back to stubs and expands under a budget in nodes or portable bytes (#448, #573, #599), pages a hub (`limit`,
`after`, `maxNew`; #584) and, **by default since this release**, pages a hub expansion over 500 new members on its own
(`autoPage`), is brought to a newer store revision by diff (`refreshScope`; #585), and answers queries that demand their
missing frontier, with an optional first page when the demand is too large (#582). The `subtree` and `labels` scopes were added
(#587). **Memory:** a structure-only session holds its graph once (#583, lever 2 for a deferred import), a Node request or answer
above V8's 512 MiB string limit passes as a `Buffer` (#614), the WASM engine reserves memory after each grow, which makes large
requests cheaper in instructions (#615), and a session can take an opt-in byte cap (`maxBytes`; #590). **Lenses and overviews:**
containment is now the explicit default lens (#530), drill-down boxes and ports (#532, opt-in), naming rules and `colorBy` with purity
(#296), and the playground overview gains grouping, leaf shape and colour-by controls. **Query:** edge property seeks, list and path
predicates on `shortestPath`, `x IN $list` as a set lookup, `MERGE` and `REMOVE` in `queryWrite`, and the fixes named below. Default
layouts are unchanged: the reference fingerprints of the 15 default views (`fingerprints-20261212-default-0.16.0.jsonl`) were
recorded again for this release. Figures in the entries below were measured on loaded shared machines and are indicative;
each names its results file.

### Upgrading from 0.15

- **The engine version is `0.16.0`**: a snapshot from an earlier engine is refused by every operation that edits it (the rule of
  every release since 0.5), so import the graph again or lay it out again.
- **`autoPage` is now the default on a scope session (step 6d).** An `expandScope` of a hub (`at`, `hops: 1`, no `limit`, `after`
  or `maxNew`) that would bring more than 500 new members now answers the first 250 and a continuation `page.next`. Follow it
  (`limit: page.limit`, `after: page.next`, `storeRevision: page.storeRevision`) or open the session with `autoPage: false` for the
  unpaged answers of 0.15. Up to 500 new members, and with any explicit page field, nothing changes. Snapshots without
  `partial.autoPage` have the default.
- **The default containment lens is explicit (#530).** A request or lens without `options.containment` is read as `{split: 120}`.
  The answers are unchanged (measured on the reference graphs, see the entry), but the hierarchy key of a default request now holds
  `containment` and `split`: a lens set's `derived` data written by 0.15 for a default lens is a miss once and is rebuilt (never
  applied wrongly). `containment: false` is the communities mode.
- **`openScope` and `expandScope` over the view limit (#598):** `openScope` over 10,000 members answers the structured
  `{error: "viewLimit", wanted, atLeast, limit}` instead of the plain string `"View limit must be between 1 and 10000"`, and
  `expandScope` is refused with `viewLimit` when the scope would pass 10,000 members (it was not bounded before).
- **Node addon (#614):** a string call whose answer is above V8's string limit answers `{ok: false, error: "tooLargeForString",
  length, limit, hint}` instead of failing inside napi, and `run`/`session.run` of a request whose `JSON.stringify` is too long
  throw an error that names the bytes calls (`run.bytes`, `session.bytes`). The string API is otherwise unchanged.
- **WASM (#615):** `linearMemoryBytes` is higher by up to the reserve (`max(16 MiB, memory / 8)`); `heapPeakBytes` and the live
  heap, and every answer, are unchanged.
- **Overview answers (#555, #296, #532):** an answer to a request without `nodeBudget` with 20,000 nodes or more carries
  `hint: {nodes, suggestedNodeBudget}`; `colors`, `purity`, `boxWidth`, `boxHeight` and `ports` appear only when the request asks
  for `colorBy` or `leafShape`.
- **`queryWrite` counters (#288):** `propertiesSet` now counts the properties given in the pattern of `CREATE` and `MERGE` (as in
  Neo4j), and `REMOVE n.k` and `SET n.k = null` count only a key that existed.
- **Query answers (#518):** in the `WHERE` of `shortestPath` or `allShortestPaths`, `all(...)` and `none(...)` over
  `relationships(p)`, `nodes(p)` or the relationship variable are applied during the search (the answer can be longer than the
  shortest path of all, and a row is no longer lost when the first tie fails); other path predicates keep the first shortest path
  that passes.
- **Rust types:** `arqlet_model::GraphRead` and the functions of `arqlet-query-model` and `arqlet-query-json` take
  `&impl GraphRead`: source-compatible for callers passing `&Graph`, not for code that coerces them to a `fn(&Graph, ..)` pointer
  or names them with a turbofish. `PartialScope` has the optional `budget`, `evictions`, `expansions` and `autoPage`
  (`@arqlet/contracts` regenerated).
- **New options and fields, all provisional and omitted at their defaults:** the scope operations (`openScope`, `expandScope`,
  `evictScope`, `refreshScope`) and their fields, `demand.onTooLarge: "page"`, `maxBytes` and `sessionLimit`, `writes: 'inPlace'`
  for a session, `leafShape`, `nodeRows`, `colorBy`, `naming` and `containment` of the overview. Requests, descriptors and
  snapshots without them are byte-identical to 0.15.


- **Playground overview: lenses that change the picture, a leaf shape control and a colour-by control (#530, #532, #296, provisional).** On `code-10000` the old Communities and By kind lenses had the default's five roots, so switching looked like nothing; the selector now offers the containment split at 20, communities across the containers, one group per top-level container and one per kind. New controls for `leafShape` and `colorBy` (legend, purity in the tooltip), drawn by `@arqlet/viewer`.
- **Overview: level 3 of the drill-down, rows and declared ports (#532, ADR 0034 section 14 second step, provisional, opt-in).** Request value `leafShape: "ports"` and request key `nodeRows` (`{nodeId: [{id, label?, width, height}]}`, the rows of ADR 0011; refused without `"ports"`): a leaf with rows is a box as large as its rows need (the layered engine's rule), its radius the half diagonal of that box; the answer gains `ports` (`ids`, `node`, `side`, `x`, `y`, `edgeSource`, `edgeTarget`) with the graph's declared ports on the box sides (a row port at the middle of its row) and the port each edge between two shown leaves attaches to (-1 for none; edges that differ in their ports stay apart, an edge with a lifted end has no port). The layered engine's port assignment is not called (it needs the whole graph and a layout), so ports it would assign, the spreading of row ports on one row, routes and bends are not drawn. Answers are whole (`positionsOnly` is not honoured at level 3). Requests without `"ports"` answer byte for byte as before. `@arqlet/contracts` types regenerated (`OverviewPorts`, `OverviewLeafShape`, `nodeRows`). Tests `overview_ports::`, three lines in `tools/platform-parity.mjs`. No timing claim.
- **Overview: leaves as boxes without ports, the first level of drill-down between clusters and the full view (#532, ADR 0034 section 14, provisional, opt-in).** Request key `leafShape: "box"` (default `"disc"`, omitted) with the options `boxWidth` and `boxHeight` (40 by 24): leaves are drawn as boxes, the answer adds `boxWidth` and `boxHeight` (indexed as `ids`, 0 for a container), a leaf's `r` is the half diagonal of its box, parallel edges of one direction are merged into one edge with the count in `edgeWeight` (`edgeData` is implied unless the request sets it), directions, cycles and self-loops stay. Refused with `edgeIds` and `nodeRadius`. Works with `nodeBudget`/`expand`, `start.carry` and lens views. Requests without the key answer byte for byte as before. `@arqlet/contracts` types are regenerated (`OverviewLeafShape`, `boxWidth`/`boxHeight`). Tests `overview_boxes::`, parity lines in `tools/platform-parity.mjs`. Not built: `levels`, ports and rows, rules (design only); no timing claim.
- **Overview: `colorBy` and purity per cluster (#296, ADR 0034 section 17, provisional, opt-in, no change of existing answers).** `options.colorBy` (`"kind"`, `"depth:<k>"`, `"dimension:<id>"`) adds `colors: {source, values, color}` (one index per node into a table in byte order, -1 for none; a cluster has the most common value of its members) and `purity: {source, share}` (the share of that value among each cluster's members; with `options.purity: true` also answered, without `colors`, under `naming: "parent"` or `"property:<key>"`; a request with only `naming` has no `purity`, as before). Labels only: no colours in the engine, clusters and places are unchanged, and the option is part of the result cache's key but not of the hierarchy key. Computed on the whole hierarchy, so a `nodeBudget` answer holds the entries of the uncut one (its `values` only the values its shown nodes use); a request with `colorBy` is not answered with positions only. Types `OverviewColors`, `OverviewPurity` in `@arqlet/contracts`. Tests `overview_colors::`, parity lines "overview coloured by ...". Left out: hulls or outlines, a host label function, the playground switch, payload properties, typed columns. Without the option, answers are byte-identical.
- **Queries on a scope session: the first page when the demand is too large (#582, ADR 0044 addendum "the first page", provisional, opt-in, no change of existing answers).** `demand: {structure: true, maxDemand: k, onTooLarge: "page"}`: a round whose demand names more than `k` ids no longer answers `demandTooLarge` (still the default, byte-identical, also with `"refuse"`): it demands the first `k` ids in id order and carries the others as `demand.leftOut {n, ids, storeRevision}` (the host sends it back); their open ends are read and not demanded. The page ends when nothing else is demanded and its answer is the run on what is loaded, with `completeness: {complete: false, reason: "demandSize", rows: "subset" | "unknown", page: {n, limit, left, leftIds, next}}` (`subset` for a monotone plan, `unknown` for an aggregation, `OPTIONAL MATCH`, `LIMIT`, `SKIP`, `shortestPath` or `EXISTS`; a page is never a prefix of the full answer, also not with `ORDER BY`). `demand.after: next` fetches the next page (a larger part: the rows contain the page before's; the last one is `complete: true` and equals the full graph's rows); a `leftOut` or `after` of another store revision is `stale`. In page mode `maxDemand` defaults to 1,000; the left-out set is bounded (`maxLeftOut`, default 10,000 ids and 1 MiB, else `leftOutTooLarge`); tokens must carry `storeRevision`, a query hash `q` and a page number from 1 to 1,000,000; a page that reads a property outside the session is `rows: "unknown"` with `reasons`; a left-out id the plan names or nobody vouches for keeps the answer incomplete. Types in `@arqlet/engine-client`, a line in `tools/platform-parity.mjs`, driver case `var-length 1..3 first page` in `scopes_memory`. Tests `scope_query_page::`.
- **Partial graphs, step 6d: an automatic first page at hubs, on by default (ADR 0043 addendum "Step 6d", provisional). Upgrade note: a scope session now pages a hub over 500 new members.** An `expandScope` of a hub that would bring more than 500 new members (`at`, `hops: 1`, no `limit`, `after` or `maxNew`) now answers the first page of 250 with `page.next`: the host must follow it (`limit: page.limit`, `after: page.next`, `storeRevision: page.storeRevision`) or open the session with `autoPage: false` for the unpaged answers of before. Snapshots of earlier versions have no `partial.autoPage` and so have the default; `autoPage: false` is written explicitly and stays after export and `load`, the default is not written. `openScope` with `open: true` takes `autoPage: {above, page}` (`true` or no key: above 500, page 250; `false`/`null`: off; echoed in the answer when stored). The option was first built opt-in and the owner made it the default on 2026-12-12; `scope_page::` and `scope_lazy::` open with `autoPage: false`. An `expandScope` with `at` and `hops: 1` and none of `limit`, `after`, `maxNew` that would bring more than `above` new members answers as the explicit request with `limit: page` (same bytes, same `page` field and continuation; completeness stays exact); up to `above`, and with any explicit page field, the unpaged code path runs as before; `page` over `above` is refused, and a loaded option is read through the parser (never inert). Measured (`benchmarks/results/hub-auto-page-20261212.md`, scopes_memory `expand`, hub of degree 2,600, n=5, load 15 to 33, shared machine): the unpaged expansion 871 to 1,269 ms p50 (10.8 G instructions); with the option, the first page (250 of 2,581 members) 109 to 130 ms (1.17 G), met in these runs; with `layout: "defer"` 409 to 452 ms against 101 to 105 ms. Cost of the option: unchanged within 0.5 % in instructions for opted-in sessions, unchanged code for the others; the remaining pages and other thresholds were not measured. The `@arqlet/engine-client` types and `openScope` take `autoPage` (two lines in `session.d.ts`). Tests `scope_autopage::`, parity line "auto page at a hub".

- **Query: follow-ups of the edge-seek review (#546, provisional, no change of output).** Steps first: the seek takes 3,004 (`= 7`) and 2,845 (`> 998`) steps
  at 1M edges where the scan takes 2,501,001 and 2,500,948 (`benchmarks/results/edge-seek-20261212.md`, revision `aed9004b`, loaded Apple M3; the wall times
  there, 1.3 and 0.8 ms against 812 and 742 ms, are noisy). The instruction counts of the first file differed between `>` (89 M) and `=` (338 M) by what is
  indistinguishable from measurement noise (the setup process varies by 2.4 G; this method cannot resolve it); the per-run instructions of the seek at 1M are not claimed. The candidates of the seek are named and sorted once per
  call, before the loop over the input rows (by construction in the code; no test counts the sorts), and an `OPTIONAL MATCH` never takes the seek (nothing is sorted
  per row there); tests pin the row order for many input rows and that `OPTIONAL` takes no seek and gives the scan's rows. `GraphStore::edges_of` documents its ascending edge-id order (the seek's row order depends on it; `ModelStore` guarantees it, tested).
  `QueryCache::verify` (`verify_query_index`) now also compares the kept property indexes of edge keys with a fresh build, with a test on a corrupted entry.
  Three doc comments were moved back to their items. The `shortestPath` limit stays labelled provisional in the ADR, the support matrix and the specification:
  when every shortest path fails a predicate that cannot be checked per element there is no row; the issue report says Neo4j may fall back to a longer path (not verified here, not implemented).
- **Lens views: an acceptance test for what stays after close (#554, test only, no change of output).** `crates/runtime/tests/lens_close_heap.rs` (own binary, counting allocator) opens a source with three lenses, lays out and closes the views three times through `SharedViewStore`: the live heap after the close is the source alone within 2 % (1.4 KB over 3.3 MB; 6.3 MB with the release of PR #561 disabled, where the test fails), and 0 after `closeSource`. After the close the live heap returns to the source alone within 1.4 KB (bound 2 %, and 4 KB between rounds). RSS stays an allocator matter: on this macOS machine `trimMemory()` returned nothing in 3 of 3 runs in this measurement, by RSS and by `phys_footprint` (from `task_info`, the figure Activity Monitor and jetsam use: 158, 203 and 205 MB at the end with the heap at 0, unchanged by the trim; measured at a load average of 45 to 66, so indicative; the 187 MB of the earlier entry came from other runs, with the node driver). `benchmarks/results/lens-view-close-20261212.md`.
- **Overview: the containment lens is the default (#530, ADR 0034 section 13, provisional; no change of any answer measured).** A request or lens without `options.containment` is read as `{split: 120}`: the containment first, a container with more than 120 children divided into communities, a graph without containment divided as `communities` says; `containment: false` is the communities mode, `true` divides nothing. Measured on layerweave-code, an Intentweave export of this repository, the synthetic code graphs (10,000 and 50,000 nodes) and the examples (`benchmarks/results/lens-default-20261212.md`): the answer is byte for byte the old default's, every source container keeps its id and label. The playground's overview page gets a Grouping selector (containment, communities by Leiden with `hubs-excluded` names, by kind; `apps/playground/grouping.js`, `overview-grouping.test.mjs`). The 15 default layout fingerprints do not use the overview and are unchanged. **Upgrade:** no answer changes. The hierarchy key of a default request now holds `containment` and `split`, so a lens set's `derived` data written by engine 0.15.0 for a default lens is a miss once and is rebuilt (never applied wrongly); the client's own cluster key tells an absent `containment` from `false` (`@arqlet/engine-client`). Set `containment: false` to keep the communities reading of `communities` as the only knob.
- **engine-client: `openScope` passes `budget` through, a typed `evictScope`, and scope answers keep `budget`, `scopeSize`, `evicted` and `absent` (#618, provisional).** `session.openScope(scope, {budget})` and `openScopeWith` send the budget; `session.evictScope({keep | drop, layout?, scene?}, {storeRevision?})` is typed (`EvictScopeRequest`, `ScopeBudget` in `session.d.ts`); `SCOPE_FIELDS` no longer drops the four fields from successful answers (an eviction answer without `scopeKey` is recognised by `evicted`), and `evictScope` is treated like the other scope operations by recovery. Tests: `packages/engine-client/scope.test.mjs`.
- **e2e-store: refresh by diff scenarios (#607).** The harness adds store writes for rows (add, remove, relabel) and a moved edge, and scenarios for `refreshScope` against the independent oracle: rows added, removed and changed with an edge moved, a stale scope, `blockMismatch`, `layout: "defer"` (the drawing stays pending until the first read) and a refresh that touches no member. It uses the typed `budget` and `evictScope` of #618.
- **Partial graphs: `refreshScope`, a scope session brought to a newer store revision by diff (#585, ADR 0043 addendum "refreshScope as built", provisional).** `{op: "refreshScope", storeRevision, blocks?, round?, maxDemand?, layout?, options?}` on a scope session demands the blocks of the declared scope again at the new revision, compares the scope they give with what the session holds and applies the difference as one change through the patch path (or, with `layout: "fresh"`, the import of the new members, so that the scene equals a scope opened fresh). Stubs, boundary and completeness are recomputed, the expansions and evictions are forgotten, the change log is cleared. A stale or torn block, a removed anchor, a budget that no longer fits or a demand over `maxDemand` is refused and changes nothing; the same revision is nothing to do. `session.refreshScope` and `refreshScopeWith` in the engine client (typed in `session.d.ts`). Acceptance first: `crates/runtime/tests/scope_refresh.rs`, the line "scope refresh" of `tools/platform-parity.mjs`. `refreshScope` applies the view limit and the node budget of `openScope` (`viewLimit`, `budget` before the next demand) and takes `layout: "defer"` (a pending layout stays pending); `released` is in every answer where members went. Default answers without a scope are unchanged.
- **A deferred import holds the whole graph once until its first layout (#583 lever 2, no change of output, provisional).** A bounded import with `layout: "defer"` kept its whole graph twice until the first view: chunked in the placeholder snapshot and flat in the prepared import its pending layout needs (not counted by `memory`). The prepared import now lets go of the flat copy (`PreparedImport::release_whole`) and the first layout takes the graph back from the placeholder (`restore_whole`); `memory` names a pending import's held graph (`parts.pendingImport`, absent once laid out). Measured (`scopes_memory memory session-l1000-deferred`, 176k nodes and 386k edges, interleaved, release): live heap before the first view 350.5 to 176.7 MiB (654 to 330 B per node or edge), after the first view and after patches and reads unchanged; first view within noise (`benchmarks/results/session-memory-lever2-20261212.md`). Limit: an import with `detailSecondGate: simplify` on the tier `auto` keeps its flat copy (the retry record holds the same graph), so it gains nothing. Tests `a_pending_first_layout_does_not_hold_the_whole_graph_twice` and four more (a graph with ports, buses, memberships and an open edge, a patch before the first layout, a failed first layout and its retry, the chunks' round trip); new driver variant `session-l1000-deferred`.
- **Id interning, stage 2 step 1: the column read API, and the compact form measured on real ids (#605, ADR 0048, provisional; additive, no reader moves, no change of output).** `GraphRead` gains `parent_of(at) -> Option<u32>`, `ends(at) -> (u32, Option<u32>)`, `with_node_id` and `with_edge_id` (a closure lent the id), with default implementations derived from `node` and `edge` (a scan, O(nodes) per reference), so no implementer breaks; `&T`, `Arc`, `Box`, `GraphRef` and `Whole` forward them. A reference is a position (the first node of that id) or has the top bit set (`FOREIGN_REF`, `is_foreign_ref`) when it names no node; positions are below `MAX_IDS` and a position past it panics instead of wrapping. `CompactGraph` has the same methods inherently, answered from its columns. The new default methods of a public trait could clash with a same-named method of another trait in downstream code that implements or calls both. Tests compare them with the answers implied by the `Node` and `Edge` fields on unresolved ends, dangling parents, self-loops, parallel edges and duplicate ids. Measured on an export of this repository (8,170 elements, fewer than the 10,000 intended; export not committed): 227.4 B per element as parsed, 175.0 B trimmed, 47.6 B compact (-72.8 % against trimmed, against -90.5 % on the synthetic graph: symbol and edge ids are hashes), `benchmarks/results/interning-real-ids-20261212.md`. `scopes_memory memory compact` reads `GRAPH_FILE` when set.
- **WASM: a reserve after every memory grow makes large requests 3 to 11 times cheaper in instructions (the larger, the more) (#615, no change of output).** dlmalloc on `wasm32` grew the linear memory in steps of about 110 KiB, and each `memory.grow` cost more the larger the memory was and started V8 garbage collections: 89 % of a 450k-node `load` with properties (profile PR #620). After an allocation that grew the memory, the allocator wrapper `Counting` (`crates/wasm/src/lib.rs`, `wasm32` only) now allocates and frees at once a reserve of `max(16 MiB, memory / 8)` through `System`, clamped so the memory never goes above 3 GiB (above that nothing changes, so a 700 MiB request at 3.1 GiB still succeeds; `tools/wasm-grow-ceiling.mjs`, opt-in). `heapPeakBytes` and the live heap are unchanged; `linearMemoryBytes` is higher by up to the reserve. Answers are byte-identical (SHA-256 at 50k to 200k, and 450k for `load`). Measured (`benchmarks/results/wasm-grow-20261212.md`, Apple M3, instructions retired): WASM `load` with properties 193 G -> 31 G at 200k (2.4 times native, was 15 times in this run) and 764 G -> 69 G at 450k (39 s -> 4 s on a loaded machine). The driver `benchmarks/warm-start.mjs` takes `WARM_START_WASM` and prints `answerSha256`.
- **Node addon: `Buffer` entry points for requests and answers above V8's string limit (#614, ADR 0030 addendum, provisional).** Every napi entry point took and returned a JavaScript string, so a `load` of a snapshot with its content, an `export` answer or an `import` request above 2^29 - 24 characters (about 512 MiB) could not pass. New: `NativeEngine.runBytes` and `sessionRunBytes` (the request as UTF-8 bytes in a `Buffer`, read in place in the pool's thread; the answer as a `Buffer` that holds the engine's own bytes), and in `@arqlet/node` `run.bytes(request)` and `session.bytes(request, {signal?})` (`Buffer | Uint8Array` in, `Buffer` out; same bytes as `text`). A string call whose answer is above the limit now answers `{ok: false, error: "tooLargeForString", length, limit, hint}` instead of failing inside napi (the call has run: a read changed nothing), and `run`/`session.run` of a request whose `JSON.stringify` is too long throw an error that names the bytes calls. The string API is otherwise unchanged. Tests: `packages/node/bytes.test.mjs`, `bytes-limit.test.mjs` (limit lowered by `ARQLET_STRING_LIMIT`), and the opt-in `bytes-big.test.mjs` (`ARQLET_BIG_NODE_TESTS=1`: import, export and load above 512 MiB, the import answer equal to the native binary's). Not covered: sources and views, columns, the WASM engine (its limit is linear memory).
- **Partial graphs, step 6c: the patch path of an eviction (#599, ADR 0043 addendum "Step 6c as built", provisional; no change of output).** Profile of `evictScope` of 9,482 members after 6a: the removal (staging 2 %) and the answer's lists (under 1 %) are cheap; about half of the time was the layout of the 18 members that stay, which copied the whole previous drawing (`compute_counted_buses` cloned the snapshot to expand bus lines, a no-op without buses given as taps) and built the port demand of every node of it. The snapshot is now borrowed and the demand is made for the nodes of the graph only. Instructions retired on a shared machine (`benchmarks/results/evict-patch-path-20261212.md`): 9,482 members 2,445 and 2,333 to 1,206 and 1,189 Minstr (-50 %), 2,991 members 593 to 347 (-41 %); p50 228 to 129 ms and p95 417 to 195 ms at the quietest loads, not demonstrated on an idle machine. Answers and default layouts are unchanged (tests, fingerprints).
- **Queries that demand their missing frontier on a scope session: stage 8a of ADR 0044 (#582, provisional, opt-in, no change of existing answers).** `GraphStore::open_end` (default false) marks a node whose adjacency is incomplete; the executor's adjacency records every node it read through one (`Frontier`, `execute_frontier`), so an expansion, a variable-length walk, `shortestPath` or `EXISTS` that reaches a stub is seen on every read, not only the first. A `query` on a scope session (or a stateless `snapshot` with `partial`) with `demand: {structure: true}` answers `{ok: false, error: "demand", demand: {blocks, round}, demandSize, steps}` naming the stubs it read (and the ids the plan names that the session lacks); the host loads the adjacency blocks (the step 1 contract, certified against the session) and repeats with all of them. The blocks make a graph for that request only: the session, its revision and its change log are untouched. Once no open end is read the rows equal the full graph's (tested on cycles, self-loops, parallel edges, containers and unresolved edges, for any block order, padding and round split), with `completeness`; a scan that no id anchors is flagged `subset`. `ModelStore::with_open_ends`, `arqlet_query_json::run_partial`, types in `@arqlet/engine-client`. Not built yet (8b to 8f): `LIMIT` early stop, round and overlay budgets, `allowPartial`, `shortestPath` exactness, taint, `queryWith`, the reach hint. No performance claim. Without `demand`, answers are byte-identical.
- **Partial graphs: open a scope without layout, and refuse over the view limit before resolving (#598, ADR 0043 addendum "Open without layout, and the early refusal", provisional).** `openScope` with `open: true` already took `layout: "defer"` and `scene: false` (and the session mode `onDemand`); `expandScope` and `evictScope` now take `layout: "defer"` (the patch path with the layout left; the answer has no scene and says `layoutPending`), and the first request that needs a drawing lays it out (the same scene as a default open, and as one default expansion; several deferred steps lay out once on the union: the same members and node geometry as the larger scope, not the bytes of default steps). Defaults are unchanged, with one change of answer: `openScope` over 10,000 members answers the structured `viewLimit` instead of the plain string `"View limit must be between 1 and 10000"`, and `expandScope` is now refused with `viewLimit` when the scope would pass 10,000 members (it was not bounded before; a view over the limit is not allowed). The member count is checked as it becomes known: a scope over the view limit (10,000) or over the `nodes` of its budget is refused with `{error: "viewLimit", wanted, atLeast, limit}` (or `budget`, the keys of step 6 with `bytes: null`; `wanted` is the member count reached, `atLeast` says it is a lower bound, as in `expansionTooLarge`) before the demand for the next level, with the session unchanged (a 12,000-member subtree: 14 rounds, 1.5 s instead of 21 rounds, 5 to 6 s; the hub at 2 hops: 0.18 s instead of 4.6 s). Measured in `benchmarks/results/scopes-lazy-open-20261212.md`: the open of 3,000 members takes 1.0 s (0.2 s pre-sent) instead of 13 s (within one run, at one load: the default open of that run) and the layout moves to the first view (9.7 s); nothing in the layout got faster. `session.d.ts` gains `ExpandScopeRequest.layout: 'defer'`, `scene` and the refusal's fields; the driver `scopes_memory` times the first view (`LAZY=1` for the expansion cases). Tests: `scope_lazy::`.
- **Warm start measured: `load` of a snapshot against `import` at 450,000 nodes (#591, ADR 0046 stage 0, measurement only).** New example `crates/runtime/examples/warm_start.rs` (seeded generator, native steps, parse breakdown, CRC-32C), `benchmarks/warm-start.mjs` (Node addon and WASM), `warm-start.sh`, results `benchmarks/results/warm-start-20261212.md`. Structure-only `load` 0.36 s native, 0.61 s Node, 2.64 s WASM against `import` 0.91, 1.15 and 3.55 s; with 800 B of properties per node `load` 2.4 s native and 111 s on WASM; snapshot plus content (715 MiB, above V8's 512 MiB string limit) cannot be sent through the Node addon's string API (the addon was not called). Gate verdicts: WASM provisionally triggered (parse share inferred from native), laid-out scope session inconclusive (the 26 % is a `Value` parse, about 19 % typed), native and Node not triggered. Loaded machine (unknown inflation of wall times); no engine change.
- **Partial graphs, step 6a and 6b: eviction and budgeted expansion cost, and paged expansion at hubs (#599, #584, ADR 0043 addenda "Step 6a as built" and "Step 6b as built", provisional).** Profile: an expansion that made room spent about 60 to 70 % in the bisection of the prefix, which derived the whole scope state (members, edges, stubs, boundary, `reparented`) again for each prefix. A budget in nodes now finds its prefix (`members - budget`) without a derivation, a budget in bytes bisects over one index built once, and the scope record's lists are copied once per change instead of about four times; answers are byte for byte those of step 6. Measured on a shared machine (`benchmarks/results/scope-budget-speed-20261212.md`): instructions of an expansion that evicts -71 % (3,000-member tree) and -69 % (9,500), `evictScope` of 2,991 members -40 %, of 9,482 members -23 % (the rest is the patch path); the 300 ms target at p95 is not demonstrated on an idle machine. `expandScope` takes `limit` (a page of the first hop by edge id, with `hops: 1`), `after` (the cursor `page.next`) and `maxNew` (a step that would bring more new members is refused as `expansionTooLarge` with `wanted`, `limit` and `boundaryCounts` by node, direction and type; `maxNew` caps only the first hop; nothing is applied); the answer carries `page {limit, after?, next, storeRevision, remaining, unloaded}`; a request with `after` must send `page.storeRevision` back as `storeRevision` (another is `stale`, none is `scope`, nothing changes). Pages join to the unpaged expansion in any block order and completeness stays exact; a request without the fields is answered as before. A page of 250 of a 2,600-edge hub took 209 ms (p50) against 1.34 s for the whole step; the refusal 29 ms. Tests `scope_page::` and the `scope_` tests; the driver `scopes_memory` has three hub rows for the pages.
- **Memory of a structure-only session: one copy of the whole graph, the scope record and the query index counted (#583, no change of output, provisional).** A bounded session held its whole graph twice: the chunked `SourceGraph` and the flat `Arc<Graph>` it was made from (`SourceGraph::from_arc` kept that graph as its flat form), 173.9 MiB each at 176,000 nodes and 385,605 edges. `from_arc` now only lends it: the source holds the structure once (the chunks) when the other holders have let go, and `flat()` takes the lent graph while it lives, else makes it (and then keeps it, as before). `restrict` (the view of a selection, in `lay_out_bounded` and in the refresh check) reads the chunks, so laying out the first view no longer makes the flat form; `memory` no longer makes it for its node count (`Snapshot::whole_node_count`). Measured (release, Apple M3, load about 19; `benchmarks/results/session-memory-levers-20261212.md`): the ordinary session of limit 1,000 holds 196.2 MiB after the import (370.1 MiB before: -47 %), 239.4 MiB after a `find` and a `neighbourhood` (413.3 MiB before: -42 %); the peak of the import (665.1 MiB) is unchanged. `memory` now names the kept query index (`parts.queryCache`, 29.9 MiB counted at that size; `heap_estimate` counted it already) and the record of a scope session (`parts.partialScope`, also in `heap_estimate`, so the session store weighs it): the 9,500-member scope session shows 16.2 MiB in `memory.total` before and 97.4 MiB after, against 92.4 MiB counted live. A session whose import is deferred (`layout: "defer"`) still holds the graph twice until its view is laid out (the pending import keeps the shared graph); that, the layout state and id interning are the open levers (`docs/architecture.md`, "Memory of a structure-only session"). Answers, snapshots and the default fingerprints are unchanged.
- **Partial graphs and structure memory: measurements only (#586, #583).** New example `crates/runtime/examples/scopes_memory.rs` (a seeded generator of a 176k-node, 386k-edge graph of 26 edge types with long hierarchical ids, and drivers for `openScope`, `expandScope`, `evictScope`, `export`/`load` and reads of a scope session, and for the memory of a structure-only session by component) and its results in `benchmarks/results/scopes-memory-20261211.md`. No change to engine behaviour, answers, snapshots or fingerprints; no accounting helper was added to the library.
- **Partial graphs, step 5b: the `labels` scope (#587, ADR 0043 addendum "Step 5b as built", provisional).** `openScope` and `expandScope` take `{kind: "labels", kinds, anchors?, hops?}`: every node of the kinds, or those of the kinds within `hops` edges of the anchors along paths of those kinds (a node of another kind is not crossed). Edges to other nodes are boundary entries with stubs, containment ancestors are `ancestor` stubs. New optional demand and block `on: "kind"` (`kinds`, `limit`, `after`; `kindCounts`, `byKind`, `more`), certified like edges and children: a count that differs from the list, a node of another kind or invented, a node of the kind that the list lacks and blocks that disagree are `blockMismatch` with nothing applied; large kinds are paged and their adjacency demanded `maxDemand` ids a round; old blocks stay valid and `referenceBlocks` for adjacency is byte-identical. `expandScope` on a labels scope grows by `at` with `hops` (as a neighbourhood), by `moreKinds`, or both, and equals opening the larger scope (scene byte for byte with `layout: "fresh"`); `depth`, `moreDepth` and `moreHops` are refused on a labels scope and `moreKinds` on the other kinds. Eviction and budgets (step 6) work on labels scopes, the declared scope pinned. `partial.expansions` may carry `moreKinds` (no new field of `PartialScope`); `load` checks it. No typed npm method, no playground control. Default answers, snapshots and fingerprints are unchanged.
- **Sessions: an opt-in byte cap that refuses with `tooLarge` (#590, ADR 0045 stage 1 in part, provisional).** A session takes `maxBytes` when it is opened (`openSession({maxBytes})` in `@arqlet/node`, `SharedSessionStore::open_with_cap`, `{"session": "open", "maxBytes": n}` for `layout-command --sessions` and `server.py`) or later by the request `sessionLimit` (`{maxBytes: n | null}`; also what `createSession(engine, {maxBytes})` sends, so WASM, workers and the backend take it). A growing request (`import`, `load`, `patch`, `change`, `diff`, `payload` (with its property loads), `queryWrite`, `expandScope`, and a batch's `write`, `commit` and `properties`) that would take the session over the cap, and make it larger than it was, answers `{ok: false, error: "tooLarge", bytes, cap, held}` and the session stays as it was (revision, content, change log, open batch; tested by comparing exports). The open batch counts toward the cap (#509 part 1; no separate size limit per batch: the cap is it). The measure is a portable model (`crate::cap`: the scope budget's 112/96 bytes per node and edge, plus index entries, boxes, routes, ports, buses and the content's cells and strings), the same on native and WASM (parity line "capped session"); it is not the heap and not RSS, and it leaves out the change log, kept snapshots, caches, the flat copy of a chunked graph and parse buffers. Refused before the bulk where the request says enough (an import or load once its graph is read and before layout; an additions-only patch or change; a batch write), otherwise built, measured and dropped: the request's text and value exist before anything can be measured, so nothing refuses before them. A capped session does not take the in-place path (it needs the old revision to put back). Not done: `try_reserve` on the bulk vectors (the import reads through serde, which grows its vectors by doubling; nothing of that was changed), the process-wide cap, capping `openScope`, `add`, `toggle`, `reveal`, `layout`, `refine`, `keep` and `overview` (they can take a session over its cap; a request that shrinks it is still answered), a heap-based cap. An allocation failure elsewhere still aborts native and traps on wasm32. Without a cap nothing changes: answers are byte for byte the same and the default fingerprints are unaffected (opt-in; the change log keeps its groups behind an `Arc`, which changes no output).
- **Partial graphs, step 6: a memory budget and eviction for scope sessions (#448, #573, ADR 0043 addendum "Step 6 as built", provisional).** `openScope` with `open: true` takes `budget: {nodes?, bytes?}` (carried in `partial.budget`, answered with `budget` and `scopeSize`; a declared scope over it is refused). An `expandScope` that would go over the budget evicts members back to stubs in the same change, farthest first (hops from the anchors or subtree root, the expansion's points and the request's `keep`; ties by id), never the declared scope, `keep`, the members the expansion brings or their containers; when the pinned part does not fit the request is refused (`error: "budget"`, with `pinned` and `wanted` sizes) and nothing is applied. The new operation `evictScope` (`{keep}` or `{drop}`; a session operation, stateless `dispatch` answers `session`) does it on the host's say. An evicted member is a stub again and its edges are counted as boundary at the members that stay: evicting then expanding again gives the state of never having evicted (scene byte for byte with `layout: "fresh"`), tested against an independent evaluator over every subset of a chain and a tree. Merged through the patch path in reverse (one revision, change log cleared, `structure_changed`, writes refused); `partial.evictions` records each eviction and `export`/`load` round-trip (`PartialScope` has the optional `budget` and `evictions`, contracts regenerated; damaged ones are refused by `load`). `bytes` is a portable model (native = WASM), not the heap. #573: `depth` and `moreDepth` are read as `u64` and capped at `MAX_DEPTH` (65,536) so wasm32 answers as native (a stored snapshot whose subtree scope has a larger `depth` no longer loads); a block's children are certified in one grouping pass; the O(depth^2) block volume is noted in the ADR; new tests for disagreeing children blocks, a child that is also `missing`, an unlisted cross-block child and a parent cycle in a subtree. Not built: least-recently-used order, a heap budget, a typed npm method, a playground control. Default answers, snapshots and fingerprints are unchanged (no scope, no budget: no new field).
- **Partial graphs, step 5a: the `subtree` scope (#448, ADR 0043 addendum "Step 5a as built", provisional).** `openScope` and `expandScope` take `{kind: "subtree", root, depth?}`: the root and its descendants (down to `depth` levels), the ancestor chain as stubs (`reasons: ["ancestor"]`), every edge leaving the subtree as a boundary entry with its far end as a stub, and, where `depth` cuts the tree, the children of members as stubs of the new reason `child`. The demand carries `children: true`; blocks answer with the new optional fields `childCounts` and `children` (children are certified like edges: a count that differs from the list, a child without that parent, a node whose parent lists it not, or children without a count are `blockMismatch`; old blocks stay valid and `referenceBlocks` without `children: true` is byte-identical). One level of containment per round. `expandScope` on a subtree grows by `at` (default the `child` stubs) with `depth` levels, or `moreDepth: k`; `hops`, `moreHops`, `direction` and `edgeTypes` are refused on a subtree scope and `depth`/`moreDepth` on a neighbourhood scope. The result equals opening the larger scope at once (scene byte for byte with `layout: "fresh"`). The area or named-part scope is not built (it is a property selection, step 5b). No change to `PartialScope` (contracts unchanged); no typed npm method, no playground control. Default answers, snapshots and fingerprints are unchanged.
- **Query: `x IN $list` is a set lookup, and `startNode(e)` / `endNode(e)` (#575, #576, provisional).** `MATCH (n) WHERE id(n) IN $ids` cloned the list parameter and scanned it for every candidate row, which is quadratic in the ids (10,000 ids over 176,000 nodes: 2,032 ms). A constant list (a parameter, or a literal of 16 items or more) is now turned into a set once per run (strings, booleans and the numbers `equals` compares exactly; anything else falls back to the scan), with the three-valued logic and `1 = 1.0` unchanged: 2.9 ms for the same query, the `UNWIND $ids AS i MATCH (n {id: i})` spelling 2.7 ms (Apple M3, `--profile fast`, minimum of 5 runs, loaded machine; driver `crates/query-model/tests/in_list.rs`, `--ignored`). Rows, order and the steps counted are unchanged (30,001 steps both before and after). `startNode(r)` and `endNode(r)` give the stored source and target of a relationship (whatever the direction the pattern is written in; null for null; a runtime error for a non-relationship), through `GraphStore::edge_ends` (a store without it answers `unsupported`; `Watching` forwards it), in the guard, the lowering, the executor and `EXPLAIN`; the oracle has seven new cases (reversed pattern, self-loop, parallel edges, undirected, null, the edges of a variable-length step), `MIN_PASSING` 354 to 361. Documented in `packages/query/README.md`: the supported id-list spellings, the ids-only pattern for hydrating rows in the host, and batch sizes for `details` and the demand protocol (`maxDemandIds` 256, `maxDemand` 100 000).
- **Overview: threads now shorten the arrangement of the lowest containers (#565, no change of output).** The containers of a level were already arranged in parallel (`parallel_map`), and are independent: each reads only its own members, their radii, its links and the shared start, writes only its own arrangement, and uses no seed or cache. But `threads: 4` did not help because the many-body force allocated a stack `Vec` per point and tick (`QuadTree::force`, crates/layout/src/organic.rs), so the threads waited on the allocator (40k nodes, 4 threads: 11.1 s of CPU for 3.1 s of wall, against 2.7 s of CPU at one thread). `QuadTree::force_with` keeps the stack across the points of a tick: the same arithmetic, so the same answers, and 38 % fewer instructions at one thread (40k: 50.5 to 31.0 billion, 180k: 227 to 140, 1M: 1,262 to 777). Measured on an Apple M3 under load, `--profile fast`, interleaved before and after (`benchmarks/results/overview-parallel-565-20261211.md`): whole overview of 40k nodes 2,440 ms to 1,493 ms at 1 thread and 3,070 ms to 828 ms at 4 threads; 180k nodes at 4 threads 23.1 s to 4.6 s; 1M nodes at 1 thread 60.7 s to 36.7 s, with no gain from 4 threads at 1M (one loaded run, not explained). New test `overview_parallel` (threads 1, 2, 4 and 8 give the same text, with and without budgets), default refinement fingerprints 15 of 15 identical, platform parity 89 of 89 identical.
- **Partial graphs, step 4: `expandScope`, the expansion of a scope session (#448, ADR 0043 addendum, provisional).** A scope session grows its scope: `moreHops: k` (k more hops from the declared anchors) or `at` with `hops`, `direction`, `edgeTypes` (default the frontier of stubs). The demand protocol of `openScope` asks only for the adjacency of nodes that are not members yet; blocks of another store revision (or a request for one) are refused as `stale`, blocks that contradict what the session holds as `blockMismatch`, and the session stays unchanged. The new members join through the patch path (the drawing keeps its state; `layout: "fresh"` re-imports the sorted union instead and then equals the larger scope opened at once, scene included). Boundary entries whose far end joined become ordinary edges; `stubs`, `boundary`, `boundaryCounts`, `reparented` and `completeness` are recomputed and the open ends follow. The declared `scope` and `scopeKey` do not move; `partial.expansions` (new optional field of `PartialScope`, contracts regenerated, omitted when empty) records the steps and `export`/`load` carry them. Graph writes stay refused on a scope session (they belong to the store adapter, step 7). The stateless `expandScope` answers `error: "session"`. The change log is cleared, so `changesSince` of a replica answers `resync` (patch path and `layout: "fresh"`); `layout: "fresh"` also resets content and its loaded marks, kept snapshots and the view options other than the request's (ADR 0043 "Step 4 as built"), the patch path keeps them and marks the new members as not loaded; no typed npm method, no playground control. Default answers, snapshots and fingerprints are unchanged.
- **Partial graphs, step 3: open ends in the scene of a scope session (#447, ADR 0043 addendum, provisional).** With `appearance.openEnds: true` (default false, omitted), the scene of a session on a scope carries `openEnds[]`: one short dashed segment per member (or collapsed container), direction and kind of end (`stub`, `unresolved`, `noTarget`) with its `count`, `kinds`, `farEnds`/`farEndCount`, `points` in the edge's logical direction and the box of the count label. The ends are placed after the layout on the finished scene, so no box, route, port or label of the members moves (the drawing equals that of the induced subgraph, plus `openEnds`, the grown `bounds` and, only where nothing is free, an `open-end-through-node` conflict). The SVG viewer draws them; the WebGL and React Flow renderers do not yet, and stub nodes are not drawn as nodes. New types `SceneOpenEnd`, `OpenEndKind`, `OpenEndDirection` (contracts regenerated). Default scenes, snapshots and fingerprints are unchanged.
- **Partial graphs, step 2: a session on a scope (#448, ADR 0043 addendum, provisional).** `openScope` with `open: true` in a session answers the demand like the stateless operation and, once the scope resolves, imports the members through the ordinary import path and keeps the scope, its key, the store revision, the stubs, the boundary and `reparented` beside the snapshot (the answer adds `scope`, `scopeKey`, `storeRevision`, `completeness`, `stubs`, `boundary`, `boundaryCounts`, `reparented`, `rounds`). `neighbourhood`, `details`, `find`, `trace` and `query` of such a session add `completeness: {complete, storeRevision, reason?, openEnds?, boundaryNodes?, boundary?}`: exact for `neighbourhood` and `details` (a cut edge at a member the result expanded from; `details` lists cut edges as boundary entries, never as edges), `reason: "scope"` for `find`, `trace` and `query`. `export` writes the scope as `snapshot.partial` and `load` restores it. A request with another `storeRevision` is refused (`stale`), and graph edits (`patch`, `change`, `diff`, `payload`, `queryWrite`, `batch`, `add`, `release` of `content`) are refused on a scope session, on both the value path and the text path of `run` (`payload`, `diff` with a graph). `load` refuses a malformed `partial` before it changes the session, on both paths (a `scopeKey` that is not a string, a null or missing `storeRevision`, `stubs` or `boundary` that are not arrays, a stub that names a graph node, a boundary member that is not in the graph). Limit: `schemaVersion` stays 1, so a reader of 0.15.0 or earlier ignores `partial` and answers a scoped snapshot's reads as if complete (its edits refuse an engine of another version); a host must check `snapshot.partial` before handing one to an older reader. Without a scope nothing changes: no field in answers or snapshots, default fingerprints identical. Layout simply lays out the members (open ends are step 3).
- **Partial graphs, step 1: `openScope` and `referenceBlocks` (#448, #446, ADR 0043 section 4, provisional).** `openScope` resolves a neighbourhood scope (`{kind: "neighbourhood", anchors, hops, direction?, edgeTypes?}`) from adjacency blocks the host loads: without them it answers `{ok: false, error: "demand", demand: {blocks: [{on: "adjacency", ids, direction: "both"}], round}}` (one round per depth, hops + 1), the host loads (`loadBlocks` of the storage adapter) and repeats the request with all blocks and `round`. Blocks of another revision are refused as `stale`, incomplete or inconsistent ones as `blockMismatch` (counts, parent chain, an edge missing from the adjacency of an end); nothing is applied. The answer carries the members as a graph (`reparented` lists members whose parent is outside), the `stubs` (identity of outside ends and ancestors, adjacency `notLoaded`), every `boundary` edge once with the member's side, its direction and its end (`stub`, `unresolved`, `noTarget`), `boundaryCounts` and a `completeness` record. The core does no I/O and keeps nothing between rounds; the answer is the same for any block order, chunking or padding. `referenceBlocks` is the in-memory reference adapter (a graph in, blocks out). No session, snapshot or layout change; default answers and fingerprints are unchanged. Not yet: a session on a scope, scoped snapshots, expansion, scope by query or filter, eviction, open ends in layout and scene. No performance claim.

- **Overview: a hint that a node budget would help (#555, provisional).** An overview answer to a request without `nodeBudget` that holds 20,000 nodes or more (`OVERVIEW_HINT_NODES`) now carries `hint: {nodes, suggestedNodeBudget: 2000}` (`Overview::hint`, generated type `OverviewHint`). Nothing else of the answer changes and no default changes (option (b) of the issue): a client that does not know the option still waits the whole layout (180k nodes, lens, 38.6 s at load 19 on an M3; `benchmarks/results/overview-555-20261211.md`), but can now see that `nodeBudget` / `overviewProgressively` give the first picture after 1.4 s (the 180k lens source at load 26). Smaller answers, answers to requests with a budget, continuations (`refines` or `start.carry`, such as the last step of `overviewProgressively`) and `positionsOnly` answers carry no hint. The cause of the time, profiled at 200k nodes (#490), is the force arrangement of the lowest containers (linear in the nodes, about nine tenths of the time); it is not made faster here.
- **Lens views: closing the last one releases what the source derived for it (#554, provisional).** After three lens views on a 40k-node source closed, the engine kept 66.1 MB live (the source alone: 32.8 MB): the hierarchy index and the layout-phase results of #513, held by the source for reuse, stayed with no view to use them. `close_view` now drops them when the last lens view of a source closes (the source's estimate in `sourcesAndViews` falls with it); the next lens view derives them again, so its first overview is cold. Answers are unchanged (test `closing_the_last_lens_view_drops_what_the_source_derived`). What is not fixed, and cannot be in the engine: the process's RSS. With the live heap at 0 after `closeSource`, macOS RSS stayed at 187 MB and `trimMemory()` (`malloc_zone_pressure_relief`) changed nothing in this measurement; the physical footprint varied between 31 and 141 MB over repeated rounds with the same heap. The system allocator keeps freed pages (marked reusable) until the system needs them, so RSS is not a measure of what the engine holds; read `heapBytes`. `benchmarks/lens-memory.mjs` also prints the JS heap and VmRSS. On Linux glibc, RSS does not fall on close either, but `trimMemory()` (`malloc_trim`) returns it: from about 190–200 MB to 15–27 MB after `closeSource` (`benchmarks/results/rss-554-linux-20261211.md`). Measurement: `benchmarks/results/rss-554-20261211.md`.
- **In-place writes as an opt-in per session (#551 follow-up, ADR 0041 addendum 12, provisional).** `SharedSessionStore::open_with(Writes::InPlace)`, `openSession({writes: 'inPlace'})` on the native engine and `createSession(engine, {writes: 'inPlace'})` give a session whose writes take the published revision out when nobody else holds it (`strong_count` check) and edit it in place, which restores the 0.14.1 cost of `patch`/`change` with `layout: 'now'` (about 1.75 times on 180k nodes in 0.15.0 after the #551 fix); a reader that arrives during such a write waits until it publishes. For sessions that nobody reads while they are written. The option belongs to the one session (never to the store); when a reader holds the revision the write copies, as in the default; a write that fails after the take-out (tested: a refusal after the edit, validation errors, a cancelled `queryWrite`) restores the revision unchanged, and a panic closes the session as in the default; answers are byte-identical to the default's. The write hint (`peek_op_early`, the first `op`) is best effort: a misclassified request costs a needless take-out or a copy, never a wrong answer. WASM and worker sessions accept the option and ignore it. The default is unchanged (readers never wait). Measurements: `benchmarks/results/inplace-optin-20261211.md`.
- **Resident session: community labels in one pass, and the replaced revision is freed off the request (#551, the rest; no change of output).** `community_cluster_labels` walked every node up its whole containment chain; it now merges each node into its parent once (`below_and_best`: the same labels, tested against the old walk on random forests), which also serves the import. A write that replaces a revision of 8 MiB or more that no reader holds hands it to a thread (`arqlet-release`, native builds only, at most two in flight process-wide; beyond that it is freed on the request as before) instead of freeing it on the request; `heapBytes` and `trimMemory()` right after such a write may still count it. `patch`/`change` with `layout: "now"` on a `copy` session, 180k nodes: 1 134 to 1 084 Minstr in the process (0.14.1: 656; `inPlace`: 630, about the 0.14.1 level) and about 14 % less CPU on the request thread (78 to 67 ms, loaded machine). What stays is the copy of the node list (about 10 % of the request), the price of readers never waiting (ADR 0041 decision 5); `writes: "inPlace"` is the opt-in without it. Default fingerprints 15 of 15 identical. Measurements and profile: `benchmarks/results/regress-551-20261211.md` (addendum).
- **Regression of 0.15.0 on a resident session (#551).** `SharedSessionStore::run` read a request's whole graph to the end to classify it (`import` +20 %, `diff` +28 % instructions); it now stops at `op` (`protocol::peek_op_early`). A `patch` without new edges no longer copies the whole edge list of a revision another holder keeps (`patch::incremental::apply`; `patch` and `change` with `layout: "now"` 2.6 to 1.75 times the 0.14.1 cost, `defer` below it). The rest is the copy on write of ADR 0041 decision 5. Output byte-identical. Measurements: `benchmarks/results/regress-551-20261211.md`.
- **Query: `overBudget: "answer"` past the budget costs about a run with enough budget (#552).** A whole expansion whose rest (projection, `DISTINCT`, aggregation) ran past `maxSteps` was bisected for the longest prefix that fits, about 18 runs of the rest for 180k rows; the whole one is now tried first. Answers, `exceededBudget` and steps are unchanged where the cost of the rest grows with its input (otherwise the whole answer is returned when it fits the extended allowance, where the bisection could end on a shorter prefix); a 180k-row reach list at `maxSteps` 1e6 went from 974 ms to 108 ms (in-budget run 95 ms), `count(DISTINCT b)` from 564 ms to 80 ms (`benchmarks/results/overbudget-552-20261211.md`).
- **Docs: tabular writes are the primary write path; Cypher writes frozen (owner, 2026-12-11).** `patch`, `change` and the commit protocol of ADR 0042 map 1:1 onto the overlay rows of a snapshot-plus-overlays store; `queryWrite` stays as built, a convenience layer that compiles into the same change. `RETURN` or `WITH` after writes, the general `ChangedStore`, further `MERGE` shapes and the open Neo4j departures are parked until a concrete user need (ADR 0039, ADR 0021 addendum, specification, roadmap).
- **Cypher writes: `MERGE` (#288, ADR 0021 addendum section 6, provisional).** `queryWrite` accepts `MERGE (n:Label {k: v})` with `ON CREATE SET` and `ON MATCH SET`, and
  `MERGE (a)-[r:TYPE {k: v}]->(b)` between two variables bound earlier (`->`, `<-` or undirected: undirected matches either direction and creates from the left node to the
  right). openCypher's semantics (owner, 2026-12-10): match on the label (the kind) and the given properties, create one when nothing matches, bind every match
  (the steps after it run once per match, in id order). A `MERGE` sees the statement's own change (nodes and relationships created by earlier rows, earlier assignments):
  `UNWIND ['x','x'] AS k MERGE (:K {id: k})` creates one node. Matching uses the store's seeks (`nodes_by_id`, label, string/boolean property) and the adjacency for
  relationships; created ids follow `idPrefix` as `CREATE`. Refused by name: patterns longer than one hop, unbound ends of a relationship `MERGE`, `MERGE` with `DELETE`,
  null or element-valued keys, `kind`/`weight` as node keys, the merged element itself in an action, and `RETURN`/`WITH` after the writes (as before). The
  oracle has an independent `MERGE` model (`WGraph.merge_node`, `merge_edge`) and 42 new write cases (71 in all, ratchet `MIN_WRITE_CASES`). Default answers are unchanged. No
  performance claim (a content-key `MERGE` over many created nodes is quadratic; unmeasured), but matching is metered: every candidate examined is a step against `maxSteps` (shared with
  the read plan) and the cancel flag is checked, so a runaway `MERGE` fails with the limit error and changes nothing. `ON CREATE SET` / `ON MATCH SET` values may read the merged variable's properties
  (`ON MATCH SET n.hits = n.hits + 1 ON CREATE SET n.hits = 1`), evaluated over the statement's own change. **Behaviour change for clients that read `propertiesSet`:** properties
  given in the pattern of `CREATE` and `MERGE` now count, as in Neo4j (`CREATE (n:A {x: 1, y: 2})` is 2; a `MERGE` counts them only when it creates; `id`, `label`, `parentId` and `weight` count like
  other keys; a null counts nothing). Before, only `SET` and `REMOVE` counted. Not built: `RETURN` after writes (a general overlay store).
- **Structural sharing (d2): the query index reads the chunked source (#521, provisional).** A write on a session that keeps a query
  index no longer builds the flat graph: at 1M a deferred write goes from 4.8e9 to 1.3e8 instructions, a write with layout from 6.7e9 to
  2.2e9 (`benchmarks/results/structural-sharing-d2-20261210.md`, under load; instructions are the primary figure). New public items:
  `arqlet_model::GraphRead` (provisional: methods may still be added), `GraphRef`, `Whole`, `Snapshot::whole` and `Snapshot::whole_ref`,
  `ChunkedVec::iter_from`, `arqlet_layout::has_bus_nodes`. `ModelIndex`, `ModelStore<'a, G = Graph>` and the functions of
  `arqlet-query-model` and `arqlet-query-json` (`run`, `write`, `run_indexed`, `ModelStore::new`, `ModelIndex::new`, `fits`,
  `apply_patch`) take `&impl GraphRead`: source-compatible for callers passing `&Graph`, but not for code that coerces them to a
  `fn(&Graph, ..)` pointer or names them with a turbofish. Answers, fingerprints and platform parity are unchanged.
- **Overviews: references with edges (#464, ADR 0034 section 15, provisional, opt-in).** `options.referenceEdges: "attributed"` (a lens's `options` or a request's; `OverviewLayoutOptions.referenceEdges`; needs a list of paths in `groups`) draws an edge at the reference with the deepest common group, once, in its logical direction (ties to list order, the primary first; self-loops at the primary); edges, weights and `nodeBudget` counting are as without it, and `stats.references` says how many of `stats.nodes` are references. The hierarchy index keys the option (the keys of every other lens are unchanged). **Changed behaviour, accepted by the owner (2026-12-10):** `focus` on a reference id anchors that reference's place, so it needs an earlier place of that id (before, the node's primary, and a reference without an earlier place was answered through its node); `details` and `find` on a lens view answer for the node of a reference, with `place` naming the reference (before, the reference as an item of kind `reference`); **a node with places in a group and in that group's ancestor or descendant is refused** (before it was accepted). Default answers without the option, and fingerprints, are otherwise unchanged. Tests `overview_references::`. Open: canonicalising a one-path list in the key, path lists for stubs in partial graphs.
- **Cypher writes: `REMOVE n.key` and the oracle's write cases (#288, #357, ADR 0021 addendum, provisional).** `queryWrite` accepts `REMOVE n.key` and
  `REMOVE r.key` (the same change as `SET n.key = null`: a payload `unset`, counted as an assignment); `REMOVE n:Label`, `REMOVE n.id`, `REMOVE n.label` and `REMOVE n.kind`
  are refused by name (early, in the lowering); the counter follows Neo4j (owner's decision, 2026-12-10): `REMOVE n.k` and `SET n.k = null` count only a key that existed (before, an absent key counted 1 for `SET n.k = null`; now 0, and nothing is added to the change). `examples/cypher/writes.jsonl` (29 cases, written by `oracle.py`, which applies each write to its own copy of the graph and records counters,
  nodes, edges and content; `oracle.py --check` verifies the file) replaces the sketch; the runtime test `oracle_write_cases` runs each through `queryWrite` with
  `apply: true` and with `apply: false` plus `change`, with a ratchet. New [ADR 0021 addendum](docs/adr/0021-addendum-cypher-writes.md) (proposed): the subset, the
  mapping, the semantics, determinism, limits, the deployment modes, and nine open questions (decided 2026-12-10: the counter rule; `MERGE` with openCypher semantics, first on `id` and simple property patterns with index seeks; `RETURN` after writes stays refused until the overlay store, built with `MERGE`; none of the last two built). The request and answer shape are unchanged; the one changed answer is the `propertiesSet` of a `SET n.k = null` on an absent key (1 before, now 0).
  Not built: `MERGE`, `RETURN` after writes, label sets, `queryWrite` in the query-only module.
- **Structural sharing between revisions: baseline and design (#521, provisional; no behaviour change).** Measured
  (`benchmarks/results/structural-sharing-baseline-20261210.md`): by default every write on a shared session copies the source graph
  (80 % of the instructions of a layout write at 1M; edge and node arrays 77 % of the copy, validation 21 %). New `arqlet_model::chunked::ChunkedVec`
  (chunks of 1 024 behind `Arc`, serialized as a plain list), wired into nothing; ADR 0041 section 11 holds the design, the cost model
  and the step plan. Examples `structural_sharing_baseline` and `chunked_cost`.
- **Query: edge property seeks (#539, ADR 0021 addendum, provisional).** `PayloadSource` gains `edge_equal`, `edge_range`, `edge_order` and `edge_seek_possible`
  (defaults: none, so existing sources behave as before); `ModelStore` and the runtime session's source use them, with the same lazy build, invalidation and
  memory accounting as the node indexes. A pattern of one relationship with an equality, `IN`, range or `STARTS WITH` condition on a payload key and no anchored end
  starts from the edges the index names instead of walking every node; rows and their order are those of the scan. Not offered under on-demand loading (#278), in
  partial runs, inside `EXISTS` or under a first-k cap; `explain` says `edge seek on ...`. Measured (~0.1% selectivity), 1M edges: `since = 7`: 2,501,001 steps before, 3,004 after;
  `> 998`: 2,500,948 steps before, 2,845 after (re-run on a real commit: `benchmarks/results/edge-seek-20261212.md`; wall times there are on a loaded
  machine; the first file, `edge-seek-20261210.md`, is kept with a note).
- **Query: list predicates and path predicates on `shortestPath` (#518, ADR 0021 addendum, provisional).** `all`, `any`, `none` and `single` over a list with
  openCypher's three-valued logic (null list: null; a null among the values: null unless every reading of it agrees). In the `WHERE` of a `shortestPath` or
  `allShortestPaths` pattern, `all(...)` and `none(...)` over `relationships(p)`, `nodes(p)` or the relationship variable, with a predicate that reads only its
  element, are applied during the search: the answer is the shortest path among those that pass (it can be longer than the shortest of all; before, the first shortest path
  was chosen and the row dropped when it failed). Other path predicates (`any`, `single`, an index into `nodes(p)`, ...): `shortestPath` keeps the first of its shortest
  paths that passes (before, it lost the row when its first tie failed); `allShortestPaths` was already exact. Queries without these forms answer as before (the support matrix's
  steps are unchanged). Tests `path_predicates.rs` (random multigraphs against a reference), oracle cases `lp-*` and `pathp-*`, ratchet 327 to 354.

- **Overviews: the containment lens mode (#530, ADR 0034 section 13, provisional, opt-in).** `options.containment: true` or `{split: N}` (a lens's `options` or a
  request's; `OverviewLayoutOptions.containment`) makes the overview hierarchy the canonical containment: communities divide only a container with more
  than `split` children (`true` and `{}`: none, the request's `nodeBudget` plays no part, so one lens divides the same way for every budget), and a graph without any containment as `communities` says; detected communities nest
  under their container. The hierarchy index keys the mode and the split (the keys of every other lens are unchanged), the lens set with `derived` validates it, and
  `focus`, `carry` and `expand` work on it. Default off and omitted: default answers and fingerprints are unchanged. Tests `overview_containment::`;
  measured at 200k and 1M on synthetic data under load (`benchmarks/results/lens-containment-20261210.md`): the same work as the as-is containment,
  no timing claim. Open: whether it becomes the default (issue #530).
- **Overviews: naming of communities without hubs, and other naming rules (#296, ADR 0034 section 16, provisional, opt-in).** The overview option `naming`
  is `"hubs-excluded"` (the most connected member that is not a hub: the request's `hubs`, else the 5 % most linked children of their container),
  `"parent"` (the most common source container of the members, with its share) or `"property:<key>"` (the most common value of `kind`, `label` or
  `parentId`, with its share). Ties go to the smaller text or index. Names only; the rule is part of the hierarchy key and the result cache's key.
  Without the option, answers are byte-identical (tests `overview_naming::`). Not built (left in #296): `colorBy`, purity per cluster, payload properties.

## 0.15.0 — 2026-12-10

A release about revisions, the write path and slow paths. **Revisions and the write path:** a session publishes revisions whose
marks of on-demand loading (`Content.loaded`) are shared instead of copied (#508); in a bounded session `patch`, `change` and
`queryWrite` edit the graph in place, now also removals, moves, edge changes and memberships (#487, #477), so a deferred write
at 1M nodes that no reader holds costs microseconds to milliseconds where it copied the whole graph; and a batch writer (`batch`: `begin`, `write`,
`commit`, `abort`; #493, #497) is provisional and opt-in. **Slow paths:** the layout rounds were sped up (#515), overviews keep a
hierarchy index per revision and a result cache for identical requests (#513, #489), and a source cache view resyncs its
controller from the session's change log and no longer through a full snapshot (#403). **Query findings:** more shapes of the
shape matrix have a fast plan (#411 batches 3 and 4, #313, #429), and a budget that runs out inside `EXISTS` is a partial answer
with `overBudget: "answer"` (#424). **Detail tiers:** an optional second gate after the ordering (`detailSecondGate`, off;
#481). Default layouts are unchanged: against `fingerprints-20261207-default-0.14.0.jsonl` the 14 comparable reference views
differ in metadata only (the engine version) at threads 1 and 4 (`fingerprints-20261210-default-0.15.0.jsonl`);
`layerweave-code` cannot be compared (its local input changed). Figures in the entries below were measured on a loaded shared
machine and are indicative. ADR 0042 (storage adapter) and ADR 0043 (partial-graph sessions) are *Proposed* and open for
feedback; nothing in them is built. **Known limits:** a write on a shared session whose revision a reader holds still copies the
whole source graph (79 % of a one-node change at 1M; structural sharing is #521, 0.16); one query shape stays a known cliff in
the coverage test (`finding:` in `allow.txt`): the edges of a path by `relationships(p)` or `size(r)` walk every path, while
`UNWIND r` has the fused breadth-first plan.

### Upgrading from 0.14

- **The engine version is `0.15.0`**: a snapshot from an earlier engine is refused by every operation that edits it (the same
  rule as in each release since 0.5), so import the graph again; a host that stores snapshots re-imports or re-lays them out.
  Default layouts of the reference views are unchanged (metadata only).
- **The `memory` answer counts the marks of `Content.loaded`** (#508): its `content` part, and with it `total` and
  `heap_estimate`, is larger for a session that tracks `loaded` (it was not counted before). Other sessions are unchanged.
- **Query answers (#424, #313, #429, #411):** which of several shortest paths `shortestPath` and `LIMIT 1` on a variable-length
  path keep, the order of `allShortestPaths` and of unordered rows may differ; a budget that runs out inside `EXISTS` with
  `overBudget: "answer"` is a cut (`truncated: true`) and no longer a limit error. The coverage test's allow lines for walks that
  are decided and not built changed from "finding" to "walk, decided: not built".
- **New options and fields, all provisional and omitted at their defaults:** `levelOfDetail.detailSecondGate` (`warn` or
  `simplify`, with `detail`) and `Snapshot.detail.second`; `exportLenses({full, derived})` with the optional `derived` object
  and `derivedExport`; `cache.view(id, {resync})` and `refresh()` answering `resync: 'log' | 'snapshot'`; the session operation
  `batch`; `run.trimMemory()` in `@arqlet/node`. Requests, descriptors and snapshots without them are byte-identical to 0.14.
- **Presets:** `presetState` and `applyPreset` are deprecated (#499); the preset files moved to `benchmarks/presets/`.
- **Rust types:** `Content.loaded` is behind an `Arc` (copy on write); `arqlet_model::clock::mark` is new.


- **Layout: three rounds of pure speedups on the first layout of large abstract views (#461, #315, #310, #515, #522).** The channel pair loop, the
  crossing-driven ordering, the string-keyed scans of the ordering setup and of the routing realization were replaced by integer ranks and
  hash lookups. No option was added and the output is byte-identical to the base for every input measured. The gains are modest and are not a
  change of exponent: instructions retired fell by 6.7 % (50k) and 17.2 % (100k) in round 2 and by 4 to 5 % at every size in round 3
  (`benchmarks/results/layout-slow-paths-20261209.md`, `-2-20261209.md`, `-3-20261210.md`; loaded machine, instruction counts are the reliable
  column). Open: peak memory at 100k is about 0.5 GB higher after round 2 (#523); the remaining quadratic phases (#315, #310).

- **Detail tiers: a second gate after the ordering (#481, step 3 of #460, provisional, off).** `levelOfDetail.detailSecondGate: "warn" | "simplify"`
  (with `detail`): after the ordering, before the plan and the channel growth, the layout counts the crossings X and the boxes B and
  estimates `2.8 µs · X + 0.37 ms · B` (`detail::second_estimate_us`, counts only, never wall time). Over `detailTargetMs` it warns
  (`Snapshot.detail.second`, a layout diagnostic) or, with `auto`, stops and prepares the view again once with a tighter target.
  The constants are the issue's and not calibrated (an idle-machine calibration for native and WASM is open). On 14 views the first
  gate accepted, the second estimate was 1.11 to 1.75 times the first in 6 and over the target in all 6
  (`benchmarks/results/second-gate-20261210.md`). Off by default and omitted when off: 14 of the 15 default
  fingerprints are identical, `layerweave-code` is not comparable on the checkout this was measured on (a different graph).
  The gate stops a layout only for the first layout of an import (`simplify` on a toggle, an add or a sub-layout only warns).
  An engine change log counts a clear (import, `load`, a released log) as a change: `changesSince` at the old head now says
  `resync`, so a controller resyncing from the log (#403) does not miss a new graph.

- **Source cache views: a lighter controller resync (#403, provisional).** `cache.view(id).refresh()` no longer hands the controller the
  whole `exportSnapshot()` (an export, a parse and a `load` back into the same session) when the session's change log covers the gap
  since the controller last took a revision: the controller draws again from the shared session (`controller.resync()`). The
  hand-over took 9 %, 31 % and 45 % of a refresh at 10k, 100k and 1M nodes (85 ms, 3.6 s, 43 s on a heavily loaded machine) and
  now 6 ms, 22 ms and 97 ms (`benchmarks/results/controller-resync-20261210.md`). A gap in the log, an import, a load or a recovery
  still hand over the snapshot; `cache.view(id, {resync: 'snapshot'})` always does. `refresh()` answers `resync: 'log' | 'snapshot'`.
  Stale steps stay stale (tests `cache-view-resync.test.mjs`).

- **Overviews: a hierarchy index per revision, a shared result cache, derived data in the lens set (#513, ADR 0034 section 12, provisional).** What the
  overview derives from a revision of the graph (the graph with a lens's groups, its base hierarchy, the hierarchies of the cluster options, and the result
  cache of the layout phase) is one `RevisionDerived` per graph, shared by `Arc` by the lens views of a source (a separate type, never part of `Graph`). A
  request without places takes the kept hierarchy; `focus`, `carry` and `expand` clone the base and cluster it from the places instead of reading the graph and
  adding the groups again. Views of one lens share one index and each other's results; it is counted once, with the source (`memory`: `sharedDerived`, a view's `parts.hierarchyIndex`). A content-only
  revision keeps the index and drops the results; a revision that changes the graph starts new derived data (rebuilt lazily; no incremental carry over structural patches yet). `exportLenses({full, derived})` carries the
  index and the kept small pictures (up to 2000 shown nodes unless `whole`) as an optional `derived` object (`derivedExport` reports it); without it the set is byte-identical.
  `openSource({lensSet})` checks it against the engine version, the source digest, the shape of every part and a checksum, and discards all of it with a reason
  (`derived.discarded`) otherwise. Answers are unchanged (tests `overview_index::`); measured as single runs under load (native `fast` build, no WASM): a lens view's `focus` takes 19 to 54 % less time than before the index (40k to 1M nodes); the cold first picture is not faster; a set with `derived` is 22 to 27 % larger and its first picture after loading takes 44, 324 and 1,302 ms against 293, 982 and 10,145 ms at 40k, 200k and 1M (`benchmarks/results/overview-index-20261210.md`).

- **Revisions: the marks of on-demand loading are shared (#508, ADR 0041 addendum, provisional).** `Content.loaded` is behind an `Arc`
  (copy on write), so publishing a revision and a `payload` write that marks nothing no longer deep-clone the marks (about 2.6 ms per
  publish at 100k marks, now a count; `benchmarks/results/revisions-take-out-20261210.md`). **Changed answer:** the `memory` answer's
  `content` part (and so `total` and `heap_estimate`) now counts the marks, once, for a session that tracks `loaded` (it did not before;
  other sessions are unchanged). A structural patch that touches no mark leaves the `Arc` alone; one that changes a marked id, or any
  patch while a column marks every element or kinds, copies the marks when a revision still holds them. Other answers are unchanged.
- **Query: findings of #411, batch 4, and partial answers inside `EXISTS` (#424, provisional).** Changed answers (details in the
  ADR 0021 addendum "Batch 4"; steps in `benchmarks/results/query-findings-2-20261210.md`):
  - `overBudget: "answer"`: a budget that runs out inside an `EXISTS` is now a cut (`truncated: true`), no longer a limit error, so a
    larger budget never answers less. Without `overBudget` nothing changes.
  - `OPTIONAL MATCH (a)-[r*..]->(b) UNWIND r AS e` (also `relationships(p)`) is planned as the plain `MATCH`: the same rows (a start
    without a path unwinds to nothing), breadth first where the plain match is (26 765 steps against the budget at 1 000 nodes).
  - `LIMIT 1` between two nodes named by id (or bound) searches from both ends, a path of the fewest edges as before, though which
    of several shortest paths it returns may differ (100 000 nodes: 1 051 steps against 78 751). A `LIMIT` that cannot be satisfied costs
    about a tenth more than the query without it (up to 2.3 times before) when the run is a scan, expansions and filters; a second scan
    (cartesian product), `UNWIND` and an `EXISTS` filter keep the cap and cost up to twice the query without `LIMIT`, as before.
  - `WHERE` conditions made of `NOT`, `OR` and `XOR` of constants are folded like `AND` (the plan loses a filter, the rows do not change).
  - Decided, not built: `min >= 2` without a depth bound and `UNWIND r` behind a filter on the end node stay on the path walk; the
    budget error of a walk of `min >= 2` now says how to bound it. To be plain: the coverage test's allow lines for these walks
    (`min >= 2` without a depth bound, `UNWIND` behind a filter on the end node, and the `OPTIONAL MATCH` `UNWIND` lines, four
    lines in all) changed from "finding" to "walk, decided: not built". They are no longer listed as open findings.
- **Bounded views: removals, moves, edge changes and memberships in place (#477, ADR 0041 step e, provisional).** The in-place write of a
  bounded session now also takes `removeNodes` (with what is under them and their edges), moves (`changeNodes` with `parentId`),
  `changeEdges` and memberships, with every refusal of the copying path (containment cycle, missing or removed parent or end, change of
  what the patch removes, memberships that do not validate); a graph with port bindings or buses that the patch would prune, a move beside
  a removal, and subtrees deeper than 8 levels still copy. Deferred writes at 1M nodes: move, edge change and membership 3.3 to 5.0 s to
  under 1 ms, removal of a leaf 6.5 s to 0.56 s (`benchmarks/results/write-inplace-2-20261210.md`, loaded machine). Answers and state
  are those of the copying path (extended twin tests).
- **Overviews: the first-picture floor measured, and a result cache for identical requests (#513, #489, provisional).** An overview session (an engine
  session's, each lens view's) keeps the result of the layout phase of up to 4 requests (256 MiB estimated, least recently used out first) under a key of everything
  that phase reads, and answers an identical request without it, byte for byte as recomputing (tests `overview_cache::`). It is dropped with the graph, a restore,
  `release` of `overview`, an engine session's write, import, load, diff or batch, and when a lens view catches up with another source revision; a stale `refines` is
  refused before it is asked; its estimate is in `memory` (`parts.overview`, a lens view's `parts.resultCache`, and `overviewCache` with entries, hits and misses). Answers are
  unchanged. Measured as single runs under load (`benchmarks/results/overview-floor-20261209.md`): a repeated whole 1M lens overview 2.2 s against 109 s; a repeated 2000-node picture 0.71 s against
  5.9 s (lens, 1M); the hierarchy is 47 % of a lens's first picture at 200k and 1M nodes. The hierarchy index followed (entry above). `arqlet_model::clock::mark` records phase marks for measurements.

- **Bounded views: writes edit the whole graph in place (#487, ADR 0041 step e, provisional).** In a bounded session `patch`, `change` and
  `queryWrite` no longer copy and validate the whole graph (`full_graph`) when nothing else holds it: the patch is judged through the id
  tables, applied in place with an undo log, and the restricted view is refreshed from the writes. A deferred patch costs microseconds,
  not the O(graph) copy (1M nodes: 0.5 to 0.9 s to 0.03 ms for an added node, edge or label; a deleted edge 0.87 s to 25 ms). An immediate
  `patch` or `change` at 1M nodes: 0.7 to 2.4 s to 0.15 to 0.22 s (the layout of the 1010-node view is what remains); `queryWrite` creating a
  node or an edge: 2.1 to 3.6 s to 0.33 s (p50 0.17 s); `benchmarks/results/write-bounded-20261209.md`. Answers are byte-identical to the
  copying path (twin tests); a write refused after the edit leaves session, log and published revision as they were. Patches of another
  shape, a graph a reader holds, a `queryWrite` delete and the first write after `load` (it validates the graph) still take the copy.

- **Lens views: less memory (#488, provisional).** A lens definition is kept as its canonical text (shared by the registry and its
  views) and parsed when a request needs it; the first overview of a lens view no longer holds the lens's groups several times, and
  `openSource` reads `lenses` one definition at a time. 200k nodes, two lenses: the source 159 to 104 MB, the first overview's peak
  above steady 303 and 356 to 97 and 110 MB (`benchmarks/results/lens-memory-20261209.md`). Answers are byte-identical. A lens view's
  `memory` answers `parts` (estimated bytes by structure); the native module's `memory` answers `heapPeakBytes`; `@arqlet/node` has
  `run.trimMemory()` (glibc and macOS; `false` elsewhere and in the WASM engine; never called on its own).
- Provisional (#493, first state; #497 below adds the clients): the session operation `batch` (`begin`, `write`, `commit`, `abort`, `properties`), an opt-in batch writer MVP; see `crates/runtime/src/batch.rs`. Resident session only, through the raw `run` of an `EngineSession`; `server.py` passes it to sessions (its allow-list covers every op the dispatcher knows), but it is not yet in the engine-client, the playground UI, platform parity or the deployment modes. `commit` lays out through `change` unless the session is in on-demand mode or `layout` is passed. While a batch is open only reads and `batch` run.
- Provisional (#497): the batch writer in all three deployment modes. `session.batch.begin/write/commit/abort/properties` in `@arqlet/engine-client` (hand-written `.d.ts`; resident sessions; a commit is journaled as one `change`, a stale commit answers `stale: true`, a batch lost to a session rebuild answers `lost: true`); `server.py` sessions and the WASM and Node sessions answer it; `tools/platform-parity.mjs` compares a batch session across WASM, `layout-command` and `@arqlet/node` byte for byte; `estimate` knows `batch`. The commit answers `batch.replay` (the applied `change`) when the request says `journal: true`, and with `timings: true` its top-level `timings` has `batchNet` and `batchChange` (wall clock, provisional, non-deterministic).
- **Presets deprecated (#499).** `presetState` and `applyPreset` (`@arqlet/engine-client/presets.js`, re-exported by `arqlet`) are marked `@deprecated` and stay for this release; a later release removes them. The five preset files moved from `presets/` to `benchmarks/presets/` as benchmark and test inputs (ids and versions unchanged, so results files that name a preset keep their meaning); the cluster overview of the playground still reads `auto` from there through `generated/presets/index.json`.

- **Query: `LIMIT 1` on a variable-length path, and the edges of a reach set through a path variable (#313, provisional).**
  `MATCH p = (a {id: $x})-[*1..8]-(b {id: $y}) RETURN p LIMIT 1` (any direction; `min` 0 or 1; only plain projections and
  `WHERE` conditions on the nodes between the step and a `LIMIT 1`, no `SKIP`, `ORDER BY` or `DISTINCT`) takes the first path
  of a breadth-first search that stops at the first end node that fits, where the depth-first walk could run out of budget
  before it reached the end (a graph where it did: 20 000 000 steps and no answer against 85 050 steps; see
  `benchmarks/results/query-traversal-313-20261209.md`). Which path `LIMIT 1` keeps is unspecified by the language without
  an `ORDER BY`; it is now a path of the fewest edges to the first end node found (as `shortestPath` gives), no longer the
  walk's first. A path that returns to its start comes from the walk, only when the search finds no other end. And `MATCH p = (a)-[*1..n]-(b) UNWIND
  relationships(p) AS e RETURN DISTINCT ...` (a projection of `p` that nothing reads, then the `UNWIND`) goes breadth first as
  `UNWIND r AS e` does, with the same rows. When the work budget stops a path walk, the error names `shortestPath` and
  `UNWIND r AS e`, and the plan text names them for a step that walks. `min` 2 and more, a closed trail back to the start
  and `LIMIT k` for `k` above 1 stay on the walk.

- **Query: faster shortest paths (#429, provisional).** `shortestPath` and `allShortestPaths` between two bound or seeked ends search from both ends and meet in the middle (random graph, 3 out-edges per node: see `benchmarks/results/shortest-paths-20261209.md` for the steps and times); rows that share a start or an end (many ends of one start, a batch of starts of one end) are read off one search once the per-row searches have cost as much as a search over the graph; a start that repeats with a free end is searched once; `MATCH (a {id: x})` after `UNWIND` looks the id up in the store's index for each row instead of scanning every node; and `WHERE b.id = $y` (a conjunctive equality on a node of the pattern) pins the end of a shortest-path pattern like `{id: $y}`. **Changed answers** (unspecified by the language; ADR 0021 addendum "Faster shortest paths"): `shortestPath` may keep another path of the same length; `allShortestPaths` lists the same paths in another order; an unbounded `*` that has no path because the end's side runs out is "no path" and no longer the hop-limit error when the start's side is deeper than the hop limit. Which of several equal shortest paths `shortestPath` keeps, and the order of the paths of `allShortestPaths`, now depend on whether a row is answered per pair (from both ends) or from the search that rows sharing a start or an end read off (from the shared node); the old note "parents from the end" (the first parent at every node, read back from the end) no longer holds. The row order of a query without `ORDER BY` can change, because a node pinned by `WHERE` or `{id: x}` is scanned (or looked up) before the other nodes of the pattern. The test hook `one_sided_shortest_reference` is behind the non-default cargo feature `test-hooks` of `arqlet-query`.

- **Query: batch 3 of the shape-matrix findings (#411, provisional).** A pattern whose better pinned end (an `id` or other literal or parameter, then a label) is on the right now starts there, so `(b)<-[*]-(a {id: $x})` costs what the mirrored spelling does; `shortestPath` and `allShortestPaths` with a free end node run one search per start over everything it reaches instead of one per pair of nodes (the free start of a bound end searches from the end); an always-true `WHERE` (`1 = 1`, `x IS NOT NULL` of a bound variable) no longer drops the fast plan; `collect(DISTINCT b.id)` beside `count(DISTINCT ...)` per start, and a variable-length step in `OPTIONAL MATCH`, go breadth first; the fused edge reach keeps an edge once for all starts; refusal messages name the supported spelling. Rows are the same set; the order of unordered rows and of `collect` lists may differ (ADR 0021, batch 3). Open: `min >= 2` without a depth bound.

## 0.14.1 — 2026-12-07

A packaging release: the npm packages of 0.14.0 were not published, because a test of `@arqlet/node` (`cache.test.mjs`)
looked for the WASM engine where the release runners do not build it, and the `node-binaries` job failed. The crates of
0.14.0 are on crates.io; npm goes from 0.13.0 to 0.14.1. The code is that of 0.14.0, and the engine version stays
`0.14.0`, so snapshots of 0.14.0 keep working and layouts are identical. Upgrading from 0.13: see 0.14.0.

- **The cache test of `@arqlet/node` finds the workflow's WASM build (#483).** It uses `packages/engine-client/arqlet.wasm`
  when present, else the cargo build of the workflows, and skips with a reason when neither exists. `node-binaries.yml` now
  also runs on pull requests that change `packages/node/` or `crates/node/`, so such a test runs before a tag.

## 0.14.0 — 2026-12-07

A release about incremental work on large views. A toggle or reveal in a view that lifts its edges tries a local layout by
default where the estimated full layout takes 200 ms to 2.2 s (`localToggleAuto`, ADR 0037 accepted), and the opt-in
`localPatch` continues the earlier drawing after a patch, now also in plain views with edges across containers (ADR 0040;
off by default). A write the view does not show costs what it changes: at a 1M source 250 to 430 ms became 5 to 17 ms
(`benchmarks/results/patch-in-place-20261206.md` and `-20261207.md`). Large views got detail tiers (`detail: "auto"`), a
recalibrated layout-cost estimate and a division of dense clusters: the 1M first view of 5 boxes and 10 routes became 301
boxes and 1,037 routes (`benchmarks/results/dense-clusters-20261206.md`). The query layer gained `shortestPath`, `EXPLAIN`
and cheaper plans, `queryWrite` (provisional), and property indexes can be configured by `{op: "index"}`
(`index-config-20261207.md`). All figures were measured on a loaded shared machine, so they are indicative. Default layouts
are unchanged: against the 0.13.0 file the reference fingerprints (`fingerprints-20261207-default-0.14.0.jsonl`) differ in
metadata only on 14 views (the engine version); `layerweave-code`, generated from the source and now 2 679 nodes and 7 489
edges, has the same geometry as a release build of v0.13.0 on the same graph.

- **`localPatch`, step 4: edges across containers in plain views, weights (ADR 0040, #431, #257; provisional, off).** In a view that does not lift its edges, a `patch` that adds, removes or re-ends edges (across containers too) or removes nodes continues the earlier drawing in place (`arqlet_layout::patch_in_place`): boxes, plans and port order stay as the border contract, carried routes are kept, changed routes are drawn by the router around them, under the gates and work budget of `localToggle`; a change of weight, kind or label alone keeps the drawing. A decline says `Local patch declined: REASON` and is the default layout byte for byte. Added, moved or resized nodes, buses and hubs are still declined. Tests `local_patch_plain::`, driver `patch_chain`, results `benchmarks/results/local-patch-plain-20261207.md`.
- **Explicit property index configuration (#344 item 7; provisional, optional, off).** `{op: "index", keys: [...]}` in a resident session (`session.index(keys)`; `createSession({index})` and `createSourceCache({index})` give it at the start and a session rebuilt after an eviction has it again) builds the property indexes of the named node keys, in the order given, by that request only; `[]` clears the setting and frees them; without `keys` it reports `{keys, kept}`. An entry is a key or `{on: "nodes", key}`; an index spans every node that has the key (no label). Refused with an explicit error, changing nothing: bad shape, an empty or over-long (256 bytes) or model key (`id`, `kind`, ...), a duplicate, more than 64 entries, edge properties, a key no node has, a column of mixed types, a session that loads its content on demand, or more than 20 000 000 (nodes times keys); the stateless `dispatch`, a source and a view refuse the operation. A request that drops the query store (toggle, reveal, refine, release, import, load) builds nothing (the store is keyed on the snapshot revision, which they change): the setting stays pending and the next `query` makes the configured indexes through the lazy path's code; a patch carries them as before; a payload leaves them to the query or another `index`. Without it everything is byte-identical; with it query answers, step counts, errors, `skippedValues`, content and change log equal the lazy path (what differs: timings and memory; tests `index_config::`, `tests/e2e/index-config.test.mjs`). Measured: `benchmarks/results/index-config-20261207.md`.
- **A write the view does not show costs what it changes (#249; provisional).** A session owns its snapshot, and a patch that only adds (nodes, edges, `changeNodes` of kind, label and shape) now edits the source graph and its structure where they stand, with an undo log, instead of copying both and making the index again: the next projection continues the last one (the new edges only) and shares its collapsed set. At a 1M source a write the view does not show took 250 to 430 ms and takes 5 to 17 ms (100k: 25 to 67 ms, now 4 to 6 ms); output is unchanged (tests compare both paths on random streams and in sessions). A refused patch leaves the snapshot and the allocation of its source as they were; a graph that something else holds (a clone, a mark, a `Weak`) takes the old path. Sessions that queried or recorded a `revisionKey` take the path too (`ModelIndex::apply_appended` follows an append by sizes). Measurements: `benchmarks/results/patch-in-place-20261206.md` and `-20261207.md`. Removals, moves and `changeEdges` are not covered yet.

- **Dense clusters are divided again: the 1M first view is no longer 5 boxes (#469; provisional).** With `edgesBindCommunities` or `detail: "auto"`, Louvain's clusters of a 1M source (five of 474 to 1,046 densely linked packages) each drew more than `edges` routes once opened, so nothing opened. A cluster whose links alone exceed the budget is now divided again into communities nested in it, recursively, until each fits or no division helps (`arqlet_layout::overview::Detection::max_links`). The search sets the new provisional option `communityLinks` from `edges` (or the routes the target allows) and the snapshot keeps it (with `auto` also in `detailChosen.communityLinks`), so every projection, restore, re-import, `same_partition` and `localPatch`'s partition check see the same structure; the incremental patch's cluster cache divides the same way. The structure is independent of the threshold, so the search's skip of a candidate that divides the same containers (#466) stays exact. `synthetic:1000000`: `auto` 5 boxes and 10 routes become 301 boxes and 1,037 routes (76 communities, estimate 248 of 250 ms), `bind` 5 and 10 become 879 and 3,000; 100k is unchanged, 500k and 700k choose other divisions (7 to 76 and 93 communities). Import of the 1M source 6.0 s to 9.8 s (`auto`). Default path unchanged. Tests `division_clusters::`, `arqlet_layout::overview`; `benchmarks/results/dense-clusters-20261206.md`.
- **The lens travels in the view descriptor (#376; provisional, opt-in).** `source.openView({lens, lensDef})` takes the lens's definition (or `true` for the registered one); the lens view's descriptor and snapshot then carry `lensDef` beside `lens` and `lensKey` and open on a source whose registry lacks the lens (or holds another definition under the name), without consulting it. A `lensDef` that is no lens, does not match `lensKey`, or comes without a lens name is refused. Without `lensDef` descriptors, `viewKey`s, snapshots and requests are byte-identical and the registry works as before (kept, not deprecated; ADR 0034 section 8). Typed in `wasm-client.d.ts`; no change to the generated contracts. Tests `lens_views::`.
- **`localToggleAuto` is the default (ADR 0037 accepted, owner decision 2026-12-06; #440).** In views that lift their edges (`levelOfDetail`, `communities`) a toggle or reveal now tries the local path where the estimated full layout of the new view is 200 ms to 2.2 s, and is the full layout elsewhere; `localToggleAuto: false` opts out. Imports are byte-identical (14 of the 15 reference fingerprints identical, layerweave-code the known dataset drift). **Behaviour change:** a snapshot stored before has no field and gets `true`, so its toggles may be local (quality-gated, not byte-equal to the full layout). The default `true` is omitted from serialized options, `false` is kept.
- **`localToggleAuto`: a rule decides per toggle whether to try the local path (ADR 0037, #440; provisional, off).** Before the attempt, from the new view alone, a toggle tries `localToggle` + `localToggleWiden` when the estimated full layout (`detail::estimate_us`) is 200 ms to 2.2 s, in a view that lifts its edges; elsewhere it is the full layout of today, byte for byte (`detail::local_toggle_rule`, pure and deterministic). Simulated on the idle round's 1220 toggles: 596 attempted, 97.5 % local, 70 of 85 declines avoided; measured (loaded M3, `benchmarks/results/local-toggle-auto-20261206.md`): 95.0 to 98.8 % local where tried (12k collapsed and one level open, 24k collapsed, 2k and 3k with everything open), chain 0.07 to 0.62 of the full layouts, 1.00 elsewhere (dense views with everything open, small views). No change to the default (14 of the 15 reference fingerprints identical, the 15th is the known dataset drift); the driver `toggle_default` has the configuration `rule-`.
- **The detail estimate is recalibrated; the 1M `auto`/`bind` views of 5 boxes explained (#460; provisional).** `detail::estimate_us` is now `21 µs · B + 0.84 µs · R^1.81` (was `30 µs · B + 1 µs · R^1.81`), fitted on the idle round of 2026-12-06: on its 13 dense points 0.69 to 1.35 of the measured time (rms of ln 0.198, was 0.82 to 1.60 and 0.270), on the box-only series 0.93 to 1.62 (was 1.32 to 2.31), structured views still 2.9 to 9 (safe side); a dense view can now be under-predicted by up to 31 %. `detail` reports and the budgets `auto` derives change: `synthetic:100000` `auto` 321 boxes and 1,011 routes (was 221 and 913), 500k 751 and 1,000 (was 656 and 902), the same divisions (`communities` 16 and 7) and `hubRefs` as before, estimate 237 and 240 ms, layout 163 and 161 ms. The 5-box views at a 1M source are not an overflow or a fallback: Louvain divides the 4,329 packages into 5 clusters of 474 to 1,046, any one of which draws far more than `edges` routes once opened, so the budget keeps all closed and the first candidate fits; the search has no reason to go on. Behaviour unchanged, cause and proposals in `benchmarks/results/detail-1m-20261206.md`; test `division_clusters::`. Default path and the 15 default fingerprints unchanged (14 identical, `layerweave-code` input drift).
- **The search over divisions prepares each distinct division once (#460 follow-up; provisional).** `detail: "auto"` and `edgesBindCommunities` prepared every candidate threshold in full (selection, Louvain, first view) and compared the partitions afterwards; at 500k that was 11 preparations of about 1 s for 3 distinct divisions. The structure of a threshold is the set of containers with more children than it (Louvain's clusters of a container do not depend on the threshold), so a candidate that divides as many containers as the last prepared one, when that kept every node, is skipped before preparing (not with `groups`, `partial` or a grouping priority). The chosen candidate, snapshot and `detail` report are byte-identical to the linear search (test `search_cost::` against the linear search kept as the reference). Import wall of `auto`, median of 3 on a loaded machine: 100k 4.5 s to 1.2 s, 500k 26.9 s to 4.0 s (CPU 22.2 s to 4.0 s); `edgesBindCommunities` and the 1M `auto` run prepare the same candidates as before, so the code path is the same; their time differences in the measurements (taken on a loaded machine) are unproven noise, not a change either way. No bisection: the cost is not monotone in the threshold. `benchmarks/results/search-cost-20261206.md`.
- **`levelOfDetail.detail`: detail tiers for large views (#460 step 2; provisional, off).** `"auto"` estimates the layout cost before the layout from the boxes and routes of the candidate view (T̂ = 30 µs · B + 1 µs · R^1.81, a pure function, the same natively and in WASM) and coarsens until it is within `detailTargetMs` (default 250): communities by the search of `edgesBindCommunities` (measured by the estimate), then hub references where no division fits; every edge stays counted. `"full"` coarsens nothing and reports the estimate. `Snapshot.detail` says what happened (`estimateMs`, `drawnRoutes` of `sourceEdges`, `communities`, `hubRefs`, `simplified`, `warning` from 5 s and 60 s). `synthetic:100000` (118,168 edges): 221 boxes and 913 routes, estimate 235 ms, layout 0.15 s (500k: 0.13 s); the same view in full: 432 boxes, 17,682 routes, estimate 48.8 s, measured 49.0 s. Default path unchanged. `simplified` is true only for what the tier added; the tier's choice is stored beside the user's options (`levelOfDetail.detailChosen`) and decided again for a new target; a session's `import` answer carries `detail`; a huge `detailTargetMs` is capped for the search. Tests `detail_tiers::`, `arqlet_model::detail`; measurements `benchmarks/results/detail-tiers-20261206.md`.
- **`levelOfDetail.edgesBindCommunities`: the `edges` budget divides a flat level into communities (#460 step 1; provisional, off).** Until now only `nodes` derived communities, so a flat top level of 432 packages with 17,682 lifted routes stayed one level far over `edges: 3000` (51 s). With the option the level is divided with the smallest threshold whose first view fits the budget (or draws the fewest edges); every edge stays counted in an aggregate. `synthetic:100000`, `{nodes 1000, edges 3000}`: 559 boxes, 3,000 routes, layout 0.61 s (500k nodes: 3,000 routes, 0.89 s). Each candidate threshold is measured on the first view it makes (also with a `limit` below the node count), and the chosen candidate's view is the import's own. Default path unchanged (14 of 15 default fingerprints identical at threads 1 and 4, the 15th is the drifted layerweave-code input). Tests `edges_budget::`; measurements `benchmarks/results/edges-budget-20261206.md`.

- **`localPatch`, step 3: communities, detail tiers, reparent, a smaller work budget (ADR 0040, #431; provisional, off).** A patch now continues the drawing in views with `communities` and with `levelOfDetail.detail: auto` when it leaves the community partition as it was (a change of the partition declines with `the partition changed: ...`, a view whose tier set `hubRefs` with the hub reason, now said before any layout work); the tier's report of the first view is kept by the local and by the default path alike (a patch result of the default path lost it before). A node that moves to another container is a local patch (the area it left and the one it joined are laid out again; a closed container that gets content declines). The work budget of a patch is 20 million steps plus 50 000 per route of the touched areas, at most a quarter of the view's estimated layout cost and at least 2 million (a toggle keeps 600 million plus 50 000); a patch's new routes keep the required clearance to the leaf boxes of their area (the metric's hug pairs; a repaired route could hug a box). Measurements: `benchmarks/results/local-patch-lp-20261206.md`. The default path and the 15 default fingerprints do not change.
- **`localPatch`, step 2: a patch in a view that lifts its edges continues the earlier drawing (ADR 0040, #431; provisional, off).** With the option, a `patch` into a `levelOfDetail` view compares the view it leaves with the one the drawing shows, names the touched areas (containers whose children or edges changed, with the containers above them), and runs the layout of `localToggle` on them: the touched areas are laid out again, the areas above grow and push, other routes are carried along, the routes at the change are built, under the gates and the work budget of ADR 0037. A write the view does not show (below a collapsed container, joining packages that are joined already) keeps the drawing. A patch it cannot continue (a node that moves to another container, a closed container that gets content, a failed gate) says `Local patch declined: REASON` and is laid out as without the option, byte for byte. Properties: `tests/local_patch.rs`. The default path does not change.
- **`localPatch`, step 1: a patch that changes no geometry keeps the drawing (ADR 0040, #431; provisional, off).** With the option, a `patch` that only changes the label or kind of plain rectangular nodes (and nothing the view derives from them) answers with the earlier boxes, routes and plans and the new properties, without a layout. Revision and layout version advance as for every accepted patch. The default path does not change.

- **`localToggle`: a deterministic work budget (ADR 0037, fifth measurement; provisional).** The local completion counts steps (router pops and candidates, construction cells, transitions and lane-sweep ties, nudges) and declines with "work budget" past 600 million plus 50 000 per route of the touched areas; the construction and the router stop inside their searches. Toggles that ran 1 000 to 2 100 s before declining at 12k and 24k decline after 5 to 11 s and fall back to the full layout. Local share at 12k open-all 88.3 % (92.5 % before), medium views unchanged; see `benchmarks/results/local-toggle-default-20261204.md`. `widen` also: areas deepest first, cuts on the current boxes.

- **`localToggleWiden`: routes through boxes are built again from the plans, the channels of the rest are widened (ADR 0037, fourth measurement; provisional, off).** With `localToggle`, a drawn route that runs through a box of its area (the router left the seed) is built from the plans' sections around the other routes (at most 12 per toggle); if some still run through a box, the gaps of their areas are widened by a track per failing route (boxes beyond a gap move on, the areas above grow and push their neighbours, the plans' dummies move) and the toggle is tried again, up to three times. All gates stay. No change to the default (the 15 reference fingerprints are identical). Measured (`benchmarks/results/local-toggle-default-20261204.md`, loaded M3, single runs): synthetic-12k open-all 92.5 % local over 120 toggles (88.3 % without), G4 net-new 0, crossings and bends unchanged, time distribution as without; the declines that remain are very large containers and pairs the nudge cannot separate. Open: a work budget in the construction (some collapses take minutes with or without the option).

- **Reads without a view: `neighbourhood`, `details` and `find` on a source (#402; provisional).** `source.read` (`sourceRead` in the protocol and the backend's allowlist; `@arqlet/node`, the WASM client and the worker client) answers the three
  reads on the whole graph at the source's revision (`sourceRevision`), under the read lock, without opening or laying out a view. The answers are those of a view without the fields that describe a drawing (`shownAs`, `bounds`, `collapsed`, `route`, and
  `visible` and `distance` of `neighbourhood`); typed as `SourceNeighbourhoodAnswer`, `SourceDetailsAnswer` and `SourceFindAnswer`. They run under a default work budget of 16 000 000 steps (`maxSteps` above 256 000 000 is lowered; `overBudget: "answer"` truncates deterministically).
  ADR 0033, addendum on views over a source; tests `source_reads::`.
- **The content estimate is recalibrated for the columnar store (#344 item 1).** `CONTENT_PER_PAYLOAD_BYTE` 16.0 to 3.5 and the estimate model version 2 to 3: the `content` part of a `change` estimate was 5.3 to 19.2 times the counted heap of the content, now 1.17 to 4.2 times, never below
  on 12 rows (`benchmarks/results/content-estimate-20261205.md`; `fit.py content`, and `content-memory` prints the rows). Estimates of requests without a payload are unchanged.
- **Columnar `payload` `set` for bulk property loads (#342; provisional, additive).** Each side of `set` may be `{ids: [...], columns: {key: [value per id]}}` instead of one object per id; `null` in a column means no value for that id (the key is left alone; store an explicit `null` with the object form), an id without any value gets no properties. Detected by `ids` being a list; checked, applied, counted, answered and logged as the object form (same `contentRevision`, answers and content; tested over generated requests in both forms), also in a `change`'s payload; the change log keeps the given form. Applied column by column in the column store. Errors: length mismatch, non-list columns or ids, other members, a reserved key (named with the first id). No columnar `unset`. `columnarSet(rows)` in `@arqlet/engine-client/session.js` and `arqlet`, `PayloadChange` typed (`ColumnarSet`, `PayloadRows`). Measured (loaded M3, release, five properties on every node): 100k nodes 8.6 MB and 150 ms become 4.6 MB and 46 ms natively; 1M nodes 87.5 MB and 1.60 s become 47.5 MB and 0.58 s (`benchmarks/results/columnar-payload-20261205.md`). Requests in the object form are unchanged.

- **Lens views share the graph; reads, focus and depth on a lens view (#376, #356; provisional).** The overview hierarchy of a session or lens view no longer holds a copy of the graph's nodes with its groups: it holds the groups, the references and the positions of the resolved edges, its ids name the source's nodes by index
  (`arqlet_layout::overview::Ids`), its key holds a digest of the groups, and the last places are numbers instead of a JSON value. A laid-out lens view costs a third of the source instead of all of it (Apple M3, loaded, `benchmarks/results/lenses-shared-20261205.md`: 100k nodes 119, 97 and 101 MB
  become 40, 30 and 40 MB beside a 108 MB source; 500k nodes 593, 478 and 500 MB become 195, 142 and 197 MB beside 530 MB; first-overview times unchanged within the noise). Answers are unchanged (test `lens_views::` compares with sessions byte for byte, with edge data, a bus line and weights); the
  memory estimate of a session now counts the hierarchy. A lens view answers `find` and `details` in the lens's terms (groups are clusters, `parents` the lens's containers, `shownAs` the item itself, `bounds` its disc) and its `query` is answered by the source at its revision (`answeredBy: "source"`); `view.find`, `view.details`, `view.query` in
  `@arqlet/node`, the worker and the WASM client, typed. `openView({lens, carryFrom: viewId, overview: {focus}})` opens a lens view that continues from another lens view's places (the answer of a session switching with `focus`, byte for byte); `focus` and `depth` of an `overview` request are state of the lens view (descriptor and
  snapshot fields `focus` and `depth`; a descriptor with a focus can be opened again; `depth` cuts later requests too; `null` clears). The hierarchy key of an older snapshot is read in the new form. Open: multiple membership as reference edges (#376 item 1), a per-lens cache by source revision, the drawing text a lens view keeps for its snapshot.

- **Scene aggregates and child counts: no ordered set of every source parent (#262, step 3, second part).** `build_scene` looks the scene's own ids up among the source's parents (runs of one parent are
  skipped) instead of collecting all of them into a sorted set, and `count_children` counts runs of one parent before touching its ordered map. Same answers; no API change. Measured at 100k, 500k and 1M nodes with the baseline and the profile of what is left
  (the layout's own maps first): `benchmarks/results/interned-ids-20261205.md`; the minima are 0 to 10 % lower at 500k and 1M, the medians are drowned by the load, so no speedup is claimed.

- **Cypher writes, step 1: the operation `queryWrite` (ADR 0039, proposed; provisional; #357).** With the runtime's cargo feature `query` (the engine
  build that has `query`): `CREATE` of nodes and relationships, `SET n.key = value` and `DELETE`/`DETACH DELETE` become one change (`patch` and `payload`), answered with Cypher's counters. Without `apply`
  nothing changes: the host commits the change and applies it with `change` and `expectedSequence` (on a shared source `expectedSourceRevision`); a stale token is refused. With
  `apply: true` the change is applied in the same call, as one revision and one change-log entry, all or nothing. Created ids are the pattern's `id`, else `{idPrefix}-n{k}` and `-e{k}` (`idPrefix` defaults to
  `w{sequence}`); the content of deleted elements goes in the same change; `maxWrites` (default 10 000, not measured) bounds a query. `MERGE`, `REMOVE`, `FOREACH`, writes inside `CALL`, `UNION`, `LOAD CSV`, `WITH`
  or `RETURN` after a write, `SET n:Label` and several labels are refused by name. `session.queryWrite(text, init)` in `@arqlet/engine-client`. Not in the query-only module and `@arqlet/query`.
  New public items (provisional): `arqlet_query::write` (`Change`, `WritePlan`, `build_change`, `DEFAULT_MAX_WRITES`), `arqlet_query_cypher::{lower_write, run_write}`, `arqlet_query_model::change_to_json`,
  `arqlet_query_json::{write, write_indexed, ...}`, `arqlet_runtime::query::{write_on, write_cached, write_response}`, the `Request::QueryWrite` variant. No default output changes.

- **`localToggle`: routes the router drew step aside where they share a line (ADR 0037, third measurement; provisional).** The routes left to the router when a channel has no free track (it knows no other route) are
  moved by whole tracks (segment, corner or jog) when they share a line with another route; no new shared line, hug, node hit or box traversal is accepted. No change to the default import or the full layout. Measured
  (`benchmarks/results/local-toggle-default-20261204.md`, loaded M3): no toggle adds a shared pair that the drawing before or the fresh layout lacks; local share 94 to 97 % (2k to 3k), 65 to 94 % (12k, 24k; everything open 65 %), so
  `localToggle` stays off.

- **`separateContainers`: every container laid out on its own, bottom-up and in parallel (ADR 0038, proposed; provisional, opt-in, default unchanged).** New options, all omitted at their defaults: `separateContainers`
  (an import lays out each container from its children with one port per edge across the border, the containers of a level as independent jobs on `parallel_map`, serial on WASM; the drawing is identical for any thread
  count), `crossingEdges` (`lifted`, `individual`, `bundled`, `auto`; unset: as before) with `bundleFrom` (default 4), and `carryToggle` (with `localToggle` and `bundled`/`auto`, a container whose only change is one child's size
  is pushed, not laid out again). Layered views of one axis only; everything else (mixed axes, buses, pins, ports, rows, labels, lifted edges, memberships, a patch) lays out as a whole with a line in `layoutDiagnostics`.
  Measured (`benchmarks/results/separate-containers-20261203.md`, Apple M3, shared and loaded, minimum of runs, synthetic package/dir/file/symbol graphs of 3k to 24k nodes and the 15 views): `individual` against the default has bends +3 %
  and crossings +2 % to +7 % with dependencies between packages (round 5; +11 % crossings at 3k on the random form), 0 line-node hits, complete edges, identical for 1 and 8 threads, but 1 to 26 route pairs share a line
  segment (0 at 3k); `bundled` is 3.9x to 4.0x faster than the whole layout on 8 threads with dependencies (2.5x to 2.9x with random edges) with bends +53 % to +64 %, so it does not pass the quality gate; with `localToggle` 744 of 744 toggles
  were local, and `carryToggle` took a toggle at 12k from 93 ms to 29 ms (collapsed; the carried drawing is gated by quality, not by bytes). Not a factor ten, not an idle-machine result, one synthetic form. The layout of hints now applies a chain
  of `after` hints in chain order (before: in the order of the ids; no default view has hints). Default fingerprints (15 views, release, threads 1 and 4): identical to `fingerprints-20261202-default-0.13.0.jsonl`; `tools/platform-parity.mjs` has two
  `separateContainers` imports (native equals WASM).

- **Several lenses of one graph open at once as views over a source, a snapshot per lens view (#430, #366 step 3; provisional, opt-in).** A source holds named lenses
  (`openSource(graph, {lenses})`, `source.setLenses({name: lens | null})`, ADR 0034) and `source.openView({lens: name, overview?})` opens one lens view per lens: a view whose drawing is that lens's overview on the source's whole
  graph, sharing the graph with the source and every other view (the overview session holds the source's `Arc`, no copy). `view.overview(request)` answers, byte for byte, what a session given the same graph, `lenses` and `lens`
  answers to the same requests (plus `sourceRevision`); opening another lens lays out only that view, and the open views each keep their own drawing, so there is no switch to pay for (a session pays a new overview).
  `view.exportLens()` is a lean snapshot that names the source (`id`, `origin`: the digest of the graph it was opened with, `digest`, `revision`) and holds the descriptor, the lens definition, the overview's state and the drawing;
  `source.openView({snapshot})` restores exactly what was exported (not a drawing made again from the descriptor: a snapshot carries the drawing, the descriptor a fresh one), on a source of the same revision; a snapshot of an older revision
  is restored behind and catches up (the next `overview` carries the new graph, from the places with `start: {carry: true}`); a snapshot ahead of the source, of another id or origin, of the same revision but another graph, or whose
  lens name has another definition here is refused with the reason, never silently. `source.exportLenses({full: true})` and `engine.openSource(null, {lensSet})` carry the graph for a host without a shared source (the split deployment); the layered
  session snapshot (`export`, `load`) is unchanged. A write leaves lens views behind; `layoutOn: 'write'` lays them out after the write. The descriptor of a lens view has `lens`, `lensKey` and `overview` and no `limit`. A lens view has no
  layered drawing (`scene`, `toggle`, a view's `query` are refused with that reason). Through `@arqlet/node`, the WASM engine and its worker (typed in `wasm-client.d.ts`); no new FFI function and no contract type changed. Defaults, default answers and fingerprints are unchanged.
  Measured (synthetic, a heavily loaded M3, `benchmarks/results/lenses-as-views-20261204.md`): at 100k nodes an idle lens view holds nothing, a laid-out one 97 to 119 MB (the hierarchy is a copy of the graph with groups: the extra lens view costs about the source, a session
  234 MB), the first overview of a lens view is what a session pays (6.7 to 15 s), the lean snapshot is 16 to 25 MB (exported in 0.3 to 0.4 s, imported in 0.5 s), the full set of three views 94 MB (3.2 s to open). Not built: a per-lens cache keyed by the source revision (#376), the focus and cut depth as view state
  (#356), `query`, `details` and `find` on a lens view, a hierarchy that shares the graph.

- **`localToggle`: carried and new routes no longer share lines (ADR 0037, second measurement; provisional).** A local toggle checks the routes of the areas it moved for shared line segments and builds the
  routes that share one again around the others; what it cannot separate declines. The cause was a push map that is not one to one (carried routes onto each other) and a repair that knows no other route.
  Views below `liftEdgesFrom` liftable edges (edges between non-siblings; every resolved edge in a view that derives its groups,
  such as communities) take the full layout in a toggle. Behaviour change for existing `localToggle` users: such small views no
  longer toggle locally. Measured (`benchmarks/results/local-toggle-default-20261204.md`, loaded M3): route pairs on a shared line
  in local toggles 0 of 57 (12k/24k, before 55 of 78), 37 of 466 (2k to 3k, before 261 of 498); local share 58 to 81 % at 12k/24k, so the default stays off. Default imports and fingerprints unchanged.

- **Acceptance of `localToggle` as the default: measured, gate failed, default unchanged (ADR 0037, proposed; provisional).** New options `liftEdges: "auto"` with `liftEdgesFrom` (default 1000):
  the import lifts the edges when the source graph has at least that many edges between non-siblings and draws them individually below, and stores the answer; `true`/`false` and the unset default are unchanged.
  `localToggleStrict` (off) declines a local toggle whose result has more route pairs on a shared line. The measurement (`benchmarks/results/local-toggle-default-20261204.md`, loaded M3, single runs)
  found local results with shared line segments in 232 of 664 (small views), 261 of 498 (2k to 3k) and 55 of 78 (12k, 24k) toggles, and bends above the fresh layout in small views, so `localToggle` stays off;
  the default imports and fingerprints are unchanged. Harnesses `toggle_declines` and `toggle_default` (`crates/runtime/examples`).

- **Layout on demand for views over a source, and the source's staging shared by its views (#366, step 2; provisional).** A write to a source never lays a view out; it was
  already so (each view caught up on the first request that reached it, the writes behind as one catch-up), and now it is an option with names. `source.openView({limit, layoutOn})`
  (also in `openView` requests, `cache` requests and the descriptor, where it is left out for the default): `'request'` (default, unchanged), `'write'` (the write catches the views up, its answer lists them in
  `laidOut`) and `'draw'` (only a request that needs the drawing does: a `query` is answered by the source from the new graph and `memory` by the view, both with `behind: true`, `viewRevision`, `sourceRevision`).
  A `scene` request with `ifBehind: 'answer'` gives a view that is behind its old drawing marked as behind, catching nothing up (the host draws it while a `layout` request lays the view out). A view never answers
  with its old drawing unless the request says so. The source's writer stages every patch on the whole graph anyway; the source now keeps that with the write and the views that catch up by patch take it instead
  of staging themselves (`caughtUp.sharedStagings`; older stagings are kept while their graphs fit 400 000 nodes, counted in the source's weight); `PATCH_MAX_STAGED` counts only the patches a view stages itself.
  `openSource(graph, {sharedStaging: false})` turns the sharing off. Drawings are identical with and without sharing; the default's answers, fingerprints and parity are unchanged. Measured (synthetic, a loaded M3,
  `benchmarks/results/view-layout-on-demand-20261204.md`): four open views, eight writes, 7 to 8 s eager against 0.9 s on demand at 10k nodes; the shared staging itself is inside the noise of the measurement (at most 3 to 7 % at 100k, two repetitions), its effect is the bound.
- **A view catches up with its source by patch instead of a redraw (#366, step 1; provisional, behind `catchUp: "patch"`).** `source.openView({limit, catchUp: 'patch'})`
  (also in `openView` requests, `cache` requests and the descriptor, where it is left out for the default `'redraw'`): after a write to the source that
  changed the graph, the view applies the patches of the writes to its own drawing with the session's patch path (the same code and options; several
  writes behind are laid out once) instead of drawing again from its state. The source keeps the patches of its last 64 writes (8 MiB) for this. A write
  that changes nothing the view shows (no removed or changed node or edge of its selection, no added edge between its nodes, no node added while the
  view is at its limit) costs no layout, however many writes are behind (not in a view that abstracts or has bus lines, whose layout is pending,
  or behind writes the source no longer holds). The answer names the path: `caughtUp.catchUp` is `"none"`, `"patch"` or `"redraw"`, with a `reason` for a redraw
  and for `"none"`, `patches` and `layout` for a patch. The patch-or-redraw rule (#234), deterministic and the same on every platform: a redraw when the view's
  layout is pending; the source no longer holds the writes; more than 16 writes behind, or writes times source nodes above 300 000 (each patch is staged on
  the whole graph); the view was patched 32 revisions since it was drawn; the view abstracts or has bus lines; the view has edits and a write removes or changes
  nodes of its selection; the writes change more than a twentieth of the view; the patch path refuses; or the patched drawing has more hard violations than
  the one before or more than half again its crossings or bends (measured with the shared metric). The default stays `'redraw'` and every default output,
  answer apart from the added `caughtUp.catchUp`, and fingerprint is unchanged. Measured (synthetic code graphs, release build, a heavily loaded M3): one small
  write at 10k nodes, 250 ms against 313 ms for the redraw, at 100k 430 to 505 ms against 674 to 726 ms; a write outside the view 0.1 ms and 0.2 ms against 316 ms
  and 721 ms; eight writes at 100k are redrawn by the rule (patching them cost as much). The patched drawing is valid but not as good as a redraw
  on layered views: 13 to 15 % more crossings, the same bends, and the engine's `incrementalPatch` declines on a layered area, so the option is off by
  default (`benchmarks/results/view-catchup-patch-20261204.md`). A view patched this way is not what a fresh draw of its descriptor gives. The fix of the graph address is its own entry below (#432).
- **Fixed: a view could stay on the old graph after two writes in a row (provisional views, #366).** A view over a shared source told whether the graph had
  changed by the address of the graph's object; once the first graph is freed, the next can take its address, so a view could take a changed graph for the
  unchanged one and keep its drawing (the selection cache of the source had the same key). The source now counts the writes that changed the graph
  (`graph_version`) and the view and the selection cache compare that counter. The default views were affected too (no option involved); no output
  changes otherwise.
- **Query: `shortestPath`, `allShortestPaths` and path variables (#427, part of #313; provisional).** `MATCH p = shortestPath((a)-[:T*..n]->(b))`
  and `allShortestPaths(...)` (also `ANY SHORTEST`, `ALL SHORTEST`, `SHORTEST 1`, `SHORTEST 1 GROUPS`) are a new plan operator: a breadth-first
  search from the start node with parent pointers (all parents of a level for the all-paths form), over the edge types, the direction (out, in,
  both) and the `{key: value}` filters of the relationship, with a maximum and a minimum of 0 or 1; both end nodes are matched first, by their
  label and properties or as bound, and the search stops at the level of the end node, so the work follows the search and not the graph. Among
  equal paths `shortestPath` takes the one that follows the first parent (the first edge in the store's order) at every node, and
  `allShortestPaths` gives every path of the minimal length, ordered by the parents of the end node, then of theirs, back to the start: the
  same on every platform and thread count. Deviations: no path gives no row; a start equal to the end gives no row unless the minimum is 0
  (Neo4j gives none); a minimum above 1, several relationships, other parts in the same pattern, `ANY k` and `SHORTEST k` for k above 1, and
  any of them inside `EXISTS` are refused (`unsupported`); a `WHERE` filters the paths found, it does not enter the search (Neo4j pushes some
  predicates in). Path variables: `p = (a)-[r:T*1..3]->(b)` for a pattern of one relationship (also `p = shortestPath(...)`), with `nodes(p)`,
  `relationships(p)` (`rels(p)`) and `length(p)`; a path is a value that can be returned, compared, sorted and counted `DISTINCT`, and is
  `{"path": {"nodes": [{"node": id}, …], "relationships": [{"edge": id}, …]}}` in the answer, in the order the pattern is written (also when
  the pattern is walked from its right end). The budget, `overBudget`-free limit errors, cancel and `steps` are those of the other operators
  (a run out of budget is a limit error, not a cut list); `EXPLAIN` names the operator ("shortest path (breadth-first, parents; …)"). Oracle:
  36 `path-*` cases (an independent level-by-level enumeration; `RETURN p` is compared by the store's node and edge indices) and `MIN_PASSING`
  317; property tests against a brute-force reference over 40 random graphs with cycles, loops and parallel edges
  (`crates/query-cypher/tests/shortest.rs`); shape matrix block C (624 cells, `benchmarks/results/query-shape-matrix-20261203.md`).
  `length` is a function of paths only: `length(n.name)` is now a runtime error (it was refused at lowering as an unknown function, so it raised no error on an empty match). The unbounded `*` of a shortest path stops with the walk's hop-limit error when the search would need more than `max_hops` (64) edges. Not built: a bidirectional search, one search for all ends when the end is not fixed (it costs a search per end node; fix the end by id), the
  partial answer for a cut search.
- **Property tests with an in-house harness (#385, step 3 of #411; test only, provisional).** New crate `arqlet-testkit` (`publish = false`, no dependency): seeded xorshift draws recorded on a tape, shrinking of a failing case by removing and halving draws (no shrinker per type), fixed seeds per property name in CI, `ARQLET_PROPTEST_CASES` / `ARQLET_PROPTEST_SEED` for more. Properties: query (fast plan equals path walk, a larger budget never gives fewer rows, work of a breadth-first plan within a constant times the graph it touches, a `LIMIT` without `ORDER BY` is a prefix), `PreparedRoutes::sharing_pairs`, the `fixed_tracks` sweep and the node grid of `labels.rs` against their all-pairs tests (with `-0.0`, zero-length segments, NaN, infinities, huge outlines), and the view cache (normalized keys, leases never shortened, copy on write). Found and fixed: `OutlineGrid::near` bounded a segment with a NaN end by its other end and did not offer an outline the full test reports as hit (a route with a NaN coordinate only). Found and pinned, not changed: a budget that runs out inside an `EXISTS` makes a larger `maxSteps` fail where a smaller one answered a cut; the descriptor normalizes only adjacent edits, so commuting non-adjacent edits reach two keys of one state.
- **`trace` answers from the kept structures, lists its path from start to end (#407); a cold read no longer holds the session's write lock for its query (#408; provisional).**
  `trace` searched over the whole graph on every call (an id map, edge lists and distance arrays of the graph's size, and the
  view map built again): 140 to 415 ms for one hop or many on 200k nodes. It now runs over the edge rows of the session's query
  index and maps onto the kept view data, as `neighbourhood` and `details` do (#352): 0.3 ms for one hop and 3.7 ms for 1999 hops;
  the cost follows the search. Budget (`maxSteps`, `overBudget`), cancel and the bus-line rule are those of the whole-graph path
  (same steps, same cut; twin tests over random sessions). `trace` is also a shared read (parallel on a native session, in views).
  **Answer change (a fix):** `nodes` and `edges` of a trace were in the graph's order; they now come along the path, from `from`
  (by hops, ties in the graph's order), also when `reversed` (no path from `from` to `to`: the way back, listed from `from` to `to`
  as well, its edges against their direction). `reversed` keeps its meaning. #408: the first read of a kind after a change found a
  structure of the query store missing and ran completely (builds, query, serialization of the answer) under the write lock, so
  every small read waited for it (115 ms for an id list of 202k rows against 54 ms for a count). The builds now run under the write
  lock alone (`EngineSession::prepare_read`) and the read, with its answer text, under the read lock; the first small call still waits
  for the builds, the others go on (1150 small calls during the slow read, p50 0.1 ms). A property index a query builds for itself
  stays exclusive once; views (`view_run`) are unchanged. Steady state unchanged (it never waited). Measurements and machine:
  `benchmarks/results/reads-407-408-20261203.md`.

- **Query: end-node properties, the edges of a reach set and `EXISTS` over many starts leave the path walk (#411 step 4 batch 2, #414, #404, #415; provisional).**
  (1) A `DISTINCT` projection of any expression that does not read the list of edges (properties of the end node) and an aggregation
  grouped by one go breadth first (`RETURN b.kind, count(DISTINCT b)`, `RETURN DISTINCT b.score`). Equal values of different kinds
  (`1` and `1.0`) in one group would make the value kept depend on the order of the rows: the run notes such a merge and the query runs
  again on the walk (the `steps` of both runs are counted; only data that mixes the two kinds pays). (2) `UNWIND r AS e` over a
  variable-length step of `min` 0 or 1 with a free end node, followed by `DISTINCT` or `count(DISTINCT)` of `e`, gives one row per edge
  seen within the depth (exactly the edges of the edge-unique paths); `min >= 2` and an end node with a label, property or binding stay on
  the walk. (3) An `EXISTS` with one variable-length step of `min` 0 or 1 and constant conditions switches, once its per-start searches
  have cost more than one search from the targets (the store's nodes and edges, in steps, so deterministic), to one reverse multi-source
  search that answers every later start node that is not a target itself. `min >= 2` stays on the walk everywhere (#313 is not part of this
  change). `EXPLAIN` names each new path and its fallback. Rows are identical to the walk in every cell of the shape matrix that answers
  both before and after; the unbounded `*` now answers (as for the nodes) where the walk raised the hop limit. Shape matrix before and
  after: `benchmarks/results/query-shape-matrix-20261203.md` (batch 2). Oracle: 26 new supported cases (`min2-*` check the walk,
  `prop-*`, `edges-*`, `reachx-*`), `MIN_PASSING` 284.

- **Quadratic lookups in the layout pipeline removed, output byte-identical.** The linear searches of `Graph::nearest` and
  `routing_constraint` with nothing declared, the all-pairs track conflict check (now a sweep over segment ranges), the per-area
  walks over all edges and nodes in `place`, `area_ranks` and `plan_port_offsets` (`GraphIndex` has a depth-first order, incident
  edges and self-loop counts), the scans of plan ranks per edge in `plan_ends` and `port_keys` (`PlanMembers`), and the per-node
  scans of the organic and tree area checks. Synthetic import (package > dir > file > symbol), minimum of runs on a loaded M3:
  layout 11.9 s to 6.3 s at 11 781 nodes, 54 s to 21 s at 23 793 (exponent over 1.4k to 24k 1.74 to 1.46; port resolution 1.89
  to 1.23, track conflict check 1.98 to 1.08); patch with stableOrder and fixedBlocks at 12k 8.8 s to 6.2 s. Fingerprints: the
  15 views identical to `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4, identical to the base build under
  `loopSpace: false`, the stacked and the channels-by-demand options; snapshot hash of the synthetic imports identical; native
  and WASM identical (`platform-parity.mjs`). Still superlinear (exponent 1.3 to 1.8, nothing dominant): constructive completion,
  ordering sweeps, string-keyed maps. `Graph::nearest` with declared constraints still scans. Results:
  `benchmarks/results/quadratic-hunt-20261203.md`.
- **Query: index seeks count what they read, `LIMIT` without `ORDER BY` stops early, `count` of all edges from the store (#411 step 4, #416, #413, #417; provisional).**
  (1) Equality, range, `STARTS WITH` and `IN` seeks, label scans, the ordered index page and label counts charge one step for the lookup and
  one for each candidate or entry they read (as the id seek since #390), no longer the steps of the scan they replace. `maxSteps`, the
  `steps` of a `plan: true` answer and a step-limit error therefore change for these forms: a query that ran into the work budget on a
  graph with more nodes than `maxSteps` can now answer, the step count in a row-limit error differs, and an `overBudget: "answer"` answer may
  be complete where it was cut. Rows, their order and the row limit are the scan's. (2) A `LIMIT` (with or without `SKIP`) that follows only
  scans, expansions (also variable-length), filters, `UNWIND`, projections and `DISTINCT` stops the work once `skip + limit` rows exist: the
  operations before it run for a prefix first (each scan and expansion stops at a cap that starts at `max(8, 2 * (skip + limit))` and grows
  by four until the prefix is enough), so the answer is the first rows of the run without `LIMIT`, in its order, and the work that was not
  needed (and the errors it would have met, such as the step or hop limit) is gone. Not across a sort, an aggregation, `OPTIONAL MATCH` or
  `UNION`, and not in `overBudget` runs. (3) `MATCH ()-[r]->() RETURN count(*)` (also `<-`, `count(r)`, `count(a)`, `count(b)`; no type, label,
  property or `WHERE`) is the store's edge count, one step. `EXPLAIN` names the new paths (`EdgeCount`, `first-k` on the `Limit` line).
  Defaults without `plan` are unchanged in content; the steps, and so where a budget stops a query, are the intended change. Shape matrix
  before and after (same machine, rows identical in every cell, no cell with more steps, 84 cells that ended in a limit now answer):
  `benchmarks/results/query-shape-matrix-20261203.md`. Oracle: 12 new supported cases (`lim-*`, `edge-*`), `MIN_PASSING` 258.

- **Query: the plan as text, `EXPLAIN`, and a shape matrix (#411 steps 1 and 2, #313; provisional).** `EXPLAIN <query>` (or `explain: true`)
  answers with the plan and runs nothing; `plan: true` runs the query and adds `plan` and `steps` (the steps of work the run counted:
  deterministic, the measure `maxSteps` limits) to the answer. The plan is text, one operator per line, indented by nesting (`OPTIONAL
  MATCH`, `UNION` branches, `EXISTS`), from `arqlet_query::explain`: for a node scan the seek it takes (`id seek`, `property-index seek`,
  `range seek`, `STARTS WITH seek`, `label index scan`, `full scan`), for `ORDER BY ... LIMIT` the `OrderedIndexPage`, the `top-k heap` or
  the plain sort, for counts `LabelCounts`, and for each variable-length step `breadth-first reach` or `path walk (edge-unique DFS)` with the
  reason it stayed on the walk (`min >= 2`, a bound or returned list of edges, a filter or projection that reads it, a non-id projection,
  an `ORDER BY` that does not cover the columns, ...), from the very decision the executor takes. The text depends on the plan, the
  constants and what the store can seek, never on the machine. Through `arqlet-query-json`, the operation `query`, `@arqlet/query` and
  `@arqlet/engine-client` (typed). Without these fields the answer is byte-identical; `PROFILE` stays unsupported. The text follows the executor's context: the main pipeline and `UNION` branches take seeks and breadth-first steps, `OPTIONAL MATCH` scans without a fused `WHERE` and never goes breadth first, `EXISTS` has its own decision. `explain` reads no candidates: it asks the new `GraphStore::can_seek(SeekProbe)` (default: the seek method itself; `ModelStore` and the session's content answer from their indexes without building or copying anything). `EXPLAIN` is found by its first word (no extra parse). New public
  functions `arqlet_query::explain`, `arqlet_query::execute_counted`, `arqlet_query_cypher::split_explain`, trait method `GraphStore::can_seek`, `PayloadSource::node_seek_possible`. The shape matrix (every
  traversal shape and 39 other shapes over tree, sparse, hub and chain graphs at 10 000 and 200 000 nodes; plan, steps, rows, time, error
  per cell) is the ignored test `crates/runtime/tests/query_shape_matrix.rs`; results and the gaps they show:
  `benchmarks/results/query-shape-matrix-20261203.md`.

- **The second routing of routes in conflict no longer tests all pairs of routes or decorates three times (#257, option b; output
  byte-identical).** `reroute` found the routes to route again by testing every pair of routes (`PreparedRoutes::sharing_pairs`
  now sorts the segments by their line and tests only routes with a segment on the same line), built the port context of the
  whole graph where it was not used, and the result was decorated again before and after `finish` where nothing had changed;
  `route_node_conflicts` now tests per route only the outlines near its segments. Fingerprints: the 15 views identical to
  `fingerprints-20261202-default-0.13.0.jsonl` at threads 1 and 4, and identical to the base revision under `loopSpace: false`
  and under the channels-by-demand options. Synthetic patch (node and edge in a file) on a loaded M3, minimum of runs: 3000
  nodes fixed patch 888 to 789 ms, 12 000 nodes 9889 to 9029 ms (the second routing still takes about 1 s there; the port
  resolution of `finish_routes` and the legacy improvement are not local yet). Results: `benchmarks/results/reroute-local-257-20261203.md`.
- **Query: the breadth-first plan without `ORDER BY`, partial answers after the expansion (#405, #406; provisional).** `RETURN DISTINCT
  id(b)` (also `b.id`, `elementId(b)`, the end node itself, other plain slots; `Skip`, `Limit`, `count`/`collect` of them may follow) over a
  variable-length step of `min` 0 or 1 now goes breadth first without a sort, as with `ORDER BY`: the spelling no longer decides between an
  answer and the step or row limit. The row order without `ORDER BY` is the search's (input row, distance from the start, order of the
  edges): deterministic, identical on native, WASM and for any thread count, but no longer the walk's order (the language leaves it open).
  `min` 2 and more, properties other than the id, and a bound list of edges keep the walk. With `overBudget: "answer"`, a budget that runs
  out after the first expansion (sort, `DISTINCT`, aggregation) answers with the longest prefix of the expansion's rows (in the order it
  produced them) whose rest of the query fits `3 * maxSteps` in all (`2 * maxSteps` more after a complete expansion), with `truncated: true`,
  instead of the step-limit error. An answer that is complete but only finished with the extended allowance is not truncated: it
  has `truncated: false` and `exceededBudget: true` (only then present; typed in `@arqlet/query` and `@arqlet/engine-client`); a larger budget never gives fewer rows (test over many budgets). The default without `overBudget`
  is unchanged. Oracle: seven cases (`reach-01` to `reach-07`), `MIN_PASSING` 239 to 246. Measurement:
  `benchmarks/results/query-reach-unsorted-late-budget-20261203.md`.
- A source answers a `query` without a view (#366; provisional): `SharedViewStore::source_read` / `Source::read`, the protocol request
  `sourceRead` (`{source, request: {op: 'query', ...}}`), `source.read(request)` in `@arqlet/node` (native `sourceRead`, ordered after the
  writes before it, reads run together), in the WASM engine (`lw_source_read`) and typed in `@arqlet/engine-client`; the playground backend
  passes it (`query` only). Answers carry `sourceRevision`; no view is opened or drawn. Other reads and every edit stay with views.
- A view controller on a source-cache entry (#381; provisional): `cache.view(sourceId, {controller})` in `@arqlet/engine-client` pins the entry
  until `release()`, gives the controller a session facade that takes the source's lock per call (no refresh by itself) and
  `resolveDemand` by default, and `refresh()` brings the source to the latest revision and hands the snapshot to the controller. No more
  holding a session outside `use` or nesting `resolve` in it. `loadProperties` has no history: documented (an older revision shows as a
  properties error until `refresh()`). Defaults and layout unchanged.
- Sources, views and the view cache as protocol requests (#396; provisional): `openSource`, `sourceRun`, `closeSource`, `openView`,
  `viewRun`, `closeView`, `viewCache`, `cacheStats`, `cacheSweep`, `views` (`SharedViewStore::dispatch`, `shared_views::ops`), run by
  the session process (`layout-command --sessions`), the WASM engine's `lw_run`, `@arqlet/node`'s `run` and the playground backend
  (`POST /api/views`, keys instead of handles, lease time from the backend's clock). Answers equal the store's methods; `ViewOpRequest`
  typed by hand in `@arqlet/engine-client`. Defaults and existing requests unchanged.
- View cache with leases and catch-up on a new source revision (#368, ADR 0033 step 4; provisional): `SharedViewStore::cache_request`
  (`lw_cache_run` in the WASM engine) keeps views by (source revision, `viewKey`), hands out a held view read-only, runs an edit on a
  copy made from the held drawing, normalizes edits in the descriptor (the same state has one key), leases a private view for a
  time to live the host's clock extends, and catches a view on an older revision up (never answered as current). Example host
  `examples/view-cache/` (stateless HTTP, `QUERY` and `POST`). Defaults unchanged. Measurement:
  `benchmarks/results/view-cache-368-20261203.md`. `source.cache(request)` in `@arqlet/node` (native `cacheRun`, with the WASM
  fallback), in the WASM engine and its worker, typed in `@arqlet/engine-client`; the example host runs on `@arqlet/node`.
- The descriptor reduces edits that cancel (`toggle` of a node twice, `direction` of the same container twice), so the `viewKey` of a view with such an edit pair
  changes; views without edits keep theirs (reference fingerprints unchanged: 15 views identical).

### Upgrading from 0.13

- **The engine version is `0.14.0`**: a snapshot from an earlier engine is refused by every operation that edits it (the same
  rule as in each release since 0.5), so import the graph again; a host that stores snapshots re-imports or re-lays them out.
  Default layouts of the reference views are unchanged (metadata only, see above).
- **`localToggleAuto` is on by default (#440, ADR 0037).** In views that lift their edges (`levelOfDetail`, `communities`) a
  toggle or reveal tries the local path where the estimated full layout of the new view is 200 ms to 2.2 s, so its result is
  quality-gated but not byte-equal to the full layout. A snapshot stored before has no field and gets `true`, so toggles and
  reveals of restored snapshots may be local too. Opt out with `localToggleAuto: false` (kept in serialized options; the
  default `true` is omitted). Imports are unchanged.
- **`detail: "auto"` and `edgesBindCommunities` choose differently.** The estimate is recalibrated (`21 µs · B + 0.84 µs ·
  R^1.81`, was `30 µs · B + 1 µs · R^1.81`; model: `detail::estimate_us`), and a cluster whose links alone exceed the `edges`
  budget is divided again into communities (new provisional option `communityLinks`, set by the search and kept in the
  snapshot, with `auto` also in `detailChosen.communityLinks`). The views, boxes and routes of 100k, 500k, 700k and 1M sources
  change (for example `synthetic:100000` `auto` 321 boxes and 1,011 routes, was 221 and 913; 1M 301 boxes and 1,037 routes,
  was 5 and 10), and the `detail` report of a snapshot says so. A snapshot of a view chosen before is refused with the engine
  version; import again.
- **New snapshot and option fields (all provisional, omitted at their defaults).** Options `localToggleAuto`, `localPatch`,
  `communityLinks`, `detail`, `detailTargetMs`, `edgesBindCommunities`, `separateContainers`, `localToggle` and its siblings
  (`localToggleWiden`, `localToggleStrict`, `carryToggle`), `liftEdges: "auto"` with `liftEdgesFrom`; `Snapshot.detail`,
  `lensDef` beside `lens` and `lensKey` in a lens view's descriptor and snapshot (`source.openView({lens, lensDef})`), and the
  stored placement of the drawing used by the local paths. Requests, descriptors, `viewKey`s and snapshots without them are
  byte-identical to 0.13.
- **Smaller work budget for `localToggle` and a small-view rule.** Views below `liftEdgesFrom` liftable edges take the full
  layout in a toggle, and the work budget of a local toggle is deterministic (600 million steps plus 50 000 per route); a
  toggle past it declines and lays the view out in full.
- **New errors.** `{op: "index", keys}` is refused, changing nothing, for a bad shape, an empty, over-long (256 bytes) or
  model key (`id`, `kind`, ...), a duplicate, more than 64 entries, edge properties, a key no node has, a column of mixed types,
  a session that loads its content on demand, or more than 20 000 000 nodes times keys; the stateless `dispatch`, a source and
  a view refuse the operation. A `lensDef` that is no lens, does not match `lensKey`, or comes without a lens name is refused.
  `length(n.name)` (a non-path) is a runtime error, and the unbounded `*` of a shortest path stops with the hop-limit error at
  64 edges.
- **Query step counts and answers.** Index seeks count the candidates they read, `LIMIT` without `ORDER BY` stops early, and a
  `DISTINCT` or grouped aggregation over properties of the end node, and a variable-length step without `ORDER BY`, go breadth
  first (`EXPLAIN` shows the plan); a `maxSteps` fitted to the old counts is now more than enough and the text
  of a work-budget error names another number. Rows without an order the language fixes may come in another (deterministic)
  order. The content estimate of `change` is recalibrated (`CONTENT_PER_PAYLOAD_BYTE` 16.0 to 3.5, estimate model version 3):
  estimates are lower, so a limit fitted to the old numbers admits more.
- **Rust types.** `ViewStructure` has the new field `cache: Option<Arc<PatchCache>>` and `PatchCache` carries the last
  `Projection` (new, provisional, in `arqlet-model`), so a struct literal needs `..Default::default()` or the new field;
  `ModelIndex::apply_appended` (`arqlet-query-model`) is new and follows an append by sizes; `LayoutOptions` has the new fields listed above (`lift_edges` is `Option<LiftEdges>`, was `Option<bool>`; a struct literal needs `..Default::default()`); `Snapshot`
  has `detail`, `placement_boxes`, `placement_plans`, `port_offsets`, `lane_offsets`, `lanes` and `separate_cache`. A patch
  that only adds edits the session's source graph in place; a graph that something else holds (a clone, a mark, a `Weak`) takes
  the old path.

### Known limitations

- `localPatch` is off by default (provisional). With it, a patch that adds, moves or resizes nodes, or touches buses and hubs,
  is declined and laid out in full (`Local patch declined: REASON`); declines of edge writes remain (a new route that runs
  through a container's box, the end that is not an ancestor, "N of M routes had to be repaired"; 66 to 85 % of writes were
  local or kept in the measured chains, `benchmarks/results/local-patch-plain-20261207.md`, #480).
- Removals, moves and `changeEdges` still take the old path of the write in place (#477, #249); only additions are edited where
  they stand.
- `localToggleAuto` tries the local path only in views that lift their edges and only for estimates of 200 ms to 2.2 s; larger
  views take the full layout, and a change to a large layered view lays the whole view out again (#257).
- `shape` and `direction` lay out at once, even in `layoutMode: "onDemand"`.
- Everything in this release marked provisional (`detail`, `localPatch`, `communityLinks`, `index`, `queryWrite`, lens
  descriptors) may change; figures are from a loaded shared machine and indicative.

## 0.13.0 — 2026-12-02

A release that makes a session a graph cache next to a database. The content of a graph sits in columns with property
indexes, and `query` seeks by id and by range; traversals return ids and can answer partially under a budget; `import` with
`layout: "defer"` keeps the whole graph without drawing it, and `neighbourhood`, `details` and `find` answer from the
structures the session keeps instead of the whole graph (200k nodes: `neighbourhood` 304.5 to 2.3 ms, at 1M 822.4 to 3.5 ms,
`benchmarks/results/reads-352-20261201.md`; a property equality seek at 1M 400.9 ms to 0.02 ms after the first run builds its
index, `content-columns-20261201.md`; a deferred import at 100k nodes 385 ms against 11.6 s with the first layout,
`import-modes-20261201.md`; all on a loaded shared machine, so indicative). A host reloads cheaply with `revisionKey`, reads run
in parallel on a native session (`concurrent-reads-20261201.md`), and `maxSteps`, `overBudget` and a cancel signal bound each
call. The overview answers group ids and `shownBy`, and its lenses take `depth`, an anchored `focus` and multiple membership.
Several views can share one source, with view descriptors and `viewKey` (an extra view at 200k nodes 7.1 MB against 68.2 MB for
an extra session, `views-memory-20261202.md`), and nodes carry properties. Query uses decypher 0.5.0. A Postgres example
(`examples/graph-postgres`) and an end-to-end suite (`tests/e2e`) drive the public packages. Default layouts are unchanged:
against the 0.12.0 file the reference fingerprints (`fingerprints-20261202-default-0.13.0.jsonl`) differ in metadata only; `layerweave-code`, generated from the source and now 2 263 nodes and 5 394 edges, has the same geometry as a release build of v0.12.0 on the same graph.

- **Budget for `trace`; id seeks charge their candidates (#353, #390; provisional).** `trace` takes `maxSteps` and `overBudget`
  as `neighbourhood` does (`@arqlet/node`, the engine-client session with its `.d.ts`, `signal` to cancel): the steps are the edge
  ends of the nodes the searches expand (from the start, then from the end, then back when the first found no path), in a fixed
  order, so a given budget gives the same answer; over it the call fails with `Trace stopped after N steps (the work budget is
  M)`, or with `overBudget: "answer"` answers an empty trace (`found: false`) with `truncated: true` (`false` when the budget was
  enough, also for a graph without a path). Without them the answer is byte-identical; mode `shortest` now stops each search as
  soon as it has what the shortest paths need (the same trace, less work). `arqlet_view::trace_along_bounded` is the typed form.
  The id seeks of the query layer (`MATCH (a {id: $s})`, `WHERE id(a) = $s` and its forms, #322 and #379) no longer charge one step
  per node of the graph for the start scan: they charge one step for the lookup of each input row and one for each candidate
  they yield (one more for each the fused `WHERE` runs for), so `maxSteps` below the node count serves an anchored query (a 6-hop
  query on 50 000 nodes under `maxSteps: 10000`). Rows, their order and the errors are unchanged; property seeks and label scans
  keep the scan's steps. See *Upgrading from 0.12*.

- **View descriptor and `viewKey` (#367; provisional, ADR 0033 step 3).** `view.descriptor()` answers the canonical JSON of a view
  (source id, source revision, the options that differ from the defaults, the edits it accepted: opened and closed containers,
  pinned positions, measured sizes; the lens and selection the host records; what a catch-up dropped) and its content address
  `viewKey`, a portable 64-bit hash (16 hex digits) of the canonical bytes, the same on native and WASM. Every view edit and every
  catch-up answers the new `viewKey`. `source.openView({descriptor})` draws the view again and it answers like the original;
  `openView({viewKey})` alone gives a view of your own drawn from an open view's descriptor, else `{unknown: "view"}` (send the descriptor); a
  descriptor of an older source revision answers `{stale: true, sourceRevision}`. `openSource(graph, {id})` names the source.
  Typed in `@arqlet/engine-client` and `@arqlet/node`; see `docs/adr/0033-addendum-view-descriptor.md`. Leases are #368.

- **Views over a shared source (#366; provisional, ADR 0033 step 2, first slice).** `openSource(graph)` (`@arqlet/node`, the WASM
  engine of `@arqlet/engine-client`, its worker) opens a source: the graph, its read structures (index, tree, row maps,
  property indexes) and its content once, with any number of views (`source.openView({limit, options})`) that hold only their
  own drawing and share the rest by reference. Reads of one view and of different views run at the same time (native);
  `source.write({op: 'patch' | 'payload' | 'change' | 'diff'})` publishes the next source revision, and a view on an older one
  catches up on its next request (`caughtUp`; its edits are replayed on the new graph) and names `sourceRevision` in every
  answer, so nothing stale is answered silently. A view refuses writes and `import`/`load`. Eviction drops views before sources.
  The session API and its answers are unchanged (the query store's index, tree and row maps are now reference counted).
  Measurements: `benchmarks/results/views-memory-20261202.md`. Remains: the session as a source plus one view, patching a view
  instead of drawing it again after a write, sources read without a view (docs/adr/0033-addendum-views-over-a-source.md).

- **Overview lenses: named viewpoints on the same graph (#356, ADR 0034; provisional, opt-in).** `lenses: {name: {groups?, options?,
  configSet?, intent?, depth?}}` on an overview request registers lenses (a session keeps the last ones given; the client resends them) and
  `lens: name` applies one, so a host switches between folder path, modules, containment ... without a new import. A lens only
  groups and hides (the representation of its `configSet` and `intent`; the overview has no separate filter) and holds no per-user
  state, which belongs to the view (ADR 0033). The request's `options` merge with the lens's; a key both give is refused. A
  switch A, B, A gives the answers of fresh requests; without the fields answers are unchanged. `focus: nodeId` keeps a node at
  its earlier place across a switch: it and its linked neighbours in its new group are anchors, held where they started in
  every container while the rest settles around them (`benchmarks/results/lenses-20261202.md`). `depth: n` in a lens cuts
  every path to its first `n` steps, so deeper groups fold into their ancestor. Typed in `@arqlet/contracts`
  (`LensDefinition`) and `session.d.ts`. Multiple membership (#376): `groups[node]` may list
  several paths; the first is the primary place (box, edges), each other path gets a reference leaf (kind `reference`, id
  `ref:<group>:<node>`) with no edges, listed in the answer's `references: {reference, of}`; a lens without lists is answered
  byte for byte as before. `GroupPaths` and `OverviewReferences` are typed in `@arqlet/contracts`. Upgrading: in `options.groups` a list of one or two
  names such as `[["a"]]` was read by accident as one identified step; it now means a list of paths (use `[{id: "a"}]`), and
  an own group id starting with `ref:` is refused.

- **Budget and cancel per read (#353; provisional, ADR 0033 addendum, section 4).** `neighbourhood`, `details` and `find` take
  `maxSteps` and `overBudget` (`"error"`, the default, or `"answer"`) as `query` does: the work is counted in deterministic steps,
  a call that goes over fails with `... stopped after N steps (the work budget is M)` or, with `"answer"`, answers what the budget
  allowed with `truncated: true` (`false` when it was enough; absent without `overBudget`). `neighbourhood` uses
  `arqlet_view::neighbourhood_bounded` (the answer is the whole neighbourhood within the hops that fit). Without them the answers
  are unchanged. Cancel: `@arqlet/node` session calls and `createSession`'s `query`, `find`, `details` and `neighbourhood` take
  `signal` (an `AbortSignal`); a native read checks the cancel flag between levels, every 1024 nodes of a scan and every 1024 steps
  of the query executor (`arqlet_query::Limits::stop`), answers `{ok: false, cancelled: true, error: "cancelled"}` and leaves the
  session as it was; WASM and backends drop the answer. Fixes: a `parentId` cycle in a loaded snapshot made `ViewMap::owner` loop
  (#364); the `ViewData` a shared read builds is now part of the session's weight and re-weighed; `@arqlet/node` compares the
  request size in bytes (the engine's limit), not UTF-16 units. Overhead of the check: `benchmarks/results/cancel-overhead-20261201.md`.

- **Overview: group ids, compressed chains, `shownBy`, compact `ignored` (#355; provisional, all opt-in).** A step of a path in
  the option `groups` may be `{id, label?}`: the group node gets that id, so two groups with the same label no longer collide
  and a group maps back to the host's entity (`GroupStep`; an id of a graph node, or one used with another container, parent or
  label, is refused). `options.compressGroups: true` shows a chain of single-child groups as one (`a/b/c`, the innermost's id).
  `shownBy: true` answers per node the overview node that shows it under the request's representation (`Overview::shown_by`);
  `ignoredSamples: n` cuts the lists of ignored ids to `n` samples with the totals in `ignoredCounts`. Without them the answers
  are unchanged (the platform-parity requests of `tools/platform-parity.mjs` cover the new ones). The request's `groups` type in
  `@arqlet/contracts` is now `Record<string, GroupStep[]>` (`GroupStep = string | {id, label?}`).

- **Reads of one native session run at the same time (#353; provisional, ADR 0033, addendum).** `query`, `neighbourhood`, `details` and
  `find` on one session are answered with the session held shared (`SharedSessionStore` keeps each session in an `RwLock`;
  `EngineSession::run_shared`), so N clients on one view no longer queue behind each other, and a slow read no longer holds up
  fast ones. Answers are byte for byte those of the exclusive way. Writes stay one at a time; the first read after a change that
  needs a structure of the query store builds it exclusively. The `@arqlet/node` loader keeps the order of calls (a read waits for
  the last write, a write for the reads before it) and lets reads overlap (they use libuv pool threads: `UV_THREADPOOL_SIZE`).
  WASM is unchanged. Also `arqlet_view::neighbourhood_bounded` (a work budget in edge ends per level, and a stop callback) and
  `arqlet_runtime::guard` (a per-call cancel flag), wired to the requests in the entry above. Measurements:
  `benchmarks/results/concurrent-reads-20261201.md`.

- **Properties on visible nodes (#338, provisional).** `view.showProperties({keys, mode})` displays selected keys
  (or `keys: 'all'`) inside leaves, grows them with one batch of host text measurements, or appends engine rows. Turning
  it off restores geometry owned by the display; an unchanged view reuses kept geometry, including organic layouts.
  Concurrent view changes restore the geometry actually applied, and engine-expanded bounds are not mistaken for
  host size edits. Measurements keep their revision high-water marks. Visible-node and optional property/line caps report omissions;
  demand-mode sessions resolve only requested cells or rows. New `session.content({nodeIds, keys})` returns a bounded
  subset and demands missing data; the unfiltered resync export is unchanged. SVG and the React Flow example render the
  lines with clipping and full-value titles. `view.showAll(id, {maxChildren})` separately opens all hidden **direct**
  children of a visible container/community/rest in one step, refuses above the explicit limit, and supports undo.
  Defaults are unchanged. Property display requires resident content; grow/rows read snapshot options for restoration,
  so these modes do not yet have a source-size-independent transfer bound. API and limitations: integration guide.

- **`diff` finds "nothing changed" and small changes cheaply (#354; provisional).** The comparison of a new revision with the
  session's source graph no longer builds a hash table of every id of both graphs: rows are walked side by side and compared as
  strings, and only rows that do not line up (a removal, an addition, a row that moved) are looked up by id, so a revision that
  changed nothing allocates nothing in the comparison and the answers are the same as before (a twin test keeps the earlier
  comparison and compares both on random graphs and random edits: removals with subtrees, additions, changes, parallel edges,
  self-loops, unresolved edges, ports, buses, reordered rows). A `payload` is compared row by row against the content's columns
  (no table of the new properties, no copy of the old rows); a payload that is not plainly a table of rows takes the general way,
  which gives the error. New, optional: a host's `revisionKey` (an opaque text for the content of the source graph): the
  operation `revisionKey` (`set`) records it for the source graph as it is, a `diff` that names it and no `graph` is answered
  from the session (as a `diff` of the same graph would be) when the key is the one held and refused (`Unknown revisionKey:
  ...`) otherwise; a `diff` with a graph and a key records the key when the session's source graph is the revision's. The key is
  bound to the source graph it was recorded for and dropped when that changes. The source cache takes `key` on
  `SourceRevision` and an optional `GraphSource.latestKey`: a revision whose key is the held one is not read, compared or sent.
  Measurements: `benchmarks/results/graph-diff-20261201.md`.

- **A bounded import keeps the whole graph, and says what the view left out (#349; provisional).** An `import` whose graph has
  more nodes than the view `limit` selects used to keep only the selection as the session's source graph and answered
  `ok: true`, so every later `query`, `neighbourhood`, `trace`, `details`, `find`, `payload`, `patch` and `diff` saw only the
  selection (wrong counts, unknown start nodes, a patch that named a dropped element refused). The session now holds the whole
  graph (`Snapshot::full_graph`, JSON `fullGraph`, with `viewLimit`) beside the selection the view is drawn from (`sourceGraph`,
  `sourceBounded` as before), and all of those read and change the whole graph (`Snapshot::whole_graph`); only the drawing is
  bounded. A bounded import's answer carries `kept` and `dropped`, each `{roots, nodes, edges}` (an edge counts when it has a
  target; absent when nothing was dropped, so unbounded answers are unchanged). A patch (also `change` and an applied `diff`) on a
  bounded view applies to the whole graph and the view is laid out again over the same selection (its nodes without the removed,
  plus the added and their containers, and the containers above moved nodes), from the earlier drawing where the incremental
  patch's share limits (counted in the view's edges, not the whole graph's) allow, else from the start. A patch cannot grow the
  view past its `limit`: an added node joins, in the patch's order, only while the selection has fewer than `limit` nodes; the
  rest are in the whole graph only and the answer says how many (`droppedFromView`). The selection evolves per patch by one
  rule, so patches deferred and laid out together give the view that applying them one by one gives; a view edit that changes the source graph (`shape`, `port`, `direction`, `add`, `restore`) follows in the whole graph.
  `diff` against a bounded session compares with the whole graph (it used to answer `expressible: false`). Stateless and split
  hosts: the snapshot of a bounded import carries `fullGraph` and is never lean (`omitSource` leaves it in), so it is as large as
  the graph (a host that cannot send that sends its selection as the graph, or uses a session); a snapshot of an earlier engine
  (`sourceBounded` without `fullGraph`) is read as before, selection only, and `diff` still refuses it. The source cache loads a
  stored bounded snapshot that has `fullGraph` and catches it up by `diff`; one without it is still imported (`bounded`).
  **Cost:** the session holds the whole graph as well as the selection (estimated heap at 1M nodes with 10 000-node views: 38
  to 432 MB; `memory` has the part `fullGraph`) and a patch on a bounded view copies the whole graph's lists once; the import
  itself is unchanged in time and in peak RSS (`benchmarks/results/import-modes-20261201.md`). **Upgrade:** `Snapshot` gains
  `full_graph` and `view_limit` (public fields), `Node` and `Edge` derive `PartialEq`, `Graph::shell` and `follow_source` are
  new; the stored refinement fingerprints stay geometrically identical (the two bounded sweep views, layerweave-code and
  synthetic-2k at limit 100, differ in metadata: the new fields).

- **`import` without its first layout (#350; provisional).** `import` with `layout: "defer"`, or in a session in the mode
  `layoutMode: "onDemand"` set before the import (`layout: "now"` lays out), builds the source graph, the structure and the
  indexes and leaves the first layout for the first request that needs the drawing, with the machinery of deferred patches
  (#294): the answer has `layoutPending: true`, `layoutRevision: null` and no scene. `query` on the graph, `payload`, `content`,
  `changesSince`, `memory`, `estimate`, `diff` without `apply` and `layout` with `compute: false` answer without a layout and as
  after an import with one; `neighbourhood`, `trace` and `find` answer from the placeholder, without a layout, with the answers they give after it (a view
  with buses or hub references, and a session with a patch pending, lay out first as before); `details` of a node answers
  without its `bounds` and with `layoutPending: true`; `details` of an edge, `peek` and every drawing request lay out first,
  once, and the snapshot, scene and `export` are the immediate import's byte for byte. A deferring `patch`, `change` or `diff`
  before the first layout is recorded like any deferred patch (no layout work); the first drawing is the import's, and the
  patches are laid out from it as one patch, so with one patch the snapshot equals the immediate session's. `dispatch` refuses `layout: "defer"`. `session.import(graph, {layout: 'defer'})` in
  `@arqlet/engine-client`. **The source cache's sessions** (they are put in `onDemand` before the import) therefore import
  without a layout: the first `scene()` pays for it, and a source refreshed by `diff` before it was first drawn is drawn as an
  import of the latest revision, not as the older drawing patched. Measured at 100k and 1M generated nodes with many roots
  (view limit 10 000): the import takes 385 ms and 4.6 s instead of 11.6 s and 15.7 s; the first `scene` then takes the layout's
  11.9 s and 12.0 s (`benchmarks/results/import-modes-20261201.md`, `benchmarks/import-modes.sh`; shared machine, 3 runs at 100k,
  1 at 1M). Default imports with layout are byte-identical: the stored fingerprints of 15 views, and the platform parity digests
  (65 requests, native and WASM) are those of `main`.

- **Query: breadth-first end nodes for returned ids, and partial answers at the step limit (#351; provisional).** A
  variable-length step (`*0..n`, `*1..n`) whose paths nobody reads goes breadth first, one row per end node instead of one
  per path, also for `RETURN DISTINCT id(b) ... ORDER BY` (and `elementId(b)`, `b.id`, also on the start nodes), for
  `WITH DISTINCT id(b) AS i ORDER BY i RETURN collect(i)` (an aggregation of the sorted distinct rows), and for `WITH id(b)
  AS i ORDER BY i RETURN collect(DISTINCT i)` and `count(DISTINCT i)` (no grouping key; the sort's primary key is the id).
  The order and the number of paths must not show, so the id needs a sort: `RETURN DISTINCT id(b) AS i ORDER BY i` is
  breadth first, but `RETURN DISTINCT b.id` (or `id(b)`) without the `ORDER BY`, `collect(DISTINCT id(b))` without a
  sort before it, and `collect(i)` that is not distinct keep the path walk (their rows come in the walk's order). The store's `id` must be a string (documented on
  `GraphStore::node_property`), so the `1`/`1.0` caveat does not apply. Rows and their order equal the path walk's
  (differential tests on random multigraphs with self-loops, parallel edges, cycles, both directions, `min` 0 and 1,
  typed relationship lists, repeated ids). On a generated graph with a high-degree start and 6 hops the old plans stopped
  with the row or step limit and no rows; now they answer (200k and 1M nodes, `benchmarks/results/query-reach-ids-20261201.md`).
  New: the request field `overBudget` (`"error"`, the default, or `"answer"`) of `query` (`arqlet-query-json`, the runtime,
  `@arqlet/query`, `session.query` of `@arqlet/engine-client`) and `arqlet_query::execute_partial`: when the work budget
  (or the rows held) runs out in an expansion (a variable-length or a one-hop step) of the main pipeline, the answer holds the
  rows that step had found (breadth first: the nearest end nodes first), the operations after it run on them within one
  further allowance (the whole query is bounded by three times `maxSteps`; only the first cut is made, and a budget that runs
  out inside an `EXISTS` or in another operation is the error), and the answer has `truncated: true`; with the option the answer has `truncated` (`true` or `false`), without it nothing changes, byte for
  byte. The same budget gives the same answer. The hop limit and errors of the query itself stay errors. Reached edges
  (the issue's optional part) are not done.

- **Query: decypher 0.5.0 (was 0.4.2).** A slice without bounds, `list[..]`, runs and is the whole list: decypher reads it
  now (upstream sunsided/decypher#213), so its named refusal is lifted (oracle cases `expr-17`, `expr-18`). The rest of the
  Cypher 25 / GQL release needed no API change: its new syntax either runs as its openCypher equivalent (`FILTER`, `LET`,
  `FOR`, `NEXT`, `GROUP BY`, braced queries) or is refused; the guard newly refuses `MATCH REPEATABLE ELEMENTS`, the path
  modes `WALK` and `ACYCLIC`, and `EXPLAIN`, `PROFILE` and `CYPHER` options, which would otherwise have run with the
  default meaning (ADR 0021). `ryu` is no longer linked.

- **Property indexes follow patches, and range seeks (#344; provisional).** A `patch` no longer drops the
  query store's row maps and property indexes: the positions are renumbered as `ModelIndex::apply_patch` renumbers the
  structure (nodes that stay keep their order, removed ones go, added ones come last, those with a value are merged in) while the
  content's row assignment and the column are the ones they were made from; anything else is made again at the next query.
  `n.k < v`, `<=`, `>`, `>=` (the constant on either side) and `n.k STARTS WITH p` on a typed column are seeks through the
  sorted index (`GraphStore::nodes_in_range`, `PropertyRange`; `PayloadSource::node_range`; scan defaults) with the scan's step
  charging, row limits, errors and `skippedValues`. Results: `benchmarks/results/index-carry-range-20261201.md`. Tests:
  `content_columns.rs` (range queries against the scan over the map form; `carried_indexes_answer_as_fresh_ones`),
  `tools/content-differential.py`.

- **Memory of an edit: in place in a session, and one pass for a lean stateless request (#248, #247); the estimate is
  recalibrated (model 2).** A session's edit works on the session's snapshot itself instead of a deep copy of it (the copy
  was the one duplicate held through an edit): the request is read against an empty snapshot first, the snapshot moves in,
  and a refused edit hands it back with its columns (not for `add`, and not for a snapshot with bus lines, which clone as
  before). 5 to 7 % off the peak of a session's edits on views of 100 to 3 300 nodes, in WASM too. A stateless edit whose
  snapshot left its source out (`omitSource`, the graph beside it as `source`) is read into its types in one pass instead of
  into a JSON value of the whole request first (`split_typed_two`), and the source graph a stateless edit reads is trimmed to
  its length: a large graph with a small view peaks at 47.9 MB instead of 120.7 MB natively (WASM 42.7 against 106.4 MB);
  where the layout is the peak nothing changes. Answers are byte-identical (platform parity: the same digests as main for
  every request but the four `estimate` ones). **Measurement correction:** `request-peak` took the base of a stateless edit
  before freeing the JSON value its text was built from, so the native stateless peaks were too low (synthetic-114k
  `direction`: 339 MB measured, 583 MB corrected; the session's 541 MB was then no excess but 472 MB against 583 MB). The
  first calibration of `estimate` rested on those rows: it was below the peak on 54 of 508 native rows (down to 0.39 of
  it) and on 4 of 432 WASM rows after the code changes since. `estimate` is recalibrated on a new sweep of both targets
  (`MODEL_VERSION` 2; the answers of `estimate` change, nothing else), and the shapes left out of the fit are covered less
  than the first results file said (0.79 natively and 0.57 in WASM without the code indexes). Results:
  `benchmarks/results/memory-estimate-20261201.md`.

- **Content in columns, and property indexes (#304; provisional).** A session keeps the properties of nodes and edges as one
  column per key indexed by row (booleans as bits, integers, floats, strings in an arena, generic JSON where the values are not
  uniform; pages of 1024 rows, so a key that few elements use costs only the pages they fall in; a presence bit per row), instead
  of a map per element. Everything at the JSON boundary is unchanged, byte for byte: `payload`, `content`, `details`, `find`, the
  change log, export and load, the marks of the demand protocol (`loaded`, `except`, rows). `query` reads a property by the
  element's position in the graph (a row map kept with the query store) without a look-up by id or a conversion of JSON, and
  builds, on first use of a key, an ordered index over the nodes that have it (kept in the session's query cache, made again
  when the column changes) that serves `n.k = v`, `n.k IN [...]` and `ORDER BY n.k [DESC] [SKIP s] LIMIT k` (`GraphStore`
  gains the optional `nodes_with_property`, `nodes_ordered_by`, `property_reads_cleanly`; `PayloadSource` gains
  `node_property_at`, `edge_property_at`, `node_equal`, `node_order`, `key_reads_cleanly`; scan defaults). A seek is used only
  where it gives the scan's answer: a column of one type, content that is complete (a session that loads on demand scans, so
  demands are the scan's), and for `ORDER BY` only when the operations would run to the end within the budget and the row limit
  (otherwise they run as they are and say what stops them); the steps counted are the scan's. Tests:
  `crates/runtime/tests/content_columns.rs` (seeded random requests against a copy of the map form, 4000 equality seeks and
  5000 order seeks compared with the scan, across patches and under budgets), `tools/content-differential.py` (the same
  messages to the revision before and after, `changesSince` included: identical answers). A `payload` no longer walks the whole graph: the count of content that names ids the graph lacks (`unknownNodes`, `unknownEdges`) is kept incrementally against id tables of the source graph (made once per graph), and a request read from text moves its parts into the change log instead of copying them (200k nodes, engine only: 4.2 s to 0.67 s to load all content, and a payload of 100 values 381 ms to 0.12 ms). Measurements: `benchmarks/results/content-columns-20261201.md`.

- **Patch and toggle projection in one walk (#262, step 3, first part).** An abstracting view (level of detail, communities,
  lifted edges) projects, lifts and merges the edges by pair in one walk over the edges by index
  (`arqlet_view::project_merged_indexed`), without the copy of every edge the view shows only to merge it; containers are
  looked up in the view's index instead of being collected from all nodes, and a patch copies the view's nodes only where it
  has communities. Answers are byte-identical (tests `one_walk_gives_the_projection_lift_and_merge_of_three_steps`,
  `the_merged_projection_is_the_projection_of_three_steps`; default fingerprints). A small patch on a resident session of
  1M nodes, indicative on a busy machine: about 2.0 s to about 0.5 s with the layout immediate, about 0.5 s to 0.44 s deferred
  (the rest is the copy of the node and edge lists and freeing the old ones); `benchmarks/results/patch-cost-20261201.md`.

- **Session cache across pods (#279, part B; provisional; docs and example only, no engine change).** `examples/graph-store`
  gains `pod-router.mjs` (rendezvous hashing of the source id over the pods that are up: a pure function, only a leaving or
  joining pod's sources move), `shared-snapshot-store.mjs` (a store of snapshot records by source id and revision, in memory and on a
  shared folder, where a put of an older revision never replaces a newer one, and `withSharedSnapshots` as the cache's
  `loadSnapshot` and `saveSnapshot`, optionally only for the database's exact revision) and `pods.mjs` (three pods, an owner
  removed and restarted, each starting from the store). Tests: `pods.test.mjs` (warm start answers like a fresh import, a
  revision mismatch falls back to an import or a `diff`, a late put does not roll the store back). The integration guide has a
  section on it. Nothing is measured across pods. The source cache also treats the serde error an older engine gives for `layoutMode`
  (`invalid type: null, expected struct Snapshot`) as "engine lacks the operation" and falls back.

- **Progressive details in the view controller (#336; provisional).** `createViewController(session, {resolveDemand})` keeps
  the selection of a node or edge on a session in demand mode (#278), where `details` answers a demand: `state.details` is the
  structure from the scene at once (`properties: 'loading'`), then the full details once `resolveDemand(demand)` has loaded the
  properties (bounded by `demandRounds`); a result for another selection, revision or view is discarded; a failing load publishes
  `properties: 'error'` with `propertiesError` and keeps the selection. `hover` prefetches the element under the pointer
  (`prefetchDelay`), `view.prefetch({nodeIds, edgeIds})` and the option `prefetchVisible` (off by default) load rows ahead, once
  per revision. `cache.resolve(sourceId, demand)` of the source cache is the matching `resolveDemand`. Sessions with full
  content are unchanged. The playground shows properties in its details line and has a demo page (`demand.html`).

- **Query store (#314, first part; provisional).** the kept `ModelIndex` holds the edges of each node as a CSR per direction (an
  offset per node into one array of edge ids, in graph order, so row order and answers are unchanged) with a small overlay for
  touched rows, and a `patch` (also inside `change` and an applied `diff`) carries it over instead of dropping it: added and
  removed nodes and edges, `changeNodes` and `changeEdges` change the id tables, label lists and rows by what the patch
  touches; a case it does not cover (a repeated node id, a change that resolves or unresolves an edge, an added node that
  resolves an edge left out before, any size mismatch) drops the index and the next query builds it. `payload` keeps it too
  (the content revision is checked on use). Answers are byte-identical to a fresh index (tests `crates/query-model/tests/patch.rs`,
  `a_carried_query_index_answers_like_a_fresh_one_after_random_changes`). Measurements: `benchmarks/results/query-index-carry-20261130.md`.

### Upgrading from 0.12

- **The engine version is `0.13.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again.
- **Step counts of queries that take an id seek change (#390).** An anchored query (`{id: X}` or `WHERE id(n) = X` and its forms)
  counts far fewer steps than before: the start costs the lookup and the candidates, not the nodes of the graph. A `maxSteps` you
  set to fit the old count (about the node count plus the work after it) is now more than enough, an `overBudget: "answer"`
  answer may be complete where it was cut, and the text of a work-budget or row-limit error names another step number. Rows, order
  and every other error are as before; a query without an id seek counts what it counted. `trace` accepts `maxSteps` and
  `overBudget` (a request that already sent them to `trace` had them ignored; a non-number is now refused).
- **`groups` values are `GroupPaths` (#376).** Rust: `OverviewLayoutOptions.groups` and `LensDefinition.groups` are `Option<BTreeMap<String, GroupPaths>>` (`GroupPaths::One(Vec<GroupStep>)` is the old path; `vec.into()` converts). TypeScript: a value is `Array<Array<GroupStep>> | Array<GroupStep>`. A list of one or two names such as `[["a"]]`, once read by accident as an identified step, now means a list of paths.
- **The type of `groups` in the overview request changes (#355).** Rust: `OverviewLayoutOptions.groups` is
  `Option<BTreeMap<String, Vec<GroupStep>>>` (was `Vec<String>`; `GroupStep::Name(String)` is the old step), and the struct
  has the new field `compress_groups`, so a struct literal needs it (`..Default::default()`); `OverviewRequest` has
  `shown_by` and `ignored_samples`, `Overview` has `shown_by` and `ignored_counts`, `OverviewPositions` has
  `ignored_counts`. TypeScript (`@arqlet/contracts`): `groups?: { [key: string]: Array<GroupStep> }` with
  `GroupStep = string | GroupIdentity`. JSON requests with paths of names are unchanged and answered as before.

### Known limitations

- A change to a large layered view (thousands of drawn nodes) lays the whole view out again: about 10 to 20 seconds at about 11 000
  drawn nodes (`benchmarks/results/bounded-edits-20261202.md`, shared machine). Use level of detail or `layout: "defer"` until
  incremental layout for every view lands (#257).
- `shape` and `direction` lay out at once, even in `layoutMode: "onDemand"`.

Views, view descriptors, lenses and the additions to the query and session protocol are provisional (see the
[stability page](docs/stability.md) and ADR [0033](docs/adr/0033-shared-source-many-views.md) and
[0034](docs/adr/0034-overview-lenses.md)).

## 0.12.0 — 2026-11-30

A release about holding the graph in memory next to the host's database, and about large graphs. A session is a cache per
source (`createSourceCache`, ADR 0031): a new revision of the source is compared by id (`diff`) and applied as one patch;
`changeNodes` and `changeEdges` change nodes and edges in place; layout can be deferred until a drawing is asked for
(`onDemand`); properties can stay in the host's database and are demanded by `query`, `details` and `find` through a
protocol with marks; a large hierarchical source keeps its structure through `levelOfDetail`. Sessions start from a stored
snapshot (warm start: 0.67 s `load` against 5.6 s `import` at 1M nodes, `benchmarks/results/warm-start-20261129.md`) and
recover after an eviction from what the client kept; `exportSnapshot` and `load` of a resident session are fixed.
Performance, measured on one machine: interned ids (a 1M-node import 5.35 to 3.41 s in step 2, 8.71 to 4.96 s in step 1;
`benchmarks/results/interned-ids-20261129.md`, `interned-ids-step2-20261129.md`). Not yet measured on an idle machine,
so given without figures: the bounded first view of a large hierarchical graph no longer pairs every active route in two
sweeps (#311), breadth-first variable-length traversal in Cypher, the query store kept per session, and id seek, label index and top-k
in the executor. Viewer: one zoom component
from the overview through the scene to the SVG near view. Query: `trim(... FROM ...)` runs (decypher 0.4.2) and a
comprehension variable may share a name with one outside it; pattern predicates and `EXISTS { }` run. Default layouts are unchanged: against the 0.11.0 file the
reference fingerprints differ in metadata only.

### Upgrading from 0.11

- **The engine version is `0.12.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again.
  Default layouts of the reference views are unchanged; the reference fingerprints are
  `fingerprints-20261130-default-0.12.0.jsonl` (the 14 views of the 0.11.0 file differ from it only in metadata, the engine
  version and, for the bounded imports, `sourceBounded`; `layerweave-code`, generated from the source and now 1 849 nodes
  and 4 246 edges, has the same geometry fingerprint as a release build of v0.11.0 on the same graph).
- **A bounded import records `sourceBounded` in its snapshot** (an import whose selection dropped nodes): the full snapshot
  of such a view differs from 0.11 in that field (boxes and routes do not). A session that imported a selection answers a
  `diff` as not expressible (`expressible: false`) and applies nothing: import the revision again.
- **`createSourceCache` changes its defaults** (`@arqlet/engine-client`, provisional): its sessions are put in
  `layoutMode: 'onDemand'` when the engine supports it (pass `'immediate'` to keep 0.11's behaviour), so a `patch`, `change`
  or `diff` answers `layoutPending: true` without a scene, and the layout is made by the next request that needs the
  drawing; a hierarchical source with more nodes than `importLimit` (10 000) is imported with `levelOfDetail: {nodes: limit}`
  instead of being cut (`importOptions` wins as a whole, `{}` opts out); recovery of an evicted source is on (`recovery`
  option, `info.how: 'recovered'`); a source with `loadProperties` and no payload is put in the demand mode, and
  `cache.query/details/find` satisfy demands through `loadProperties`, up to `maxRounds` (error `demand`).
- **Sessions with `recovery`** (off by default): `keepSource` is false where a `source` callback is given, and a checkpoint is
  then lean (the host's graph is checked against its digest). A resident `session.load(snapshot)` now sends the snapshot (it
  was dropped from the request before). `keep` marks are never reused after a recovery, and `recall` of a mark kept before
  the checkpoint answers `evicted`.
- **`diff` answers with `changed: true`** (with `sequence` and `contentRevision`, `applied` stays false) when it only
  completes the payload marks of a session in the demand mode; a client that treated "not applied" as "nothing changed"
  must read `changed`.
- **`session.exportSnapshot()` of a resident session always asks the engine** (it answered `null` when the client held no
  snapshot of its own) and returns `null` only for a session without a graph. `load` without a snapshot (missing or `null`)
  answers "load needs `snapshot`: ..." instead of "expected struct Snapshot". The refusal of `payload`, `change` and `diff`
  lists the reserved content keys (`id`, `kind`, `label`, `parentId`, `weight`); an error text that a host matched changes.
- **New request fields, off by default and serialized only when set:** `layout: "defer"` and `{op: "layout"}`, `changeNodes`,
  `changeEdges` and `omittedUnresolvedEdges` in a patch, `loaded` in `payload` (the demand protocol), `omitSource` and
  `haveDigest` in `export`, `marks` and `nextMark` in `content`, `load` and `import`. `layout: "defer"` through `dispatch`
  is refused (a resident session only).
- **Rust users** (provisional API): `arqlet-model`'s `NodeLookup::Shared` holds a hash table of positions (`ids::Table`);
  `NodeLookup::get` returns `Option<usize>` (was `Option<&usize>`), `values()` sorts (not for hot paths), and the
  `Index<&str>` impl is gone. `GraphPatch` has new fields (`change_nodes`, `change_edges`, `omitted_unresolved_edges`), which
  code building one field by field must set. `validate` rejects a graph of more than 2^32 - 2 nodes or edges.
  `EngineSession::snapshot()` takes `&mut self` (it makes a pending deferred layout first). `GraphStore` (`arqlet-query`)
  gains the optional methods `nodes_by_id`, `nodes_labelled`, `label_counts` and `edges_into`, all with defaults, so other
  stores compile unchanged.
- **Viewer** (`@arqlet/viewer/zoom-viewer.js`, new): with `keyboard` not `false` the component sets `tabindex="0"` on the
  canvas (when it has none) and on the scene view's host, and arrow keys and `+`/`-` move the view while they have the
  focus; `pinch` (default on) sets `touch-action: none` on the scene host. The playground's overview page now uses it, so
  pinch and the arrow keys work there too, also while the scene view is shown. `onLeave(id, {reason})` has a new reason,
  `'replaced'`, when `setOverview` drops an open scene view (besides `'zoom-out'` and `'api'`); a scene whose request belongs
  to an older revision is discarded and reported through `onStale`.
- **Cypher answers that change:** pattern predicates in `WHERE`, `exists((n)-->())` and `EXISTS { }` are answered instead of
  `unsupported`; `trim(... FROM ...)` is answered instead of `unsupported`; `trim`, `btrim` (new name),
  `ltrim` and `rtrim` take an optional character, which must be exactly one character (any other length is a runtime error);
  a list-comprehension variable named like a variable or alias outside it is accepted (it was refused); `list[..]` without a
  bound is refused as a syntax error that names decypher issue #213 instead of "internal error: missing rhs"; a
  variable-length step that qualifies for the breadth-first path no longer stops at the hop limit or the work budget when only
  the path walk would. Rows, their order and the errors of every other plan are unchanged (id seek, label index and top-k are
  byte-identical to the scan, also under budgets). decypher is 0.4.2 (was 0.4.1). A bare node pattern on a variable that
  is null (`MATCH (b)` after an `OPTIONAL MATCH` left `b` null) now drops the row; it used to keep it.

- **Query: pattern predicates and `EXISTS { }` (#313, part; provisional).** `WHERE (n)-[:K]->()`, `WHERE NOT (n)<-[:K]-()`,
  `exists((n)-->())`, `EXISTS { (pattern) [WHERE …] }` and `EXISTS { MATCH … [WHERE …] }`, also nested and in `RETURN`: an
  existence test that is correlated with the outer row, never null (a null variable matches nothing, so `NOT EXISTS` is true
  for it), uses no relationship twice inside the body or against one it names, and stops at the first match (depth first, one
  row at a time; a variable-length step nobody observes goes breadth first, the last one stops at its first end node). New
  plan expression `Exists { plan, imports }`; the executor's methods take `&self` (the adjacency is in a `RefCell`). The guard
  now also walks the HIR of every `EXISTS` subquery and refuses, named: `exists(n.prop)` (write `IS NOT NULL`), and an
  aggregation, `ORDER BY`, `SKIP`, `LIMIT`, `DISTINCT` or `UNION` inside the body. `COUNT { }` and `COLLECT { }` stay Later,
  as do `shortestPath` and `min >= 2` of #313. Inner filters that read unloaded properties raise the demand an equivalent
  `OPTIONAL MATCH` raises (`EXISTS` may read fewer elements). Oracle cases `exists-01` to `exists-32` and `spike-12` (now
  supported; corpus `c14` too); the ratchet of supported cases is 141 with the null-variable fix (execute.rs, query-model fixtures, demand, WASM test).
  Scope: a pattern predicate names only variables in scope (after a `WITH` only its columns; else a syntax error), and in
  `EXISTS { }` an out-of-scope name is a new variable of the body, not the stale outer slot. `EXISTS` stops at the first match,
  so it may skip a runtime error a later candidate would raise (documented in ADR 0021).
  `pinned.tsv`: 35 queries added and three whose outcome went from `unsupported` to `ok`. Equality with the
  `OPTIONAL MATCH … count(x)` formulation on seeded random graphs (`crates/query-cypher/tests/exists.rs`). Measurement:
  `benchmarks/results/query-exists-20261130.md`.

- **Query fix: a node pattern on a null variable matches nothing.** A bare pattern on a bound variable (`MATCH (b)`,
  `MATCH (b), (c)`, `MATCH (b) WHERE true`) was a no-op, so a variable left null by an `OPTIONAL MATCH` still produced rows:
  on `org-chart.json`, `MATCH (a:person) OPTIONAL MATCH (a)-[:`dotted line`]->(b) WITH a, b MATCH (b) RETURN count(*)` gave 71
  where openCypher gives 12. The lowering now emits a node check for a bound variable that may be null (bound by an
  `OPTIONAL MATCH`, a projection or `UNWIND`); one bound by a scan or an expansion outside an `OPTIONAL MATCH` keeps its plan.
  Oracle cases `null-01` to `null-05`; the ratchet of supported cases is 105; `pinned.tsv` only gains five queries.

- **Query: a comprehension variable may share a name with a variable outside it; `list[..]` is a named refusal.** The
  refusal of a list-comprehension variable named like a variable or alias outside it is lifted: decypher 0.4.1 no longer
  replaces such text by a projected column (upstream #156). Oracle cases `shadow-01` to `shadow-08` (after `WITH`, in
  `ORDER BY`, nested, side by side) and `shadow-09`/`shadow-10` (quantifiers and `reduce`, still `later`); the ratchet of
  supported cases is 100. `list[..]` without a bound stays refused, now as a syntax error that names it and decypher issue
  #213 instead of "internal error: missing rhs"; a test fails once the parser reads it. No plan of `pinned.tsv` changes.
- **Query executor: id seek, label index, top-k (#322; provisional).** Three executor steps with answers byte-identical to
  the plain scan and sort (rows, order, errors, the work budget and the demand of the protocol). `GraphStore` gains the
  optional methods `nodes_by_id`, `nodes_labelled` and `label_counts` (default: none, the executor scans); `ModelStore`
  answers them from the kept `ModelIndex`, which now holds postings per label (graph order; the label sets of #303 only add
  entries, counted in `heap_bytes`). A node pattern `{id: X}` or a `WHERE n.id = X [AND ...]` (X a literal or parameter
  holding a string; a graph with a repeated node id keeps the scan) reads the node from the id table; a label scan visits
  the label's postings; `MATCH (n) RETURN labels(n) | n.kind, count(*) | count(n)` and `MATCH (n:L) RETURN count(*)` read
  the counts. The steps the scan would have counted are still counted (in one step), so a budget stops at the same step
  as before. `ORDER BY ... [SKIP s] LIMIT k` keeps a bounded heap of `s + k` rows, ties by input order, when that cuts
  rows. Not done: seeks of relationships by id (no relationship scan in the plan IR). Tests:
  `crates/query-model/tests/seek.rs` (seeded random graphs, index against a store without it, under small budgets and
  row limits, demand recorded by `Watching`, top-k against the full sort) and a runtime twin test.

- **Large resident sessions (#319).** `session.exportSnapshot()` of a resident session always asks the engine (it answered
  `null` when the client held no snapshot of its own, so an import that answered only the state could not be exported); it
  returns `null` only for a session without a graph. `load` without a snapshot (missing or `null`, typically the result of
  such an export) now answers "load needs `snapshot`: ..." instead of "expected struct Snapshot". The export of a 200 000-node
  resident session (ten container kinds, 2.2 edges per node, ten scalar properties per node as payload, `levelOfDetail`
  depth 0; 45 MB of snapshot) loads again on WASM and the native module (tests at 2 000 nodes in CI, the large case with
  `ARQLET_LARGE=1`). The reserved content keys (`id`, `kind`, `label`, `parentId`, `weight`) are documented in
  `session.d.ts` and the integration guide, and the refusal of `payload`, `change` and `diff` lists them. A test checks
  that a Node process exits after the last `session.close()` of the native module (the hang was not reproduced, see the PR).

- **Viewer: overview to scene to SVG near as one component (#306; provisional).** `@arqlet/viewer/zoom-viewer.js`:
  `createZoomViewer(canvas, options)` (and `openZoomViewer`, which asks for the best backend) owns the overview renderer,
  the scene view of a structured cluster (GPU from afar, SVG or the host's own near layer up close) and the hand-over
  between them that lived in the playground's overview page: the scene view takes over when a cluster's disc covers the
  view (1.05) and hands back below 0.95, at exactly the view that matches (`sceneViewOf`, `overviewViewOf`). One
  navigation serves both (wheel, drag, pinch, arrow keys and `+`/`-`), `pause()`/`resume()`, `destroy()`. The host
  supplies `candidates()` and `sceneFor(clusterId, {revision})`; scenes are cached per revision, and a scene whose request
  belongs to an older revision, or that `sceneRevision` places in another one, is discarded and reported (`onStale`), never
  applied. Events: `onEnter`, `onLeave`, `onSelect`, `onHover`, `onView`. The decisions are pure functions in
  `zoom-handover.js` (coverage, enter and leave with hysteresis, who draws, staleness, wheel, pinch and key views) with
  Node tests; the component is tested with fake renderers (`zoom-viewer.test.mjs`). The playground's overview page now
  uses it and keeps only the UI; its behaviour is unchanged apart from pinch and the arrow keys with the canvas focused
  (also while the scene view is shown). A missing or failing scene is asked once per revision until `invalidate(id)`;
  `setOverview` clears the cache and drops an open scene view with `onLeave(id, {reason: 'replaced'})`.
- **Query: `trim(… FROM …)` runs.** `trim([BOTH | LEADING | TRAILING] [character] FROM source)` in every form is answered
  instead of refused as `unsupported` (0.11.0). decypher lowers it to `btrim`, `ltrim` or `rtrim`, so `trim`, `btrim` (new
  name for `trim`), `ltrim` and `rtrim` take an optional second argument: the character to remove, which must be exactly
  one character (any other length is a runtime error, as in Neo4j 5 and GQL); without it they remove whitespace as before.
  Oracle cases `fn-19` and `fn-20`; the ratchet of supported cases is 92. Uses decypher 0.4.2 (was 0.4.1), which reads
  the trim spec before any character (`trim(LEADING null FROM s)`, `trim(BOTH 1 FROM s)`, `trim(FROM s)`; upstream #159);
  a character that starts with `(` or `[` is still a call or an index of `BOTH`, `LEADING` or `TRAILING`.
- **Query: a faster variable-length step (#300, first part; provisional).** The executor reads the edges of a node from the
  store once per run into a lazy adjacency (`arqlet-query`, `adjacency.rs`: one flat array, no `Vec` per step; `GraphStore`
  gains the default method `edges_into`, which `ModelStore` overrides, so other stores work unchanged). A `*0..` or `*1..`
  step whose list of edges nothing reads, followed only by filters and non-distinct projections and then an aggregation
  that groups by nothing the step binds and holds only `count(DISTINCT x)`, visits each end node once (breadth first, a
  visited set; linear in the nodes and edges reached) instead of walking every edge-unique path. Every other plan keeps the
  path-by-path walk, so its rows, their number and their order are unchanged; where the fast path applies, the answer is the
  same (tests compare it with the walk on generated graphs with cycles, self-loops and parallel edges, in all three
  directions) and it no longer stops at the hop limit or the work budget when only the walk would. `RETURN DISTINCT` /
  `WITH DISTINCT` of plain slots (the end node, or values the step does not touch) takes the fast path too when an
  `ORDER BY` follows whose keys include every projected column (then the order is total and the first-arrival order that
  `DISTINCT` keeps is not visible; `SKIP`/`LIMIT` after the sort are fine); without such a sort, with a sort over some of the
  columns, with `SKIP`/`LIMIT` before the sort, or over properties of the end node, the walk stays. Not done: `*2..`, `shortestPath` (not supported by the front end), the demand
  protocol for property filters inside a traversal. Timing: `crates/query/tests/traversal_bench.rs` (`--ignored`).
- **Source cache: a large hierarchical source keeps its structure (provisional, ADR 0031).** `createSourceCache` imports a
  hierarchical source with more nodes than `importLimit` (default 10000) with `levelOfDetail: {nodes: limit}` unless
  `importOptions` is given (it wins as a whole; `{}` opts out), so no nodes are dropped and `diff` and `changeNodes` keep
  working. Small and flat sources are unchanged. Tests: `source-cache-lod.test.mjs`.
- **Warm start from a stored snapshot (#305; provisional).** `@arqlet/engine-client`: `GraphSource.loadSnapshot` and
  `saveSnapshot` (optional) let `createSourceCache` start a source from a stored whole snapshot instead of importing it
  (`how: 'snapshot'`; a newer revision is applied by `diff`; an absent, lean, other-engine-version, other-options, damaged
  or unusable snapshot is imported with the reason in `stats().snapshots.rejected`), `saveSnapshotAfterImport`,
  `verifyDigest`, `cache.saveSnapshot(sourceId)`, `createSnapshotRecord(session, ...)` (`snapshot-record.js`) and
  `session.restore(snapshot)` (a resident session takes a stored snapshot without a scene in the answer). No engine change.
  `examples/graph-store`: `precompute.mjs`, `warm-start.mjs` and a gzip file store. Measured (`benchmarks/results/warm-start-20261129.md`,
  one machine under load): at 1M nodes `load` 0.67 s against `import` 5.6 s, a cold start through the cache in Node 2.1 to 2.5 s
  against 12.7 s. Drivers: `benchmarks/scaling/warm_start*.{py,mjs}`. It also fixes the cache's rule from #293: it decided by
  node count (a graph over the import limit was always imported again) whether a diff could carry a revision, which defeated
  `diff` for every large hierarchical source (whose levels of detail collapse containers and keep the whole source graph). The
  engine decides now: a session that imported a selection (`sourceBounded`) answers a diff as not expressible and the cache
  imports; any other is refreshed by `diff` at any size.
- **Session recovery in `engine-client` (#250, ADR 0023 S2; provisional).** `createSession(engine, {recovery})` (off by default)
  reopens a resident session that the engine answers `Unknown session` for (byte limit, restart, recycling: WASM, its worker,
  `@arqlet/node`, the backend's session API) from what the client kept, and repeats the request once. The client keeps a base (the
  import request, or a checkpoint: lean snapshot with the source's digest, the content, the change log's number) and a journal of
  the requests applied since; a recovery loads the base, replays the journal, checks revision and layout version against the held
  state and only then repeats the request. Answers equal those of a never-evicted session byte for byte (`revision`, `layoutVersion`,
  `sequence`, stale checks, a pending deferred layout, the content). A failed recovery, or a session lost again right after it,
  is reported (`{ok: false, evicted: true, recoveryFailed: true}`) and not retried. `session.checkpoint()`, `session.ping()`,
  `session.settled()`, `session.recovery`; options `checkpoint` (`auto` by default: renewed when a replay would cost more than the
  checkpoint over `overhead`; `journal`, `change`, `manual`), `overhead`, `maxJournal`, `maxJournalBytes`, `keepSource`,
  `source`, `onRecover`. Engine: `export` takes `omitSource` (and `haveDigest`: a lean snapshot only when it matches; `""`
  forces the whole snapshot with the digest), the session's `load` takes a lean snapshot with its graph as `source`, checked
  against `sourceDigest`. `createSourceCache` recovers an evicted source instead of loading it again (`info.how: 'recovered'`,
  `stats().recoveries`; option `recovery`, on by default). A resident `session.load(snapshot)` now sends the snapshot (it was
  dropped from the request before). Costs: `benchmarks/session-recovery.mjs`, `benchmarks/results/session-recovery-20261129.md`.
  Review of #308: every applied change is journaled, also a `diff` that only completes the payload marks (the engine answers it
  with `changed: true`, `sequence` and `contentRevision`; `applied` stays false), and a replay is checked against revision,
  layout version, sequence and content revision. `keep` marks are never reused (`content` takes `marks: true` and answers
  `nextMark`; `load` and `import` take `nextMark`): snapshots kept before a checkpoint are lost on recovery from it, `recall` of
  their marks answers `evicted`. A `refine` with `budgetMs` (wall clock) cannot be replayed: recovery is refused
  (`recovery.unreplayable`) until the checkpoint that follows it; `workBudget` refines replay. A loaded snapshot (`load`,
  `restore`) is journaled and is the base of a recovery with its content, sequence and mark counter. `keepSource` is false
  where `source` is given, and a checkpoint is then lean (the host's graph is checked against the digest). No checkpoint is
  forced by a source change: after a refresh by `diff` the base's graph is no longer the host's latest, so an eviction before the
  next checkpoint fails the recovery and the cache loads the latest revision again (in its layout mode); a checkpoint taken since
  recovers. The cache keeps `track.revision` through `diff` refreshes and warm starts.
  A failing checkpoint is retried after 2, 4, ... 64 steps. Limits: the state of an `overview` operation is not in a checkpoint
  (an overview continuing from it is refused after a recovery from one); an eviction while a deferred layout is pending after
  a refresh by `diff` cannot be recovered (no checkpoint while pending), the source is loaded again.
- **Demand protocol: properties loaded on demand, also for Cypher (#278, ADR 0023 addendum; provisional).** A session whose
  host keeps properties in a database says what it loaded (`payload` with `loaded: {columns: [{on, key, kinds?|ids?}], rows,
  complete?}`; `{}` starts the mode) and `query`, `details` and `find` answer `{ok: false, demand: {columns, rows, round},
  demandSize}` instead of reading a property that is not loaded as null; a demand over `maxDemand` cells (default 100 000) is
  refused with its size; column demands list ids up to `maxDemandIds` (256) and name kinds beyond. For Cypher the run itself
  reports what it read and did not know (so a selective query demands the few elements it reaches, never a whole kind; rows
  for a computed key `n[x]`, else key and ids; a second round when one key decides another), and the keys the lowered plan names
  (`arqlet_query::demand`) are added by id to spare rounds. `release` unmarks, a patch keeps column marks valid for the elements
  that were there (exceptions for those it added or changed), the marks are in the change log so replicas answer as the primary,
  `content` and `load` carry them, a `diff` with a payload ends the mode, the stateless `query` takes `content.loaded`. Off by default: a session that never says `loaded` answers byte for byte as before and serializes
  nothing new. `@arqlet/engine-client`: `session.query/details/find` take `maxDemand`, `maxDemandIds`, `round`; the source cache
  puts a source with `loadProperties` and no payload in the mode and `cache.query/details/find` satisfy demands through
  `loadProperties` (`keys: null` for rows), the optional `GraphSource.loadColumn` and `listKeys`, up to `maxRounds` (error
  `demand`); `.d.ts` updated. Tests: the supported cases of `examples/cypher/` stepped equal the all-loaded answers; native =
  WASM in `tools/platform-parity.mjs`. Measured at 100k and 1M generated nodes in `benchmarks/results/demand-protocol-20261129.md`.

- **`patch`: `changeNodes` and `changeEdges` change nodes and edges in place (#292, provisional).** `GraphPatch` gains
  `changeNodes: [{id, kind?, label?, shape?, parentId?}]` and `changeEdges: [{id, kind?, weight?, source?, target?}]`, serialized
  only when non-empty (existing patches, logs and snapshots are unchanged). Only the given fields change; `parentId: null` moves a
  node to the top, `weight: null` clears the weight, other `null`s are refused. A node moves with its subtree; a node or edge keeps
  its id, place in the lists, properties, ports and view state. Changes apply before removals and additions; a containment cycle,
  a missing parent or end, an unknown or twice-changed id, and a change of an id the patch removes are refused. An edge port is kept
  where it still belongs to the edge's end, a bus member stays while the members share an end. The incremental structure and
  `incrementalPatch` treat them as local changes; replicas following the change log apply them identically; `diff` emits them
  instead of remove and add (`rewritten` is 0). Measured in `benchmarks/results/patch-change-20261129.md`.

- **Deferred layout (#294, ADR 0029 addendum; provisional).** `patch`, `change` and `diff` (with `apply`) take
  `layout: "defer"` (or the session is put in `layoutMode: "onDemand"`): the patch is validated and applied to the source
  graph, structure, revision and change log at once and answers with `layoutPending: true`, the new `revision`, the unchanged
  `layoutVersion`, `layoutRevision` (the drawing's) and no scene. The layout is made once, for all deferred patches, by the
  next request that needs the drawing (scene, columns, export, keep, view operations, `query` with `view`) or by `{op: "layout"}`,
  as one incremental patch over the net change (above its share limits from the start). Structure operations (`query` on the
  graph, `diff`, `memory`, `estimate`, `payload`, `changesSince`) do not make it. Source graph, revision, content and log
  equal step by step; the layout equals the coalesced patch's. Without the option answers are unchanged.
  A read that made the layout answers `laidOut` and `layoutState` (and a refused one undoes it, holding the old drawing beside the new for that request); `layout: "defer"` through `dispatch` is refused;
  `EngineSession::snapshot()` takes `&mut self` and makes a pending layout first. `createSourceCache` puts its sessions in
  `layoutMode: 'onDemand'` by default (feature-detected; `'immediate'` opts out). `session.patch(p, {layout: 'defer'})`, `session.layout()`, `session.layoutMode()`. Results:
  `benchmarks/results/deferred-layout-20261129.md`.

- **`diff`: the patch from a new revision of the source graph (#277, provisional).** A host that can only reload a whole
  revision compares it with the session's source graph by id: `{op: "diff", graph, payload?, apply?}` answers the `patch`
  (added, removed and changed nodes and edges, memberships) and, in a resident session, the `payload` delta of the new
  properties; with `apply: true` both are applied as one logged `change` (the incremental patch path), otherwise nothing
  changes. Through `dispatch` with a `snapshot` it also works (without properties). A difference the patch cannot carry
  (ports, edge ports, buses, direction/strategy/routing constraints) is reported (`expressible: false`) and applies nothing:
  import the revision again; so is a session whose import was bounded (`sourceBounded` in the snapshot, provisional). `GraphPatch` gains the provisional field `omittedUnresolvedEdges`. `session.diff(graph, {payload, apply})` in `@arqlet/engine-client`. Measured in
  `benchmarks/results/graph-diff-20261129.md`.
  A bounded import (one whose selection dropped nodes) now records `sourceBounded` in its snapshot, so the full snapshot of
  such a view differs from 0.11 in that field; boxes and routes are unchanged (default fingerprints: 13 views identical, the two
  bounded ones `layerweave-code` and `synthetic-2k` metadata only).
- **In-memory graph for views (#276, ADR 0031 proposed; provisional).** The session as a cache per source next to the host's
  database, written down: structure complete in memory, properties on demand, revisions as patches, eviction by bytes;
  not a database. New in `@arqlet/engine-client`: `source-cache.js` with `createSourceCache` and the host contract
  `GraphSource` (`latestRevision`, `loadRevision`, `loadProperties`), hand-written types in `source-cache.d.ts`. New runnable
  example `examples/graph-store` (a folder of revision files). No engine change. A new revision is applied by
  `session.diff` (#277); where the engine or the revision cannot use it, it is imported again. `cache.properties` stands in
  for the demand protocol (#278).

- **Interned ids, step 1 (#262, ADR 0019 addendum; provisional).** `arqlet_model::ids::IdIndex` (new, public, provisional)
  gives the ids of a list dense `u32` positions and finds them by hash. `validate`, `GraphIndex` construction, the import's
  selection (`prepare_import`, `select_visible`) and the communities' lookups use it instead of ordered maps of strings.
  Answers are byte-identical (patch and reveal identity against a release build of main, platform parity, default
  fingerprints); a 1M-node import takes 5.4 instead of 8.7 s on the measured machine
  ([results](benchmarks/results/interned-ids-20261129.md)). No public type changes: the one new public item is `ids`.
  `validate` now rejects a graph of more than 2^32 - 2 nodes or edges (it cannot be indexed on `u32`).
- **Interned ids, step 2: the import's structure and index (#262; provisional, breaking for `NodeLookup`).** The structure of
  an import no longer copies the graph three times when nothing is divided (`structured` hands the graph on as it is;
  `arqlet_layout::communities::with_community_containers_cow` is new), indexes it from what `validate_resolved` (new) found
  instead of looking every id up again, selects on positions (no `BTreeSet` of a million ids, no sort of all ids: only the
  units the first view shows are ordered), and projects without putting every source edge into an ordered map. **Breaking
  (provisional public API):** `NodeLookup::Shared` holds a hash table of positions (`ids::Table`) instead of the node
  indices in id order; `NodeLookup::get` returns `Option<usize>` (was `Option<&usize>`), `values()` returns the indices in id
  order by sorting (it is not for hot paths), and the `Index<&str>` impl is gone. `ids::IdIndex` is built on the new public
  `ids::Table`. Answers are byte-identical (default fingerprints, patch and reveal identity). A 1M-node import takes 3.4 instead of
  5.4 s (300k: 1.5 against 2.0 s) on the measured, loaded machine; toggle, reveal and patches are unchanged to 7 % faster. Measured in
  [interned-ids-step2-20261129.md](benchmarks/results/interned-ids-step2-20261129.md).

## 0.11.0 — 2026-11-29

A server and large-graph release. A native Node.js adapter, `@arqlet/node`, comes with prebuilt binaries for four
platforms and a WASM fallback; a request's peak memory can be estimated before it runs, so a worker pool can admit by
memory. The cluster overview is a server result: edge data and ids, a deterministic work budget, filling clusters later,
container statistics, a switch between partitions from the old places, and Leiden beside Louvain. Cypher runs over the
current view in the browser (an optional second WASM module; decypher 0.4.1). The metro style gets ticks, pills and
`octilinearRefine`. At about a million nodes, measured on one machine: a reveal and a patch reuse the structure instead
of building it again (a small patch 8.3 to 2.8 s), the graph's edges are held once, large requests are not read as whole
JSON values, and the second routing pass of large organic bus views is faster. A patch into a view with buses draws what
an import draws, and the layout option `incrementalPatch` (off) keeps untouched places for the other views.

### Upgrading from 0.10

- **The engine version is `0.11.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again.
  Default layouts of the reference views are unchanged; the reference fingerprints are
  `fingerprints-20261129-default-0.11.0.jsonl` (14 views differ from the 0.10.0 file only in metadata; `layerweave-code`, which is generated from the source and now has 1 655 nodes and 3 528 edges, has the same geometry fingerprint as a release build of v0.10.0 on the same graph).
- **Rust users of `arqlet-model`** (provisional API): `Graph::edges` is a `SharedVec<Edge>`, not a `Vec<Edge>` (a struct
  literal needs `.into()`; it does not compare with a `Vec`), and `GraphIndex::node` is a `NodeLookup`, not a `BTreeMap`
  (`get`, `contains_key`, `len`, `is_empty`, `values` and indexing remain). New public fields that code building these
  types field by field must set: `ViewStructure::source_validated`, `ViewStructure::partial` and `base`, the `LayoutOptions`
  fields `incremental_patch`, `continue_patch`, `octilinear_refine`, `community_algorithm` and `community_resolution`, and
  new fields of the overview types (`OverviewRequest`, `OverviewPositions`, `OverviewStart` and the answer: work budget,
  fill, carry, movement, container statistics, edge ids). JSON, snapshots and the protocol are unchanged by the first two.
- **Requests refused now:** entries of the overview's `start.nodes` with an unknown key (a misspelling was ignored);
  `trim(… FROM …)` in any form in a Cypher query (`unsupported`, naming the form) and `RETURN *` by name. A Cypher
  column without `AS` is named by its expression without the whitespace that follows it, so two items that differ only
  in it are refused as duplicate columns.
- **Changed answers:** `structuredExcerpt(graph, …, {bundle: true})` throws instead of ignoring `bundle`; a `patch` into a
  view with buses is laid out as an import of the patched graph is (views without buses still continue their drawing; the
  patch takes an import's time); an overview given a new graph with `start: {}` continues by id instead of being refused.
  Sessions: a failed or stale import or patch drops the structure cache, and the weight of a session read from text is
  lower, so a store with a byte limit evicts a little later.
- **New packages:** `@arqlet/node` and the four platform packages `@arqlet/node-darwin-arm64`,
  `@arqlet/node-linux-x64-gnu`, `@arqlet/node-linux-arm64-gnu` and `@arqlet/node-win32-x64-msvc` (provisional). The Linux
  modules need glibc 2.35 or later; without a matching module (musl Linux, Intel macOS, `--no-optional`)
  `loadEngine({engine: 'auto'})` falls back to WASM and says why in `fallbackReason`. Nothing else depends on them.
- **Engine package:** it ships a second WASM module, `arqlet-engine-query.wasm`, used only with `loadEngine({query: true})`;
  the default module and download are unchanged.

### Added

- **`@arqlet/node` with prebuilt binaries** (#242, provisional; ADR 0030, sections 3 and 9): the native Node adapter is
  no longer private. One package per platform holds the module (`@arqlet/node-darwin-arm64`,
  `@arqlet/node-linux-x64-gnu`, `@arqlet/node-linux-arm64-gnu`, `@arqlet/node-win32-x64-msvc`), built with the cargo
  feature `query` (the operation `query`, Cypher over a native session) and shipped with the third-party notices of the
  crates linked into it, `decypher` among them. `@arqlet/node` lists them as optional dependencies at its own version,
  and its loader finds the installed one; without one (musl Linux, Intel macOS, `--no-optional`) `loadEngine({engine:
  'auto'})` falls back to WASM and says why in `fallbackReason`. The release workflow builds the modules on the runners
  of `platforms.yml`, checks each against WASM there (`platform-parity.mjs --node`), and publishes the platform
  packages and then `@arqlet/node` (workflow `node-binaries.yml`, which also dry-runs on pull requests that touch the
  node packages). The platform packages are generated from `tools/node-platforms.mjs`; the release check covers all
  five packages. The first publication is by hand (`docs/releasing.md`).

- **`incrementalPatch`** (provisional, off, #257; ADR 0029 B): a `patch` into a view that does not abstract keeps the places
  of what it does not touch, places new nodes inside their container, lets grown containers push their neighbours, and
  routes only new edges and the routes whose ends moved apart; a large patch, a layered area, a new container or a local
  result that is worse than the drawing before takes today's layout, and `layoutDiagnostics` says which path ran.
  Measured on generated organic views with and without buses: small patches take 0.1 to 0.35 of a fresh import on some
  views and more than a fresh import on others; on organic bus meshes it has more line-node hits than today's patch (an
  import there), so it stays off
  (`benchmarks/results/incremental-patch-20261128.md`). Abstracting views (levelOfDetail) are not covered. New layout
  option `incrementalPatch`; `arqlet-layout` has `leaf_hits`, `routes_into_nodes` and `sibling_overlaps`.
- **The overview as a server result: leftovers** (#241, provisional; ADR 0018 addendum): `edgeIds: true` adds `edgeIds`,
  each resolved edge's input id indexed as `edges`, so a host without the graph maps `overviewTrace` answers onto the
  edges (`overviewModel` takes them; `structuredExcerptOf` then names its edges by them instead of `edge:k`, and
  `excerpt.edgeIds` says so). A session given a new graph with `start: {}` continues from its own last places by id
  instead of refusing. After a continuation by id, `start: {x, y, r}` by index belongs to that answer's clusters: the
  resident session uses its hierarchy, `createOverviewSession` without one converts the arrays to places by id (or
  refuses arrays of another length with the engine's error), so both agree. Entries of `start.nodes` now refuse unknown
  keys, as the typed `OverviewPlace` does (a misspelt key was ignored before). `structuredExcerptOf` equals
  `structuredExcerpt` up to `weight: 1` and `shape` (the wording of the #209 entry below says "the same graph" for what
  the answer carries); it recognises added clusters by `stats.communities` where that is a number that fits, else by
  their id prefix; `structuredExcerpt(graph, …, {bundle: true})` throws instead of ignoring `bundle`. Requests without
  the new field are answered byte for byte as before.
- **An estimate of a request's peak memory before it runs** (#224, provisional; ADR 0024 step C3): `{op: "estimate",
  request}` through `dispatch` and in a resident session (`session.estimate(request)` in `engine-client`) answers the
  heap an import, an edit (toggle, reveal, filter, configure, restore, direction and the other edits that keep the view,
  patch, add, a session's `change`), a refinement or an overview will need at its peak, with its parts (`request`,
  `input`, `structure`, `layout`, `content`, `floor`), the view the operation lays out and the target (`native64` or
  `wasm32`: each build estimates for itself). It reads the request and finds the view the way the operation does,
  without laying out; a structural floor covers reading the request and handling the whole source graph. Operations it
  does not know are refused with `heavy` (run alone) or as light reads. A calibrated estimate, not a guarantee: on the
  calibration rows (reference datasets and generated graphs up to 114k nodes) it was at or above every measured peak,
  with a margin of 1.15; above 4 MB its median for imports, edits and overviews was 1.15 to 2.0 times the peak natively
  and 1.16 to 1.46 in WASM. On graph shapes left out of the fit it can fall below (0.89 natively with all code indexes
  left out, 0.13 to 0.36 with the full layouts left out). Natively the resident memory can be up to 3 times the counted
  heap it estimates (macOS). Recalibrate with `benchmarks/memory-estimate/fit.py` whenever layout code changes
  ([results](benchmarks/results/memory-estimate-20261127.md), `benchmarks/memory-estimate/README.md`). The WASM
  engine's `memory` answer adds `heapPeakBytes`, the counted peak since the previous `memory` or `release`. The
  integration guide has a section on a worker pool with admission by memory, and `examples/worker-pool` a runnable Node
  example.
- **Engine package: a second WASM module with the operation `query`** (#210, provisional): `@arqlet/engine-client` (and
  so `arqlet`) ships `arqlet-engine-query.wasm` beside `arqlet.wasm`: the same engine built with the runtime's cargo
  feature `query`. `loadEngine({query: true})` and `createEngineWorker({query: true})` load it (new export `queryWasmUrl`;
  `{url}` names a module of the host's own); then `session.query(text, {view: true})` answers in a resident session, a
  plain one and through the worker, with hits mapped onto the drawn boxes and lines. The default module and the default
  download are unchanged, and the default engine still refuses `query`. The package carries
  `THIRD_PARTY_NOTICES-query.md` for the second module (the parser `decypher` and its dependencies) beside
  `THIRD_PARTY_NOTICES.md`. Sizes of both modules: `benchmarks/results/engine-query-wasm-20261128.md`.
- `octilinearRefine` (provisional, off by default; strategy `octilinear` only): after the octilinear star placement a
  deterministic local search on its lattice moves stations and branches so that the links outside the spanning tree are
  octilinear too, closer to a hand-drawn metro map. The cost is compared in rank order: line–node hits, crossings, links
  that are not octilinear, bends where a line passes a station, then length. On the made-up city of the example *Metro
  map* placed as an octilinear star (the example itself is laid out layered; the numbers are from the unit test): 1
  skewed link, 3 crossings, 1 station on a link and 8 bends become 0, 0, 0 and 3, for 2 lattice steps more. Its cost is
  bounded by a deterministic work budget per group (groups above 400 nodes are left as placed): about 0.1–0.25 s for
  400 nodes on one line (indicative, loaded Apple M3, `benchmarks/results/octilinear-refine-20261128.md`).
- **Leiden beside Louvain** (#237, provisional; ADR 0018 addendum of 2026-11-28): `communityAlgorithm: "leiden"`, in the
  overview's options and in the layout options (with `communities`, and for the `communities` operation), finds
  communities with Leiden (Traag, Waltman and van Eck 2019), implemented from the paper with a greedy refinement: every
  community is connected, where Louvain can leave one whose parts no link joins. `communityResolution` (a number > 0,
  default 1) sets the resolution of modularity for both algorithms. Deterministic for any thread count and the same in
  WASM; the work budget counts Leiden in Louvain's units. Louvain stays the default, and requests without the options
  answer as before. New contract type `CommunityAlgorithm`. Measurements: `benchmarks/results/communities-20261128.md`.
- **Metro style: stations as ticks** (viewer, provisional): a style's new `glyph: 'tick'` draws a station on one line as a
  short stub in the line's colour across the line, its name beyond the tip, as metro maps draw stations without changes;
  `orientGlyphs` turns each tick from the station's routes (explicit buses first; to the right of the line, or up when it
  runs across). `glyph: 'pill'` draws an interchange as a white pill across its lines (with more than two, across their
  main axis), its name beyond its end. The `metro` preset: ticks for `leaf[bus]`, pills for `leaf[interchange]`, for a
  station where its line branches (`leaf[branch]`, new derived field: one bus leads to three or more other nodes) and for
  `leaf[bus][kind=gateway]`; a plain end station keeps its tick. A glyph and its name take the side where no line leaves
  (at a crossing the name goes diagonally between the lines); a pill on three or more lines lies at a multiple of 45°.
  SVG, GPU layer (pills as triangle fans, at any angle) and React Flow (looks `tick` and `pill`, drawn by the example)
  draw them alike, and from afar the GPU view shows a tick's or pill's name beyond its end; `browser-checks/metro-glyphs.mjs`
  compares them in Chrome over the canvas and per glyph, checks the names from afar and writes before/after pictures.
- **Inner-edge share and modularity per container on request** (#236, provisional; ADR 0018 addendum of
  2026-11-28): `containerStats: true` adds `containerStats` to the `overview` answer: per container (node index, -1 the
  root) the weight of the edges inside it and of those touching it, their share, and its term of the modularity of the
  partition at its depth, plus the modularity of each depth, so that a host can mark weak containers of its own
  partition (`groups`) or of the communities. The same numbers for any thread count, natively and in WASM; typed
  columns in the columnar answer (`containerStats.*`); not part of `positionsOnly` answers. Without the flag nothing
  changes. New contract type `OverviewContainerStats`. Formula and usage:
  [integration guide](docs/integration-guide.md#marking-weak-containers-provisional).
- **A native Node.js adapter (provisional; ADR 0030, #223; published with this release, see the first entry).** `crates/node` wraps `dispatch` and the engine
  sessions through Node-API (napi-rs 3.16.1); every call that computes runs as an asynchronous task on libuv's thread
  pool, so the event loop stays free during a layout, and sessions run in parallel with each other and one at a time
  each. `@arqlet/node` (`packages/node`) loads it with the interface of the WASM
  engine: `loadNativeEngine({sessionBytes})` answers an asynchronous `run` with `openSession()` (`run`, `close`,
  `columns`, `overview`) that `createSession` takes, and `loadEngine({engine})` chooses native, WASM or the first that
  loads (`ARQLET_ENGINE`). The answers are byte-identical to the WASM engine's (`tools/platform-parity.mjs --node`).
  Build it with `node packages/node/build.mjs`. Accepted gaps (ADR 0030): no progressive publications, phase timings
  unreliable under concurrent calls, no musl or Intel macOS binaries; the prebuilt binaries are the first entry of this section.
- **Sessions usable from several threads (provisional; ADR 0024 C2):** `arqlet_runtime::shared_sessions::SharedSessionStore`,
  the store of the native adapter: one short lock for its book, one lock per session, a byte limit that never drops a
  running session.
- **A work budget for the overview** (#211, provisional; ADR 0018 addendum of 2026-11-27): `workBudget` bounds the
  `overview` operation deterministically, so a host can bound a request without terminating its worker. When it runs
  out, the answer is valid with the rest packed in rows and says what was left out (`work`: `used`, `limited`,
  `unclustered`, `packed`); `overBudget: "refuse"` fails cleanly instead. The same answer for any thread count, natively
  and in WASM; without `workBudget` nothing changes. New contract types `OverviewWork` and `OverBudget`. How to choose
  a budget: [integration guide](docs/integration-guide.md#bounding-an-overviews-work-provisional).
- **Filling given clusters of an overview later** (#235, provisional; ADR 0018 addendum "filling given containers
  later"): a continuation with `start.fill` (container ids) and `start.fillTop` arranges the interior of those containers
  anew inside their discs, as a layout without `start` would, and keeps every other place as given, bit for bit. A host
  draws the top level first (for example with a small `workBudget`) and fills the packed clusters one by one or on
  demand. The container's padding gives way first; content that reaches beyond the disc is left as it was and reported with the radius it needs (`fill.unfit`,
  `fill.needed`; give that in `radii` to let it grow); with a work budget the named containers are filled in a fixed
  order as long as it lasts, the rest listed in `fill.overBudget` (a round that fills nothing would repeat unchanged: stop or raise the budget). Through `dispatch`, in sessions (`start: {fill}`) and
  `createOverviewSession`, identical for any thread count and natively and in WASM; requests without the fields answer
  as before. New contract type `OverviewFill`.
- **Switching overview partitions from the old places** (#239, provisional; ADR 0018 addendum of 2026-11-28):
  `start.carry: true` with `start.nodes` lets the nodes a switch between two partitions (`groups`) would place anew
  start from their old absolute places instead: a new group at the centre of its members' old places, the members at
  theirs, then the forces settle and the separation removes overlaps; what both partitions share continues as before.
  The answer reports `continuation.carried` and `movement` (median and largest distance, absolute and as a share of
  `rootRadius`), so a host can choose between animating and redrawing. On generated graphs the nodes moved less than
  with the continuation without it where files moved, were regrouped or merged, every answer valid; with Louvain
  dividing the new groups the largest moves can exceed today's ([results](benchmarks/results/overview-partition-switch-20261128.md)). In a session `start: {carry: true}` without
  positions continues by id from the last overview, also after `groups` or the graph changed; `createOverviewSession`
  does the same. Requests without it are answered as before (byte-identical). New contract type `OverviewMovement`.
- Overview renderer: `pause()` and `resume()` (provisional, #221), for a host that hides the overview (for example under
  a drill-down) without destroying it. While paused the renderer draws no frame and requests no animation frame
  (breathing, morphs, blends, lens and orbit updates), keeps its GPU resources, model, view and state, and takes every
  call that changes them, drawn at `resume`; the animations' clock stands still, so a morph or breathing goes on where
  it stood. `resume()` draws one frame at once. Both are idempotent, `destroy()` works in either state, `paused` tells
  which, and it is the same on WebGPU, WebGL 2 and WebGL 1. A `bindOverviewNavigation` binding takes no input while its
  renderer is paused (a node drag in progress ends at its last point) and holds its idle wait until `resume`. The
  overview page pauses the overview while the scene view of a cluster covers it.
- **Opening a cluster of an overview without the graph** (#209 part 2, provisional): `structuredExcerptOf(model, id,
  {direction, bundle})` in `@arqlet/viewer/overview.js` (also `structuredExcerpt(null, model, id)`, and from `arqlet`)
  builds the excerpt a drill-down lays out from an overview answer alone, for a host that computes the overview on a
  server. The same rule as `structuredExcerpt` and, where both run, the same graph (checked on generated graphs and
  engine answers): the cluster as the one top-level container, its inner edges, and its leaving edges to one stand-in
  per neighbouring cluster, direction kept. Edge kinds and weights come from the answer's `edgeData` (without it: kind
  `''`, weight 1, and `edgeData: false` says so); edges are named `edge:k` after their index in the answer
  (`EXCERPT_EDGE_PREFIX`), so `overviewTrace` answers cannot be mapped onto them without the input edge ids; nodes carry
  only `id`, `kind`, `label` and `parentId`. `bundle: true` merges the leaving edges of a node to a stand-in per kind and
  direction into one weighted edge. Flow: [integration guide](docs/integration-guide.md#the-cluster-overview-as-a-server-result-provisional).
- Integration guide: *Showing your own partition* (overview): a partition the host computed (for example with Leiden)
  as `groups`, flat or nested, with `communities: 0` shown as given; what Louvain does inside large groups, labels, the
  stable group ids, and switching between two partitions with `start.nodes` (a group both have keeps its inner
  arrangement, nodes whose path changed are placed anew, groups that are gone are listed in `continuation.ignored`),
  pinned by a test in `crates/runtime/tests/overview.rs`. Mentioned in the READMEs and ADR 0018.
- Every npm package (`arqlet`, `@arqlet/contracts`, `@arqlet/engine-client`, `@arqlet/viewer`, `@arqlet/query`) ships
  `CHANGELOG.md`, copied by `prepack` (`tools/npm-prepack.mjs`) as the licenses are.

### Changed

- **A faster second routing pass, byte-identical output** (#229, ADR 0029 A1): an overlap index replaces the scan of the
  second routing pass of large organic bus views. On the dense view of #212 the second pass takes 3 938 ms instead of
  15 871 ms (4.03 times faster, median of 5), the whole import 5 190 instead of 17 083 ms; every answer is
  byte-identical on the stored fingerprints, on 1 and 4 threads, natively and in WASM (Apple M3, loaded;
  `benchmarks/results/overlap-index-20261127.md`).
- **Measured on one machine (no engine change):** the native Node module against WASM in a worker, generated graphs of 3 000
  nodes: four sessions sent at once take 9 775 ms against 19 908 ms one after the other (median of 3, loaded Apple M3;
  `benchmarks/results/node-adapter-20261127.md`). At 1M nodes (code-index graphs, seed 1) a native session imports the first
  view of 10 000 nodes in a median of 10.25 s (`benchmarks/results/throughput-1m-20261128.md`). With the memory change below,
  the WASM overview after a 1M import, which ran out of the 4 GiB before, completes with 2 081 MiB of linear memory
  (`benchmarks/results/memory-1m-20261128.md`).

- **Memory at 1M nodes: one copy of the graph's edges, no whole JSON values for large requests, less held through an edit**
  (#263, #247, #248; no change to any answer: the 48 requests of `tools/platform-parity.mjs` give the same SHA-256
  digests as main, the default fingerprints are identical, `cargo test --workspace` passes). `Graph::edges` is a
  `SharedVec<Edge>` (provisional, `arqlet_model`): a list that copies share until one changes it (reads see a
  `Vec`, serialized as a list), so the view a structure derives from the source graph (communities as containers) shares
  the source's edges instead of holding a second copy, and so does the view a `reveal` derives; `GraphIndex::of_shared`
  keeps the graph instead of a copy of every id (`GraphIndex::node` is a `NodeLookup`: `get`, `contains_key`,
  `values`, the same answers). A view's lists are trimmed to their length, and a patch builds no sets of every id.
  `SessionStore::handle_line` reads a store line without a JSON value of it (`layout-command --sessions` uses it); a
  session reads the request of an import, a timed request, an overview and a stateless edit straight into its types
  (`split_typed`); `dispatch` reads an edit's snapshot into its type and does not write a request with `timings` out
  again; the overview reads its graph in place. A session lets go of the earlier structure before an import or a patch
  derives its own. Measured with `benchmarks/session-memory` (`session-ops`, counted heap, release build, the #249
  messages): at 1M nodes the heap a session keeps after the import goes from 765 to 516 MB, the peak of the import
  through the store from 3 111 to 1 147 MB (one-pass session: 1 256 to 802), of a small patch from 1 868 to 579 MB, of
  the first overview from 6 331 to 1 707 MB. The WASM overview after an import at 1M, which ran out of the 4 GiB
  before, is in the [results](benchmarks/results/memory-1m-20261128.md). One effect is not a memory change: an
  `import` read from text in a session now also drops the snapshots `keep` holds, as the general way and the documentation
  say. The estimate's tables (`estimate.rs`) are not recalibrated (see the results file).

  **Breaking for Rust users of `arqlet-model`** (provisional API): `Graph::edges` is a `SharedVec<Edge>`, not a `Vec<Edge>`.
  It dereferences to `Vec<Edge>` (reads, `push`, `retain`, indexing and iteration work; a change through `DerefMut`
  copies the list first when another graph shares it), but it is not a `Vec`: a struct literal needs `.into()`, `.clone()`
  gives a `SharedVec` (shared, not copied), it does not compare with a `Vec`, has no `Eq`, `Hash` or `Ord`, and owned
  `into_iter` needs `Clone`. `GraphIndex::node` is a `NodeLookup`, not a `BTreeMap<String, usize>`: only `get`,
  `contains_key`, `len`, `is_empty`, `values` and indexing by `&str` remain (`keys`, `iter` and the other map methods are
  gone). JSON, snapshots and the protocol are unchanged.

  Small behaviour changes: a failed or stale import or patch in a session drops the structure cache (answers stay correct;
  the next view derives the structure again, and the session's `memory` and eviction weights differ after a refused
  request); a store line is read as an object only (an array line goes the general way, as before); deeply nested requests
  near the JSON recursion limit are read by the typed paths with their own limit, so a request nested that deep inside a
  store line is now accepted where the value of the whole line was refused; the weight of a session read from text is lower
  (its lists are trimmed), so a store with a byte limit evicts a little later.

- **Overview: `start.nodes` entries refuse unknown keys** (#241, behaviour change): an entry accepts `x`, `y`, `r` and
  `parent` only (as the typed `OverviewPlace`); a request that sent another key (a misspelling, say) was answered before
  with the key ignored and is now refused (`Overview start nodes <id> has an unknown key: …`). A session given a new
  graph with `start: {}` used to be refused (`No overview to continue from`) and now continues by id from its own last
  places.

- The Cypher front end uses decypher 0.4.1 (was 0.2.0). Since 0.3.0 it keeps inline `WHERE`, path selectors and quantified paths
  in its HIR instead of dropping them (upstream #132 to #134). The guard now rejects these constructs from the HIR rather
  than from the syntax tree, which also covers the GQL selectors 0.3.0 parses (`ANY`, `ANY SHORTEST`, `SHORTEST k`,
  `SHORTEST k GROUPS`), and `MATCH ALL …` runs like a pattern without a selector. They are still unsupported. 0.4.0 gives
  the column order in the HIR, so the lowering no longer reads the syntax tree; a column without `AS` keeps its written
  name, which lets `` RETURN `my node`.`a b` `` run (it was refused), and `RETURN *` is rejected by name. With 0.4.1 a
  column without `AS` is named by its expression without the whitespace and comments that follow it (`RETURN a.age + 1
  LIMIT 1` names `a.age + 1`; 0.9.0 and 0.10.0 refused such a query), so two items that differ only in them are refused
  as duplicate columns, and the `WHERE` of a `WITH` comes after its `ORDER BY`, `SKIP` and `LIMIT` in the HIR, so the
  lowering no longer reorders them. `trim(… FROM …)` in any form (`LEADING`, `TRAILING`, `BOTH`, with or without a
  character) is refused as `unsupported`, naming the form; `trim`, `ltrim` and `rtrim` with one argument are unchanged.
  No other plan of a supported query changes (`crates/query-cypher/tests/grid.rs` pins the outcome of about 1 600 queries).

### Fixed

- **A patch updates the structure instead of building it again** (#260, pure speedup, answers byte-identical; provisional):
  the kept structure says that its source passed `validate` (new public field `ViewStructure::source_validated`: Rust code that builds a `ViewStructure` sets it; `GraphIndex` is unchanged), so a patch validates only
  what it adds; it makes the new source graph and the index of the view from the old ones (no string sets over the whole
  graph), keeps the communities of every container whose members and links did not change and computes the others with
  the function the whole graph uses (`arqlet_layout::overview::container_clusters`, `communities::cluster_labels`), and
  structures once instead of twice; the result keeps the structure, and the rests' index is derived from the structure's
  index, so a reveal gains too. Cases it does not cover (`groups`, a grouping priority, a compacting filter, ports and bus
  data, a source never validated by an import) and every refusal take the whole-graph path, with the same messages. Native
  session, generated code-index graphs, medians of three on a loaded machine, against main with #268: a small patch at 1M
  nodes 8.3 → 2.8 s (a toggle: 2.4 s), at 300k 2.7 → 1.2 s, at 100k 1.2 → 0.6 s; reveal at 1M 3.3 → 2.4 s; a session holds the
  structure through a patch it can build on, so the peak of a large patch at 1M is 10 % above #268's (3.15 against 2.87 GB)
  ([results](benchmarks/results/incremental-structure-20261128.md), identity driver `benchmarks/scaling/patch_identity.py`).
- **A reveal no longer structures the whole source graph again** (#261, pure speedup, answers byte-identical): `partial`
  (the containers shown in part) was part of the key of the kept structure, so every reveal rebuilt communities, index
  and validation of the source graph. The structure is kept under what is shown in part (`ViewStructure::base`), and a
  reveal derives only the rests and their index. Native session, generated code-index graphs, medians of three on a
  loaded machine: reveal 7.9 → 3.3 s at 1M nodes, 2.5 → 1.3 s at 300k, 1.0 → 0.6 s at 100k; toggles unchanged
  ([results](benchmarks/results/reveal-structure-20261128.md)). A view shown in part holds the structure's view and index
  twice. Under a compacting filter the key still holds `partial`.

- **The WASM engine read every request as a JSON value before dispatching it** (`dispatch_streaming`, used by `lw_run`),
  only to find out whether it was a progressive refinement: an import's graph as a value takes several times its typed
  size, and in WASM that stays as the worker's linear memory. Only a request that names `refineProgressive` is read so
  now; answers are unchanged. A WASM `dispatch` import of the 20k synthetic graph: 145.4 → 97.2 MB of linear memory.

- **A `patch` into a view with buses draws what an import of the patched graph draws** (#228, ADR 0029 C). It started
  from the earlier drawing and drew far worse in layered views with bus lines and organic views with bus bars: on the
  generated bus meshes of #212, 1 043 and 2 091 routes through nodes where an import has none, and 1 374 where it has 36.
  Organic views with bus lines already drew the import's drawing and are unchanged; views without buses still continue
  their earlier drawing. Such a patch now takes an import's time: about the same in layered views, much longer in organic
  views with bus bars where the import runs its second routing pass (the dense view of #212: 2.0 s before, 16.5 s now;
  `benchmarks/results/patch-as-import-20261127.md`; measured before the faster second pass of #229). Revisions and stale
  checks are unchanged.

## 0.10.0 — 2026-11-27

A query and grouping release. The read-only openCypher layer grows by the scalar functions, `UNION`, maps and list
expressions, and gets an npm package of its own, `@arqlet/query`, without the layout engine; several answers it gave
wrongly in 0.8.0 and 0.9.0 are fixed. Memberships (ADR 0022) can be held together inside their container and drawn as
lanes and phases, pinned nodes and containers can stay in single pass (behind an option), a view fits into a URL as a
compact bookmark, the galaxy overview draws on a light background, and bus lines with closed containers import faster.
A cluster overview computed on a server carries the kind and weight of every edge and continues by node id after the
graph changed, and the router can search a sparse grid on large views (behind an option). Two panics on views with bus
lines are fixed, `refine` works on views with a backbone bus, and a long-form bookmark of a view with a changed shape or
direction opens again on a new import.

### Upgrading from 0.9

- **The engine version is `0.10.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again.
  Default layouts of the reference views are unchanged; the reference fingerprints are
  `fingerprints-20261126-default-0.10.0.jsonl` (14 views differ from the 0.9.0 file only in metadata;
  `layerweave-code`, which is generated from the source, has the same geometry as v0.9.0 on the same graph).
- **Some drawings differ:** views where an edge or a tap leaves an organic, radial, tree or octilinear container of a
  layered area next to a bus line, and views with `hubRefs` and region ports (see *Fixed*); membership hulls
  (provisional). With bus lines, `busTaps`, `recomputedContainers` and one line of `layoutDiagnostics` can differ.
- **Views with a backbone bus that single pass did not take:** their snapshot says `singlePass: false` and
  `abstractRouting: false`, and an edit that takes the last backbone bus out of the view stays on that pipeline (see
  *Fixed*).
- **Queries answer differently where 0.9.0 was wrong:** a `WHERE` after `ORDER BY`, `SKIP` or `LIMIT`, a label or
  properties on a repeated node variable, a grouping expression beside an aggregate, and a relationship variable bound
  by an earlier clause.
- **Long-form bookmarks:** a revision of the graph that differs from the bookmarked source only in declared shapes,
  directions, strategies, routing or ports is now the same source (as for compact bookmarks): the bookmark opens, and its
  values replace the declared ones. Before, it was refused as another graph.
- **Queries and content that are refused now:** properties named `id`, `kind`, `label`, `parentId` or `weight` beside
  the graph; an expression that reads a variable without a value; a computed value beyond 16 MiB. A map in content or a
  parameter is a map now, and a map in a JSON answer is `{"map": {…}}`. An `overview` request with an `edgeData` that is
  not a boolean is refused (it was ignored).
- **Overview texts on a light background:** the overview renderer (`createOverviewRenderer`) takes its tone from its
  clear colour (`background`, `setBackground`): above one half relative luminance it is `light` (`renderer.tone`) and
  draws the texts of its `labels` canvas dark itself (cluster and node names, the lens rim; galaxy name tags light with
  dark text). In 0.9 they were always light. A host that inverted the label canvas for a light background (for example
  with a CSS `filter: invert(1)`) must stop, or its texts turn light again.
- **Rust hosts** that build these types field by field have new fields: `Snapshot`, `LayoutOptions`, `Scene`,
  `SceneMark`, `SceneMembershipReport` and `AreaPlan`; `Request` has new variants. In `arqlet-query`: `Value::Map`, the
  `plan::Expr` variants `Call`, `Map`, `Index`, `Slice` and `Comprehension`, `plan::Op::Union` and
  `plan::Expand::rel_bound`. Overview: `Overview`, `OverviewPositions`, `OverviewRequest`, `OverviewStart` and
  `layout::overview::Previous`. In `arqlet-routing`: `Params::sparse_grid` and `SearchCounters::sparse_grids`.

### Added

- The cluster overview as a server result (provisional, #209): with `edgeData: true` the `overview` answer gives every
  edge's kind and weight (`edgeKinds`, `edgeKind`, `edgeWeight`; with `columns`, two more `u32` columns), for a host
  without the graph. `start.nodes` (`id → {x, y, r, parent?}`) continues the overview of a changed graph without a
  session: the clusters the overview added continue with their ids instead of the graph being clustered anew, new and
  moved nodes are placed anew among the others, and removed ids are reported (`continuation`). An entry's optional
  `parent` says what held the node, so that a cluster the host set smaller than its content keeps its members.
  Existing requests are answered as before. The typed `OverviewStart` now has `moved`, which the engine already took. In a session,
  `positionsOnly` answers a whole overview when `edgeData` differs from the last request's. For Rust users: `Overview`,
  `OverviewPositions`, `OverviewRequest` and `OverviewStart` have new fields, `layout::overview::Previous` has `anew`
  and `changed` (and implements `Default`).
- `sparseRepairGrid` (provisional, off, #203): on views over the repair grid's bound the default router first searches a
  sparse grid of the whole view (a line only in the gaps between boxes that matter, a cost per bend). On 24 generated
  views with containers and bus meshes the routes the router draws through boxes fell from 1 091 to 52, with fewer
  crossings, bends and shared lines in sum and 5 % longer routes; some views get more shared lines or import up to 13.7
  times slower (a second routing pass they now get), and line-node hits are not 0, so it stays off
  (`benchmarks/results/router-sparse-grid-20261126.md`). Views within the bound are unchanged. For users of
  `arqlet-routing`: `Params` has the new field `sparse_grid`, `SearchCounters` the field `sparse_grids`.
- **Galaxy style on a light background** (overview, provisional): a light clear colour (`background`, new
  `setBackground` for a host that switches themes, `tone`) draws the galaxy in ink instead of light — colours subtracted
  from the background, so clouds deepen where they overlap, darker stars, a dark selection ring, light name tags and dark
  texts. WebGPU, WebGL 2 and WebGL 1 draw it alike (`browser-checks/overview-backends.mjs`). Playground: *Light background*.
  For a dark drawing in a light page instead, `setEdgeFade(px)` (option `edgeFade`, helper `edgeFadeMask`) fades the canvas
  and its texts out at the edges with an eased CSS mask, so the page shows through. Playground: *Fade into a light page*.
- Lanes inside every container (provisional, ADR 0022 M4d): behind the parent hierarchy, or a dimension drawn as boxes, a second
  criterion `as: lanes` cuts every layered area into bands, the top level included; drawn inside each container. Playground:
  *Second structure as bands* (phases with *As lanes*, lanes inside the containers without).
- Phases (provisional, ADR 0022 M4b): with lanes first, a second criterion `as: lanes` lays its groups out one after the other
  along the flow, so that lanes and phases make a grid; drawn as bands with their names. Playground: *Phases along the flow*.
- Compact bookmarks that fit into a URL (provisional, #151): `controller.compactBookmark()` gives a view as `b1.…`
  (base64url), holding only what differs from the view as imported, every id once. `openBookmark` takes the text; on
  another revision of the graph it restores what still exists and reports `missing` ids and `ignored` decisions. Engine
  operations `compactBookmark` and `readBookmark` (read only). A 6 360-node view with 12 opened modules: 855 characters
  against 26 508 for the long form (`benchmarks/results/bookmarks-20261126.md`). The playground's *Link to this view*
  uses it; old links still open.
- `as: lanes` on the first criterion of `groupingPriority` (provisional, ADR 0022 M4a) lays its groups out as bands across the flow of
  the top level, in their declared order, instead of as containers. The scene draws them as bands
  (`membershipLanes`), the SVG viewer behind everything with the lane's name; playground *As lanes*. The report counts lanes out of
  place.
- `holdMemberships` (provisional, ADR 0022 M3b, off by default): the layout keeps a soft membership group whose shown members
  share a container together there, where that stays within a budget of crossings and bends. Snapshot `heldGroups`, report
  `held`; `holding` says why each other group is not held and what holding costs, edges against the flow included. An edit
  keeps the held groups. It costs a layout per group tried. Playground: *Hold groups together*.
- **`@arqlet/query`** (new npm package, provisional): the query-only WASM module with a loader and types — read-only
  openCypher queries over an Arqlet graph in the browser and Node, without the layout engine (1.16 MB, 0.37 MB gzip;
  `benchmarks/results/query-merged-20261125.md`). ADR 0021, M5c.
- **Query layer: functions and `UNION`** (ADR 0021, provisional): `id`, `elementId`, `type`, `labels`, `size`,
  `coalesce`, `toString`, `toUpper`, `toLower`, `trim`, `ltrim`, `rtrim`, `replace`, `substring`, `left`, `right`,
  `split`, `reverse`, and `UNION [ALL]`. `id` gives the model's string id. The query module grows by 2.2 % (gzip 2.4 %,
  `benchmarks/results/query-functions-20261125.md`). For users of `arqlet-query` as a library: `plan::Expr` has the new
  variant `Call`, `plan::Op` the new variant `Union`.
- **Query layer: maps and list expressions** (ADR 0021, provisional): map literals, list comprehension, `list[i]`,
  `list[from..to]`, `map['key']` and `+` on lists. The query module grows by 4.6 % (gzip 5.7 %,
  `benchmarks/results/query-expressions-20261125.md`). For users of `arqlet-query`: `Value` has the new variant `Map`,
  `plan::Expr` the variants `Map`, `Index`, `Slice` and `Comprehension`.
- Pins in the layered pipelines, behind `pinsInSinglePass` (provisional, off; ADR 0016 amendment, steps P1 and P2, #174):
  a pinned leaf or container of a layered area no longer takes the view off single pass, or off the hierarchical pipeline
  behind it.
  The pin chooses the node's rank and its order there and holds its place across the flow; along the flow the node
  stands in its rank's band, and the layout diagnostics say how far from the pin. Buses stay buses, and a drag that keeps
  the pin keeps the pipeline. A pinned container's inside is laid out as without the pin. Pins in organic, tree, radial
  and reversed areas are unchanged. The playground has a checkbox for it.

### Changed

- **Bus lines, faster:** where every bus of a view is drawn as lines (no bar left), the routes of the taps that run
  through boxes are no longer routed a second time; nothing draws or reads them (#150). A generated view with its
  one-bus containers collapsed imported in up to 5.5 times the time of the open view; it no longer pays for that pass
  (`benchmarks/results/bus-collapse-20261126.md`). The drawing is unchanged. `busTaps` (the routes, ports and border
  crossings kept for the taps) and `recomputedContainers` can differ, and so can one line of `layoutDiagnostics`
  ("Engine choice not tried"), which stays where that pass had left no route through a box. Views with bars are laid out
  as before, and stay slower collapsed than open.
- `arqlet-layout` (Rust): `compute_compared`, the layout for a drawing that is compared with another one.
- `openBookmark(bookmark, {force: true})` of another graph's long-form bookmark restores what the graph has and reports
  the rest (`missing`, `ignored`); before, one unknown id refused the whole restore. `openBookmark` also takes text.
- Membership hulls (provisional, ADR 0022): members that left a group's box are joined to it by a hull only where the hull
  stays compact, else marked (mark `ownBox` names the box). The moved-down parent hierarchy draws each container's
  children only, so nested levels no longer repeat one hull. In the SVG viewer hull names avoid each other and container
  titles, hulls of different dimensions are drawn a step apart, and marks sit at the bottom right, off the pin.
- Playground: the membership controls are a section of their own, *Groupings*, second in the side panel.
- **Query layer:** a map in a payload, in a session's content or in a parameter is a map; before, the payload
  and parameters refused it and the engine's query read it as null (`skippedValues`). In a JSON answer a map is
  `{"map": {…}}`.
- **Query layer:** a computed value (text or list) holds at most 16 MiB; beyond it a query stops with a limit
  error. Before, a short query could double a value until memory ran out.

### Fixed

- **Query layer, wrong answers up to 0.9.0** (#184): the `WHERE` of a `WITH` applied before the `ORDER BY`, `SKIP` and
  `LIMIT` of the same clause; it now filters what they leave.
- **Query layer, wrong answers up to 0.9.0** (#185): a label or property map on a variable written again was dropped when
  a later relationship of the same `MATCH` started at that node.
- `restore` (undo, redo, bookmarks) refused a view with a collapsed or partly shown community or group container
  ("unknown node"): containers that only the view has are accepted.
- `refine` panicked on a view with buses given as data where one bus is drawn as lines and another as a bar (organic,
  `busStyle: "lines"`; #197). An operation now takes back only what the layout had kept for the taps of the bars.
- Import and every later operation panicked (a resident session ended) on a view with a bus line where an edge or a tap
  leaves an organic, radial, tree or octilinear container of a layered area (`regionPorts`, the default; #204): the two
  layouts that place the border ports took the bus nodes out of the graph a second time. With `hubRefs` the same repeated
  step could take a region's box for a hub, so that the edges of its nodes were neither drawn nor listed as references,
  and it dropped the room between the ranks for the stubs whenever an edge left a region; such views are drawn
  differently now.
- **Query layer, wrong answers in 0.8.0 and 0.9.0:** a grouping expression used beside an aggregate could read
  null: `RETURN n.name AS who, [n.name, count(*)]` answered `[null, …]`. Grouping expressions now keep their value
  wherever they stand, and an expression that would read a variable without a value (also a property of a pattern that
  names a variable the pattern binds itself) is refused as unsupported instead of answered with null.
- **Query layer, wrong answers in 0.8.0 and 0.9.0:** a relationship variable bound by an earlier clause did not
  constrain a later `MATCH`: `MATCH (a)-[r]->(b) WITH r, a MATCH (a)-[r]->(c)` matched every edge of `a`. It matches the
  bound edge (or the bound list of a variable-length path) only. For users of `arqlet-query`: `plan::Expand` has the new
  field `rel_bound`.
- **Query layer:** `collect` stops at the value limit like the other ways to build a value, and the
  limit counts every value the same way; a node written before a relationship of its pattern can be read by the
  properties of what follows; a comprehension variable named like a variable outside the comprehension is refused (the
  parser could answer from a result column instead); a property or item of a comprehension variable is read without
  copying it. The playground shows maps in query rows.
- **Query layer:** the keys `id`, `kind`, `label`, `parentId` and `weight` are refused wherever properties come
  in beside the graph, as a session's `payload` already did (ADR 0021, M0): by `Payload::from_json` (and with it the
  query-only module and `arqlet-query`) and by a stateless `query` request with `content`. Before, such a key was
  accepted there: where the model has that property the model's value silently won, elsewhere the given one was read.
- A released drag (`move`, `finish` with `release`) of a pinned node kept the pin on a view whose options ask for single
  pass but whose graph it does not take (`can-bus`): the node stayed pinned where it was dropped. The pin is removed.
- `refine` failed on every view with a backbone bus (an explicit bus with several sources and several targets, as the CAN
  bus example; #205): where single pass did not take the view, because the options still asked for it ("Routing completion
  requires the legacy router …"), and where it did, because the check read the view without the bus's node ("missing
  dummy geometry"). It failed on an empty view too. A progressive refinement as the browser runs it
  (`dispatch_streaming`) read a view with bus lines without their nodes; it now answers as `refine` does. A view that
  fell back is refined as on the pipeline that drew it; as there before, the routing candidates may draw members of a bus
  apart when that removes conflicts.
- Snapshot of a view with backbone buses that single pass did not take: `options.singlePass` and
  `options.abstractRouting` are `false`, as on every other view that falls back (the `options` object is then written in
  full). The drawing of an import is unchanged. Such a view still tries single pass again at every edit that keeps a
  backbone bus in it (while `singlePassAuto` is on), and a released drag still keeps the drop's order. An edit that takes
  the last backbone bus out of the view (collapsing its members' containers) now stays on the pipeline that drew it, as on
  other views; `configure` with `singlePassAuto` tries single pass again. For users of `arqlet-layout`:
  `retries_single_pass`.
- A long-form bookmark (`bookmark`, `encodeBookmark`) of a view with a changed shape, direction, strategy, routing or
  port was refused on a new import of the same source as "The bookmark belongs to another graph" (#195). `openBookmark`
  and `readBookmark` (`sameSource`) now know it as the same source; bookmarks written by 0.8.0 and 0.9.0 included. As for
  compact bookmarks, a revision that differs from the bookmarked source only in declared shapes, directions, strategies,
  routing or ports is therefore no longer refused: the bookmark's values replace the new ones. `digest` is unchanged.

## 0.9.0 — 2026-11-24

A visual release: one appearance for every renderer and a metro-map style, the GPU scene renderer for large views, and
routing styles beyond orthogonal. A style (ADR 0026) colours parts and states from a theme and draws explicit buses as
metro lines with station dots; the layout strategy `octilinear` lays bus systems out as an octilinear star, and the
routing styles `octilinear`, `curve` and `bus` (fans as buses) are drawn, with bridges at crossings on request. The far
layer of large views draws with WebGPU (WebGL 2 as the fallback, ADR 0025), and the cluster overview shares it. Buses
given as data work everywhere (neighbourhood, overview, patches), a step back restores the geometry it left, phase
timings reach ELK callers, and dragging on a single-pass drawing keeps the edges at the node. Routes find their way
through narrow gaps in organic views, the overlap resolution behind it is much faster with the same output, and the
engine choice no longer routes large drawings a second time. Memberships (ADR 0022) are drawn in stages (whole, in
pieces, as marks) and a criterion can consider only some groups.

### Upgrading from 0.8

- **The engine version is `0.9.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again.
  Default layouts are unchanged; the reference fingerprints are `fingerprints-20261124-default-0.9.0.jsonl` (they differ
  from the 0.8.0 file only in metadata; `layerweave-code`, which is generated from the source, was checked on the same
  graph against v0.8.0).
- **A bus given with `taps` ignores its `edges`** (#145): it is one shared medium for drawing, trace and neighbourhood.
  Before, a non-empty `edges` beside the taps silently stopped trace and neighbourhood at the bus. `edges` is optional.
- **The cluster overview shows buses given as data as bus nodes** (#147): their ids are nodes of the overview, as with
  `busLine` input.
- **The view controller's `back` and `forward` restore the geometry they left** (#148) instead of laying the view out
  again; `keepGeometry: false` keeps 0.8's behaviour, and the result says `relaidOut` when it had to lay out again.
- **Routes may differ from 0.8 on views that 0.8 drew with routes through nodes**: the route repair now leaves through
  gaps narrower than its stub (#158), and the engine choice is not tried above a work limit (#157). The reference views
  are unchanged.
- **Membership hulls are unfilled outlines above the container frames**, and a soft group may be drawn in pieces or as
  marks on its members (scene `marks`, hull `piece`/`pieces`, report `keptBox`); drawing only.

### Added

- A membership group that is still a box (a source container that kept some members, or a dimension's container)
  draws only the members that left it, joined to the box where that encloses nothing foreign, instead of falling into
  pieces and marks (provisional, ADR 0022 §3). The report counts them as `keptBox`.
- `consider` on a criterion of `groupingPriority` (provisional, ADR 0022): a dimension works with the listed groups only
  — one document among hundreds. As the first criterion only those groups become boxes and every other node falls to the
  next criterion; held softly only they draw hulls or marks. A member of a nested group belongs to the deepest considered
  group on its path. Refused on `parent` and for a group the dimension does not declare. Playground: *Only group*.
- `organicGap` (#156, provisional, off): the gap between the boxes of an organic area (default 24). On generated bus views
  with containers, 36 or 48 left far fewer routes through boxes and often took much less time, at more area
  (`benchmarks/results/organic-gap-20261123.md`); the default stays until the quality gates accept a change.
- Release workflow (#120): a tag `vX.Y.Z` checks that every version agrees (`tools/release-check.mjs`), runs the tests
  and the dry runs, then publishes the crates and the npm packages with trusted publishing (OIDC, no stored token; npm
  provenance) and creates the GitHub release from the CHANGELOG section. Versions already published are skipped, so a
  failed run can be run again; a manual run is a dry run. One-time setup on crates.io, npm and GitHub:
  `docs/releasing.md`.
- Steps back restore the geometry (#148, provisional): the engine session keeps earlier snapshots under marks (`keep`,
  `recall`; at most 32 by default, counted in `memory`), and the view controller's `back` and `forward` recall them, so
  every box and route comes back where it was instead of being laid out again. An evicted mark or a changed graph falls
  back to laying out the decisions again (`relaidOut: true`); `keepGeometry: false` keeps the old behaviour. Sessions
  without a resident engine keep the snapshots in JS.
- Routing style `bus` (#132, provisional): an area routed `bus` draws the fans of its edges as buses: the edges of one
  source share one port and one way until they branch off, then the edges left with one target (from two edges up).
  Choosing `bus` is the explicit request; `auto` and style lists never pick it, explicit buses come first, and the
  graph keeps no new bus (`Graph::effective_buses`). Drawn by the existing bus mechanism on the finished orthogonal
  routes, so a member whose shared way would enter a node or share a line keeps its own route; one diagnostic line
  (`Bus style: …`) counts them. Selectable in the playground's routing choices.
- Bridges at route crossings (#131, provisional, `appearance.bridges`, off): where two routes cross, the later one
  passes over the other in a small half circle, computed in the scene as points, so every renderer (SVG, both GPU
  backends, React Flow, the overview) draws it alike; members of one explicit bus never hop over each other, and the
  metrics see the routes without bridges. Playground: *Bridges at crossings* in the Display group.
- Metro stations: a style may draw a node as a glyph (`glyph: 'dot'`, `glyphSize`): a station dot in the middle of its
  box, its name outside, right of and below the dot, its lines running on to the dot's middle (straight routes from
  dot to dot) and no port marks; in renderSvg, the GPU far layer (also its labels from afar) and React Flow. The
  `metro` preset uses it for stations and interchanges.
- Layout strategy `octilinear` (provisional): an octilinear star for bus systems and metro maps: the most linked node
  in the middle, branches in the eight compass directions, every line (explicit bus or edge kind) straight through the
  nodes it passes, other branches bending off by 45°. The example *Vehicle buses as metro lines* uses it with straight
  routing: every bus a straight line through the central gateway. Selectable in the containment tree.
- The GPU far layer labels from afar: where a text is too small at its own size, container titles and node names are
  drawn at a fixed screen size where they fit and do not overlap (containers first, a title following the view inside
  a large container, a halo for contrast). Before, the far layer showed almost no text. The playground's *Style* field
  is in the canvas toolbar now.
- Playground example *Metro map (lines as buses)*: a made-up city's five metro lines as explicit buses, stations in
  order, interchanges where lines meet, routed octilinear; with *Style: Metro* it draws as a metro map.
- Playground example *Vehicle buses as metro lines*: the physical buses of a made-up vehicle as explicit buses running
  through their ECUs in the order of the wiring harness, the central gateway and the body controller as interchanges.
- Routing style `octilinear` (#129): the orthogonal route with its corners cut at 45° in the scene, clear of the nodes,
  drawn alike by SVG, both GPU backends, React Flow and the overview; selectable in the containment tree. With the
  metro style it gives a metro-map look.
- Routing style `curve` (#130): the route pulled taut, then a smooth centripetal Catmull-Rom curve through its points,
  sampled in the scene; a piece that would come too near a node stays straight. Drawn alike by every renderer;
  selectable in the containment tree.
- Appearance (ADR 0026, provisional): one style for every renderer in `@arqlet/viewer/style.js`: a theme of named
  colours (also from CSS custom properties, `--arqlet-…`) and rules with selectors over the data (`edge[kind=import]`,
  `leaf`, `#id`; colours as CSS, `$token` or `auto` by kind). `renderSvg`, the GPU far layer and `toReactFlow`
  (`data.look`) draw the same colours; presets `default`, `byKind` and `light`. Without a style the drawing is unchanged.
- Metro map style (preset `metro`): explicit buses as coloured lines without arrowheads, their nodes as stations, a node
  on several buses as an interchange. The style model derives `bus`, `buses` and `interchange` from the scene's buses
  (`bind`) and gains `[key]` selectors, `auto(field)`, the node property `radius` and `arrow: 'none'`.
- The cluster overview reads a style (`overviewBuffers(…, {style})`, `setStyle`): trace, route, line and bus colours from
  its theme, cluster colours from its palette; unchanged without one.
- The cluster overview draws with WebGPU (`createOverviewRenderer(…, {device})`, ADR 0025 O2), else WebGL 2, else WebGL 1,
  with every mode (galaxy, orbit, lens, breathing, morph) as before; the playground's overview page uses WebGPU where
  available.
- The cluster overview can draw structured clusters as the scene view does (`structured: 'scene'`, `setStructured`;
  ADR 0025 O3), with the style and the trace; the overview page has a checkbox for it.
- The GPU far layer morphs to a new scene (`setScene(next, {animate})`: boxes move by id, lines fade over, texts wait;
  ADR 0025 §6, O4); the playground's GPU view morphs on every new layout. The overview page zooms on into the scene view
  of a structured cluster and back without a jump (`sceneViewOf`, `overviewViewOf`; checkbox *Zoom on into the scene
  view*).
- Scene renderer for large views (ADR 0025 V1–V2, provisional) in `@arqlet/viewer`: a far layer on the GPU, WebGPU
  first and WebGL 2 as the fallback (`createSceneGpuRenderer`, `createSceneRenderer`, `sceneBackend`), drawing the
  same boxes, routes, arrowheads, hulls and marks as `renderSvg`, with texts on a 2D canvas and picking; and a scene
  view with both layers (`createSceneView`, `openSceneView`) that switches to SVG up close (`nearPolicy`, with
  hysteresis) without moving anything. Frame times while panning and zooming: `benchmarks/results/scene-frames-20261122.md`.
- The scene view's near layer is replaceable (`near`, `svgNearLayer`, `reactFlowViewport`; ADR 0025 V4). The playground
  has a large-view mode (button *GPU*, key G; on by itself from 1 500 elements) with selection, collapse and pins; the
  React Flow example can draw large views with the GPU from afar and React Flow up close (*GPU far layer*).
- The far layer draws the trace (path in amber, the rest receding), pin dots and a hover outline as `renderSvg` does;
  lines thinner than a pixel keep their coverage as opacity, as in SVG. `toReactFlow` returns membership hulls among its
  overlays (`hulls`), and the React Flow example draws all overlays.

### Changed

- Phase timings (#152): `timings` also reports the single-pass parts of the routing (`plan`, `channelGrowth`,
  `construction`, `fallbackRouting`, `finalization`), `buses`, and for `elkLayout` the translation (`elkTranslation`) and
  a refinement (`refinement`). The ELK drop-in takes `timings: true` and exposes them as `elk.timings` after each call.
- `sharedTracks`: when shared tracks make the lane orders cyclic and the layout falls back to one without them, the
  drawing is no longer completed a second time before that fallback; same result, 1.5 s instead of 1.9–2.0 s on a dense
  flat graph (`benchmarks/results/phase-timings-shared-tracks-20261123.md`).
- A soft membership group is no longer always one hull (provisional, ADR 0022 M2b): it is drawn whole where its hull
  encloses no foreign node, else in pieces — one per container that holds its members, then by distance within one —
  and a group that falls into more than three pieces is marked member by member instead (`Scene.membershipMarks`, a dot
  in its dimension's hue in the SVG viewer). Hulls carry `piece` and `pieces`; the report adds `split`, `marked` and
  `intrudersWhole` (what the group's whole hull would have enclosed). Drawing only: no node moves and no route changes.
  The threshold of three pieces is a placeholder until it is measured (M3).
- The engine choice (routing a drawing that still runs routes through nodes again with both routing engines) is not
  tried when its estimated work (routes × grid cells over the box edges) exceeds 1 million; the conflicts are reported
  with a diagnostic (#149). A meshed bus view of 100 nodes on 30 buses given as data, organic, took 20 to 42 s and now
  0.35 s with the same output (`benchmarks/results/engine-choice-work-20261123.md`); the stored default fingerprints are
  unchanged.
- Routing style `bus`: laid out by single pass like `orthogonal`, so the fans find their shared ways in its channels
  (on six public examples, fans drawn in part from 78 of 105 to 8); the `Bus style` diagnostic counts apart the fans whose
  edges leave to different sides.

### Fixed

- The SVG viewer drew membership hulls before the container frames, whose fill hid every hull inside a container. Hulls
  are now unfilled outlines drawn above the frames and below routes and leaves (provisional, ADR 0022).
- Playground: *Only groups* is a multiple select; several groups, of one dimension or several, set `consider` per
  dimension.
- Dragging on a single-pass drawing: the edges follow the node. A drag step moved only the node's box and kept every
  route, so the edges stayed at the old place until the drop; it now routes again what the move touches (the node's
  edges and the routes into its old or new box) around the drawing as it is (`arqlet_layout::preview_move`), which stays
  a single-pass one. The drop lays the view out as before.
- Route repair: where a route's end faces a neighbour closer than its stub (narrow gaps in organic views with
  containers), the repair tries shorter stubs instead of keeping the route through the boxes (#156). Generated organic
  view, 100 nodes with 11 containers: 54 of 250 routes crossed foreign boxes, now none; with buses and 240 children, 518
  of 1 159 routes, now 18. The overlap resolution became much faster with the same output (segment index by line,
  counts per move, cached moves): 117 s to 3.5 s on 120 children; dense views still cost more than before
  (`benchmarks/results/narrow-gap-repair-20261123.md`). Default fingerprints unchanged.
- Buses given as data (`Graph.buses` with `taps`): `edges` is optional, and a bus with taps is a shared medium whatever
  `edges` holds (#145; before, listing edges beside the taps silently stopped trace and neighbourhood at the bus);
  `neighbourhood` shows a reached bus drawn as lines (`busStyle: 'lines'`) by its lines, as a bar by itself (#144);
  a `patch` keeps such buses (it dropped every bus without edges, part of #149); the cluster overview draws their bus
  lines (#147).
- `reveal` with `more` (the view controller's `showRest`) on a collapsed container shows its first page instead of
  refusing it (#146).

## 0.8.0 — 2026-11-22

A view controller for hosts and less memory. `@arqlet/engine-client` gains a headless view controller (selection,
details, search and focus, bookmarks, keyboard navigation, a look into a collapsed container, refinement on a second
engine), and the playground runs on it. Memberships cross the hierarchy (ADR 0022): groups of nodes in dimensions of
their own, drawn as hulls, and a grouping priority that lets a dimension own the view's structure. A resident session
keeps content beside the layout, logs every change in one sequence, reports and gives back its memory, moves to a new
engine, and a backend limits its sessions by bytes (ADR 0023). The import peak of a large view fell by about 40 %
(byte-identical output). The Cypher query layer (ADR 0021) is published as provisional crates and runs in the
playground; the npm engine is built without it.

### Upgrading from 0.7

- **`membershipViews` is removed** (it was provisional): use `groupingPriority` (`{"team": "overlay"}` is
  `[{"by": "parent"}, {"by": "team"}]`). Options, `configure` requests and stored snapshots that still carry it are
  refused with a message.
- **Membership hulls are rectangles by default**: `membershipHull: "polygon"` gives 0.7's outline. Drawing only.
- **The engine version is `0.8.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again.
  Default layouts are unchanged; the reference fingerprints are
  `fingerprints-20261122-default-0.8.0.jsonl` (they differ from the 0.7.0 file only in metadata).
- **The minimum supported Rust version is 1.94** (was 1.88).
- **New crates on crates.io** (provisional): `arqlet-query`, `arqlet-query-cypher`, `arqlet-query-model`,
  `arqlet-query-json`, reached through the cargo feature `query` of `arqlet-runtime` (off by default).

### Performance

- The import peak of a large view is about 40 % lower with byte-identical output (a synthetic 114k-node graph, first
  view of 100 boxes: 864 → 512 MB; 20k: 68.8 → 49.8 MB; counted heap, `benchmarks/session-memory`): large summaries get
  their room at once, a channel's ordering preferences are shared and stored as `u32` pairs, the placement's memos are
  released before the completion, and the placement works on shared ids (`arqlet_layout::id::Id`) instead of copied
  strings. Measurements: `benchmarks/results/session-memory-20261121.md`.

### Added

- A query field in the playground (provisional, ADR 0021): an openCypher query over the source graph and its content,
  run by the engine's `query` in every mode; the rows are listed, a row with a node focuses it, and "Select all" selects
  the boxes that show the nodes the answer names. The engine in the published npm package is built without `query`.
- A grouping priority (provisional, ADR 0022 M1): `groupingPriority` ranks the structures a view shows — the parent
  hierarchy (`parent`) and membership dimensions. The first criterion that assigns a node owns it, as its container in
  the view (`membership:<dimension>/<group>`); `values` decide which group of a multi-valued dimension owns a node in
  several; every later criterion is drawn as hulls, the parent hierarchy too once it is moved down. An organisation chart
  can thus be read by project instead of by reporting line. Projection only, the canonical graph untouched; the default
  (`parent` alone) is omitted, so default output is unchanged. `details` answers `groupings` per criterion; the scene's
  `membershipReport` has one entry per criterion (owner or soft, nodes owned, decided by the value order, unassigned).
  Playground: *Structure first*. A criterion's `hull` overrides `membershipHull`. Replaces the provisional
  `membershipViews` (see Breaking).
- A byte limit for a backend's sessions (provisional, ADR 0023 step R7): the sessions of a long-running
  `layout-command --sessions` process live in `arqlet_runtime::session_store::SessionStore`; with `--session-bytes N`
  the session that ran a message is weighed again (`EngineSession::heap_estimate`, cheap, no JSON text) and, while the
  sessions together weigh more than `N`, the least recently used one that holds something is dropped (never the one that
  just ran, never an empty one just opened); its next message is answered as an unknown session, and the answer of the
  message that caused it says `evictedSessions`. `{"sessions": "list"}` names the open ones. The playground backend sets
  2 GiB (`ARQLET_SESSION_BYTES`) and forgets the keys of dropped sessions.
- Moving a resident session to a new engine (provisional, ADR 0023 step R7): `session.recycle(newEngine)` exports the
  snapshot and the content from the old engine, loads them into a session of the new one and closes the old, so that
  the host can end the old worker and its memory comes back (WebAssembly never shrinks its linear memory). The view,
  the content with its revision and the change log's number move; the log's groups stay behind, so a replica resyncs.
  `load` takes `content` and `sequence` for it and reads a snapshot in one pass from text. A 3 000-node session laid out
  in full: linear memory 39.9 MB in the old engine, 9.8 MB in the new one, heap 3.9 MB.
- What a session holds, and giving it back (provisional, ADR 0023 step R7): `memory` answers the session's parts in
  estimated heap bytes (source graph, the structure's view and index, the view graph, boxes, routes, layered plans, the
  rest of the snapshot, content, change log, columns, overview), within 15 % below the counted heap; the WASM engine adds
  its live heap (`heapBytes`, counted) and its linear memory (`linearMemoryBytes`, never given back). `release` gives
  content (all or by key, logged as `dropKeys`), the change log, the columns and the overview back; the snapshot stays.
  The import trims the source graph's lists after selecting the view (a 114k graph: a session keeps 67 MB instead of
  89 MB); the change log is bounded by heap and keeps no group larger than its bound (a large payload is no longer held
  twice). JS: `session.memory`, `session.release`. `benchmarks/results/memory-release-20261122.md`.
- A change log in a resident session (provisional, ADR 0023 step R2): every change of the source, structure (`patch`)
  or content (`payload`), is a numbered group in one sequence; the new operation `change` applies a patch and a payload
  together as one group, all of it or nothing (`expectedSequence` refuses a stale one). `changesSince` answers the
  groups after a number, or `resync` when the log (bounded to 1 000 groups and 16 MB) no longer has them; `content`
  answers the whole content for a resync. A new import or `load` clears the log; the number goes on. Replaying the log
  on the snapshot it started from gives the same snapshot byte for byte and the same content (tested over seeded
  sequences). Memberships change through `patch` (ADR 0022 §5b): `memberships` adds or replaces dimensions and groups,
  `removeMemberships` removes a dimension or a group with the groups nested in it (removals first); a patch that changes
  memberships only moves nothing (boxes and routes stay, a new revision) unless a changed dimension owns nodes under the
  grouping priority, which is projected again. JS: `session.change`,
  `session.changesSince`, `session.content`; session answers carry `sequence` and `contentRevision`.
- Content in a resident session (provisional, ADR 0023 step R1): the operation `payload` sets, unsets or clears
  properties of nodes and edges (JSON values; an integer stays an integer) as one change with its own
  `contentRevision` (`expectedContentRevision` refuses a stale change). The content is kept beside the snapshot, never
  in it, and layout never reads it: serialized snapshots are unchanged. Ids the structure does not have are kept and
  counted; keys named like the model's own properties (`id`, `kind`, `label`, `parentId`, `weight`) are refused. `details`
  answers a node's or edge's `properties` and the `contentRevision`; `find` with `key` searches that property and answers
  the matched `value`. A new import starts the content empty, `load` keeps it. `session.payload`, `controller.payload`
  (refreshes `state.details`). About 740 B per node with a few properties
  (`benchmarks/results/content-memory-20261122.md`); typed columns per key are the next step if needed.
- `elkLayout` packs components as ELK does (`separateConnectedComponents`, default true, towards `elk.aspectRatio`,
  default 1.6, now read) when the top level has at least two components with edges and none holds more than half of
  the linked nodes. Flat graphs with many small components no longer stand in one tall column: synthetic flat graphs
  go from up to 4.5 to at most 1.9 times elk-rs's area, with fewer crossings (15 → 3 on one), and the 37 corpus views
  are unchanged (`benchmarks/results/elk-flat-components-20261121.md`).
- A resident session reads an import in one pass into its types, as `dispatch` already did, instead of a JSON value of
  the whole graph first, and trims the graph's lists to their length. The peak of the import's heap drops by a third
  to more than half (synthetic 2k/20k/100k: 8.2/130/1 184 MB to 2.4/69/886 MB), which in WASM is the memory that stays;
  a session keeps about 0.8 KB per node (`benchmarks/results/session-memory-20261121.md`, tool
  `benchmarks/session-memory`). Answers are unchanged. The rest of the peak is the layout of the first view.
- `reveal` takes the id of a bus given as data (`Graph.buses` with `taps` and no node): it opens the containers above
  the bus (`parentId`), so its line is drawn; with `partial` the bus's own container opens in part, its taps at the rest.
  Before, such an id was refused as an unknown node.
- A query-only WASM module (provisional, ADR 0021 stage M5c; `publish = false`): `arqlet-query-wasm` holds one graph with its payload (`load`) and answers queries (`query`) with the JSON the engine's `query` operation gives, without the layout engine: 1.08 MB (gzip 0.34 MB) in the `wasm-size` profile against 7.12 MB (1.84 MB) for the engine with `query` (`benchmarks/results/query-m5c-20261122.md`). The new `arqlet-query-json` holds the request and answer and is shared with the engine. `tools/query-wasm.test.mjs` runs the oracle's 40 supported cases through the WASM file. No npm package for it yet (ADR 0021, *M5c: the query-only module*).
- The operation `query` (provisional, ADR 0021 stage M5b; cargo feature `query` of `arqlet-runtime` and `arqlet-wasm`, off by default): an openCypher query over the source graph and the content of a resident session (ADR 0023, R1), also as a stateless `dispatch` request with `snapshot` and `content`. Answer: `columns`, `rows` (nodes as `{node: id}`, edges as `{edge: id}`), the ids once each, the size of the graph it saw, the content's revision, counts of content it ignored or could not read (a map value reads as null and is counted); `params`, `maxSteps`, `maxRows`, `maxHops` in the request; with `view: true`, `shown` maps each node to the box that shows it and each edge to the line that carries it. Errors read `query <class>: message`. `session.query` in `@arqlet/engine-client`. The playground build and the parity run (`tools/platform-parity.mjs`, `platforms.yml`) switch the feature on; native and WASM answer identically. A query sees the session's source graph, for a bounded import the selection it kept. With the feature the WASM engine is 12 % larger (`benchmarks/results/query-m5b-20261122.md`).
- The Cypher query layer runs queries (ADR 0021, stages M1 to M5a; provisional, `publish = false`, no `dispatch` operation yet): `arqlet-query` gains values, the store seam, the plan IR and a deterministic executor (three-valued logic, patterns with relationships, variable-length paths, `OPTIONAL MATCH`, `WITH`, `UNWIND`, `DISTINCT`, aggregation, `ORDER BY`, `SKIP`, `LIMIT`, checked integer arithmetic, a work budget in steps, a row limit and a hop limit); `arqlet-query-cypher` lowers decypher's HIR into the plan (the column order, which the HIR loses for aggregating queries, is read from the syntax tree); the new `arqlet-query-model` reads an `arqlet-model` graph in place with a payload table (unresolved edges are left out, payload for unknown ids is ignored and counted); the new tool `arqlet-query GRAPH.json 'QUERY' [--payload F] [--param N=JSON] [--json]` runs a query without the layout engine. All 40 supported cases of `examples/cypher/` give the oracle's rows, over a raw-JSON store and over the real model. Not yet: `UNION`, the power operator, a path variable, `RETURN *`.
- The first two crates of the Cypher query layer (ADR 0021; provisional, `publish = false`, no operation yet):
  `arqlet-query` (error classes) and `arqlet-query-cypher`, which checks a query with decypher and rejects, from its
  syntax tree, what decypher drops silently (`shortestPath`, quantified paths, `WHERE` inside a pattern: upstream #132 to
  #134), writes, `CALL`, subqueries, `=~` and unknown functions. A test runs the guard against the fixtures of
  `examples/cypher/`. Both crates are usable without the layout engine; `tools/check-query-isolation.mjs` checks it in
  CI, for the host and for wasm32. (The plan IR and the executor followed; see the entry above.)
- Memberships across the hierarchy, first slice (provisional, ADR 0022): `Graph.memberships` (dimensions of groups,
  besides the containment) and `LayoutOptions.membershipViews`; a dimension shown as `overlay` is drawn as a padded
  convex hull behind the nodes (`Scene.membershipHulls`, with the boxes it encloses and the foreign leaf boxes inside
  it), with a typed report per dimension (`Scene.membershipReport`). Nothing moves: boxes and routes are identical with
  and without hulls. Refused: duplicate dimension or group ids, an unknown or cyclic `parent`, `groups` together with a
  `hierarchy` view; unknown member ids are ignored and counted. `hierarchy` and `lanes` are accepted and reported as not
  yet applied. SVG viewer and playground (*Membership hulls*, demo *Memberships*).
- A look into a collapsed container (provisional): the read-only operation `peek` (`nodeId`, optional `limit`, default
  50) lays out the container's contents on their own as a small scene (the containers inside collapsed, at most `limit`
  direct children in the source order, the rest counted) and counts per child the edges that cross the container's
  border (`external`); the view is not changed. `session.peek`; in the view controller `peek(id)` (`state.peek`, until
  `closePeek` or the next change; not a step for `back`). Playground: *Look inside* (or Space) for a selected closed
  container.
- Refinement on a second engine (provisional): `createViewController(session, {refine})` takes a second engine for
  refinement (`workerRefineRun(worker)` for its own worker, or any `(request, {onPublication, signal}) => answer`).
  `refine({op})` (`refine`, `refineProgressive`, `structuredRefine`) runs beside the interactive steps, shows
  intermediate results throttled (`publicationInterval`), applies a result only while the view is still the one it
  started from (else `state.refined.stale`, counted in `state.discarded`), and is stopped by any change, step back,
  import or new refinement (`state.refined.cancelled`); `state.refining` names it meanwhile; `cancelRefinement()`. Not a
  step for `back`. The playground's whole-view refinement runs through it on the mode's refinement lane.
- Keyboard navigation (provisional): the view controller's `navigate(direction)` moves the selection to the nearest box
  that way (`left`, `right`, `up`, `down`), up to the container or to the first child (`parent`, `child`), between
  siblings in reading order (`next`, `previous`), or along a drawn edge (`out`, `in`), and sets `state.focus` for the
  camera; nothing opens, and it is not a step for `back`. `navigateScene(scene, from, direction)` is the pure,
  deterministic rule. Playground: arrows, Shift+arrows, `[` and `]`, Enter to open or close.
- Search, focus and bookmarks (provisional). The read-only operation `find` (`query`, optional `limit`, `nodeKinds`)
  finds nodes of the source graph by label or id (ignoring case; exact, then prefix, then word start, then anywhere),
  also inside collapsed groups, with the containers above each and the box that shows it (`FindAnswer`); `digest`
  answers the fingerprint of the snapshot's source graph. In the view controller: `find` (`state.search`), `focus(id)`
  (opens what hides the node as one undo step, selects it, `state.focus` with the bounds for the host's camera),
  `bookmark()` (the view as a value: intent, highlight, selection, graph digest) and `openBookmark(bookmark)` (one undo
  step; another graph's bookmark is refused unless forced), `encodeBookmark`/`decodeBookmark` for URLs. Playground:
  *Find* with a list of matches (a click focuses), *Link to this view* (`#view=…` in the address, opened on load).
- View details (provisional): the read-only operation `details` (`nodeId` or `edgeId`, optional `limit`) answers what
  the engine knows about a node or an edge and a host cannot see in the scene: the containers above a node, the box
  that shows it (itself, the collapsed container it is in, or none) with its absolute bounds, what a box holds
  (children, all nodes inside), its edges in and out; for a drawn line its visible ends, length, bends, bundle, and the
  edges of the source graph it stands for in its own direction and in the other (at most `limit` ids each, counts
  complete); for an edge of the source graph the line that carries it. Typed (`DetailsAnswer`), in sessions and in
  the typed protocol. `session.details(target)`; in the view controller `select(target)` keeps `state.details` up to
  date after every change, and `hover(target)` holds what the pointer is over (no engine call). Domain attributes stay
  with the host. The playground shows the details of the selected node or edge.
- A headless view controller in `@arqlet/engine-client` (provisional, request 31): `createViewController(session)` keeps
  what a user does between two scenes in one frozen state object (`scene`, `diff`, `busy`, `error`, `highlight`,
  `hide`, `canBack`, `canForward`) with `subscribe`, so a React binding is `useSyncExternalStore(view.subscribe,
  view.getState)`. Operations: `import`, `open`/`close`/`toggle`, `showRest` (the next page of a `+N more` box),
  `reveal`, `filter`, `trace`/`neighbourhood` kept as the highlight (asked again after every change) until
  `clearHighlight`, `revealHighlight`, `back`/`forward` over the view's decisions (the engine's `intent`/`restore`, one
  step each), `apply` for any other change, and `cancel` (drops the steps not started). Every step carries the
  difference between the scenes before and after it (`sceneDiff`: nodes and routes added, removed, changed). Also from
  `arqlet`. Not yet: refinement on a second worker.
- The view controller takes snapshots a host made itself (`adopt`: a drag, a refinement, a loaded document; with
  `remember` as an undo step, with `forget` for another graph), merges a follow-up into the last step
  (`apply(..., {merge: true})`), applies steps that change no decision without remembering them (`remember: false`),
  names the next steps (`backLabel`, `forwardLabel`) and can leave out the scene (`scenes: false`, for a host that draws
  from the snapshot). An import or a forgetting `adopt` no longer waits for the steps still under way; they resolve as
  cancelled. `session.load(snapshot)` continues a layout session from a snapshot.
- Third-party notices in the engine package: `@arqlet/engine-client` now ships `THIRD_PARTY_NOTICES.md`, the copyright and
  license notices of the Rust crates linked into its WASM (15 crates today: `serde`, `serde_json`, `libm`, `sha2` and their
  dependencies), generated by `tools/npm-prepack.mjs` through `tools/third-party-notices.mjs`. The packages carried
  only the project's own two license files before. A crate without a license file fails
  `node tools/third-party-notices.mjs --check`, which CI runs as a test.

### Breaking (provisional)

- `membershipViews` is removed, replaced by `groupingPriority` (ADR 0022, M1): `{"team": "overlay"}` is now
  `[{"by": "parent"}, {"by": "team"}]`; the modes `hierarchy` and `lanes` became a dimension listed first and `"as":
  "lanes"`. Options, `configure` requests and stored snapshots that still carry `membershipViews` are refused with that
  message, not read as if it were absent.

### Changed

- Decided: `elkLayout` keeps applying only the spacings a graph names. ELK's default spacings as the adapter's own were
  compared on 39 datasets and not adopted (two lines through nodes, crossings +2.9 %, bends +8.6 % for about 9 % less
  area; `benchmarks/eval/elk-spacing.mjs`, `benchmarks/results/elk-spacing-20261122.md`).
- `elkLayout` passes on the diagnostic of `sharedTracks` when the layout was computed again without shared tracks (lane
  orders cyclic for many edges), as it already did for a single pass that was not used.
- Membership hulls are rectangles by default (provisional, ADR 0022 §3): the padded bounding box of a group's boxes,
  instead of the padded convex polygon drawn so far. `LayoutOptions.membershipHull: "polygon"` gives the previous
  outline. A rectangle encloses at least as much as the polygon, so a view with overlays may report more intruders.
  Drawing only: no node moves and no route changes; views without `membershipViews` are unchanged.
- The playground runs its view through the view controller: every change, the undo stack (now also covering the
  three modes through `execute`), drags and refinement results handed over with `adopt`.
- The remembered state (`intent`) keeps the filter (`hidden`), so a step back undoes a filter.
- The minimum supported Rust version is 1.94 (was 1.88). The rule: the minimum follows what the dependencies need and
  stays well behind stable, so that toolchains pinned by companies, distributions and CI images keep working (1.94, not
  1.100: nothing needs 1.95 to 1.100; the parser planned for the Cypher query layer, ADR 0021, needs 1.94). A CI job
  (`msrv`) checks the workspace, and the WASM adapter for `wasm32-unknown-unknown`, with that exact version. Edition
  2021 is unchanged; a change of edition is a separate decision. Crates published earlier keep the version they
  declared.

## 0.7.0 — 2026-11-21

Large views read faster and denser: dense flat graphs and graphs with long edges and polyline routing lay out several
times faster, with the same drawings (pure speedups) or with single pass now also for polyline routing. Views that start abstract lift edges between containers and grid large unlinked areas by default, and
the first-view budget holds. Buses can be given as data (`Graph.buses` with `taps`) and are navigable, drawn as lines
without bars if wanted, clear of foreign boxes, and orthogonal in organic areas. New for hosts: paging through
`+N more` with a step back, child counts on scene nodes, phase timings on request, a typed drag API, and bus lines,
junctions and hub references from `toReactFlow`. Hub references draw the edges of hubs as stubs; shared tracks
(experimental) let the edges into one node share a track. The WebGL overview gains bus lines, dragging, a galaxy style,
orbit, adaptive dimming and names, and builds in steps.

### Upgrading from 0.6

- **The default drawing changes** in three places. Views that start abstract (`levelOfDetail` or `communities` set) lift
  edges between containers (`liftEdges`) and lay out areas of at least 50 unlinked children as a grid
  (`isolatedGridFrom`); graphs with polyline routing are laid out in single pass (`singlePassPolyline`). To keep 0.6's
  drawings, set `liftEdges: false`, `isolatedGridFrom: 0` and `singlePassPolyline: false`. The first-view budget
  (`levelOfDetail.nodes`) now counts an opened container as a box plus its children, so a budget opens fewer
  containers than in 0.6; raise it to keep a first view. The reference fingerprints are
  `fingerprints-20261121-default-0.7.0.jsonl` (orthogonal views without an abstract start are unchanged).
- **The engine version is `0.7.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again.
- **The WASM module imports `env.lw_now`** (the host's clock for `timings: true`). `@arqlet/engine-client`'s loader
  provides it; a host with its own loader must add `lw_now: () => performance.now()` to the `env` imports.
- **Additions to the formats**, all omitted when empty or default: `Snapshot.hubRefs`, `Scene.hubRefs`,
  `SceneNode.childCount`/`hiddenCount` (columns `nodeChildCount`/`nodeHiddenCount`), `Intent.partial`, the options
  `hubRefs`, `sharedTracks`, `singlePassPolyline` (written only as `false`) and `communityHubs.top`, the request fields
  `timings` and `reveal.more`, and the operation `pin`. Rust: `LayoutOptions::lift_edges` is an `Option<bool>`
  (`lifts_edges()` gives the effective value); exhaustive struct literals of `LayoutOptions`, `SceneNode`,
  `CommunityHubs` and `Intent` need the new fields (or `..Default::default()`).

### Changed (default)

- **Polyline routing in single pass** (`singlePassPolyline`, on by default; `false` restores the fallback): `polyline` and
  `roundedPolyline` are laid out orthogonally and pulled taut by the scene, as before, but a graph with them no longer
  falls back to the pipeline before single pass. On 36 benchmark datasets with polyline routing: crossings −16 %, bends
  −2 %, time −29 %, no route through a node; workflow-dag gets its orthogonal single-pass drawing (crossings 136 → 553).
  Orthogonal output unchanged. Measurements: `benchmarks/results/polyline-single-pass-20261121.md`.

### Added (experimental)

- `sharedTracks: "target"` (provisional, off by default; request 27): in the last channel before a node, the edges into
  that node share one track (one bend per group in the coordination, segments of a group may overlap), and the placement
  makes room for the shared tracks only. When the shared bends make the lane orders cyclic for many edges (groups
  interleaved in narrow gaps, as in a dense flat graph), the layout is computed again without groups (diagnostic). 41
  datasets: no error, no route through a node;
  18 change (area 94–100 %, crossings +0.4 % and bends −3.6 % on the smaller ones). Measurements:
  `benchmarks/results/shared-tracks-20261121.md`. Output without the option is byte-identical.

### Performance

- The rule that bends of one channel keep a track apart is answered by a range query instead of listing every pair of the
  channel (1.49 million on a dense graph); the output is byte-identical. Measurements: `benchmarks/results/channel-overlaps-20261121.md`.
- Indexes instead of scans by edge and node id, and a channel's slots by a range query over its lanes; output
  byte-identical (same file).
- Dense channels: the order of a channel's lane changes is found without copying the order or reading a full cost
  matrix along columns, and a channel's cross-flow pairs are built into their map at once; the output is byte-identical.
  Measurements: `benchmarks/results/dense-channels-20261121.md`.
- The constructive search finds the lane changes of a corridor in two sweeps instead of a scan from every lane (linear
  instead of quadratic in the lanes); the output is byte-identical. The default single pass does not use this search and
  is unchanged. Measurements: `benchmarks/results/lane-sweep-20261121.md`.

### Added (phase timings)

- `timings: true` on any request (provisional) adds `timings` to the answer, in ms: `total`, `layout` (every layout in
  the request) and its phases `placement`, `organicStress`, `separation`, `repair`, `portResolution`, `routing`; through
  `dispatch` and resident sessions alike. The core reads no clock of its own: the host installs one
  (`arqlet_model::clock`, re-exported as `arqlet_runtime::clock`); the native binaries use `Instant`, and the WASM module
  imports `env.lw_now` (the loader `wasm-client.js` passes `performance.now`). A host with its own loader must provide
  that import now. The times are only reported: the output is the same with and without (15 fingerprint views
  identical).

### Added (scene counts)

- `SceneNode.childCount` and `hiddenCount` (provisional): a container's children in the view (added communities and
  groups count; a partly shown container counts those in its rest too) and how many of them are not drawn (all of them
  when collapsed, those in the rest when shown in part); omitted for leaves and when every child is drawn. A host can show
  "12" on a collapsed box without a copy of the graph. The columnar scene carries them as `nodeChildCount` and
  `nodeHiddenCount` (`NONE` when absent).
### Added (drag API)

- A typed drag API in the session (provisional): `session.drag(nodeId, position, {others})` returns a handle with
  `move(position)` (positions that arrive while a step is computed replace each other; only the newest is sent),
  `drop({release, settle})` (the node stays pinned where it was dropped, or released; `settle` lets force-directed areas
  settle afterwards) and `cancel()` (back to where it was), plus `active`, `stats` and `begun`; `session.pin(nodeId,
  position?)` and `session.unpin(nodeId)`. Positions are in the parent's frame, as `toReactFlow` gives them. Works with
  resident sessions and with a snapshot sent per request.
- Engine operation `pin` (provisional): `{nodeId, position?}` pins a node (default: where it is), `{nodeId, unpin: true}`
  releases it; through `dispatch`, so in all three deployment modes (backend allowlist updated).
- `toReactFlow(scene, {draggable: true})` marks leaves draggable (containers never), for a host that passes React Flow's
  drag events to `session.drag`.

### Added (React Flow)

- `toReactFlow(scene, {overlayNode})` returns what is neither a node nor an edge between nodes, in flow coordinates:
  `busLines` (bars and their taps), `junctions` (where shared bus lines branch) and `hubRefs` (stubs and labels of hub
  references); before, a React Flow host lost them. With `overlayNode: true` one inert node of type `arqletOverlay` over
  the scene's bounds carries them (`data.origin` turns flow into node coordinates), so a host draws them with a node type
  instead of a viewport portal. Types in `react-flow.d.ts`.

### Fixed (first-view budget)

- `levelOfDetail.nodes` counts the boxes as drawn: an opened container stays a box (its frame) and adds its children;
  before, it was counted as replaced by them, so every opened container added one box over the budget. A first
  view that cannot keep its budget (the top level alone is larger, or its edges are) says so in `layoutDiagnostics`
  ("First view: N boxes, M over the node budget of B: …"). The older `initial_collapse` (import `limit`) is unchanged.
### Fixed (bus lines)

- Bars and taps keep clear of the boxes: a bar that would lie over a box that is neither a bus, a member nor a container
  around it moves to the nearest free lane; a tap that would pass another box (another member of its bus too) takes
  another place along the stretch it shares with the bar, bends around it (an L or a Z), or follows a short orthogonal
  search on a grid of the nearby boxes' edges. In an area that is not layered, `busStyle: trunk`/`lines` lays a bus out
  as a bar and turns it into shared lines along the bar's middle (no diagonal lines any more). Issues found on the taps'
  hidden layout routes, which are never drawn, are dropped. Default output unchanged.

### Added (bus lines)

- `busStyle: "lines"` (provisional): every bus as shared lines with junctions, never a bar; a bus with no member above
  it in its bus tree (a root bus, a backbone) takes the member on the most buses as its head. `trunk` and `lines` now
  also draw buses given as data (`Bus::taps` without a node). Playground: Routing → *Buses*.
- A tap at a member hidden in a collapsed container attaches to that container, once per bus and container (the view
  projection remaps the taps; a bus inside a collapsed container is hidden with it). Before, such buses fell back to a
  bar; now none does in `trunk` or `lines`, with bus nodes or with taps-only input.
### Changed

- **Default:** in views that start abstract (`levelOfDetail` or `communities` set), an area with at least 50 children
  without an edge to a sibling lays them out as a grid (`isolatedGridFrom` unset now means 50 there; `0` turns it off).
  Opening a container of many unlinked children inside a community gave one tall column, now a grid. Views without an abstract start are unchanged (15 fingerprint
  views identical). `LayoutOptions::isolated_grid_threshold()` gives the effective value.
- **Default:** `liftEdges` is on in views that start abstract (`levelOfDetail` or `communities` set, `liftEdges`
  unset): edges between opened containers are drawn between the outermost containers they differ in, one route per
  pair. `liftEdges: false`
  keeps the earlier drawing; views without an abstract start are unchanged (15 fingerprint views identical).
  `LayoutOptions::lift_edges` is an `Option<bool>` now; `lifts_edges()` gives the effective value.

### Added

- Buses as data (provisional): a bus given in `Graph.buses` with `taps` and no node of its own, as a host holds bus
  membership, is crossed by `trace` and `neighbourhood` as a shared medium (as a `busLine` node is), and `filter` hides
  it by its id or hides a member's tap (`arqlet_layout::with_bus_nodes`). Documented on `Bus::taps` as an input.
- Paging through `+N more` (provisional): `reveal` with `more: {container, count}` shows the next `count` children of a
  container shown in part, in the graph's order; on the last page the container is whole again, without its rest. The
  playground shows the next 12 on a click on a `+N more` box (Shift: all at once, as before).
- A step back over a reveal: the remembered state (`intent`) keeps the containers shown in part (`partial`), and
  `restore` takes them and their rests (`rest:<container>`), so undo returns to the page before; before, a restore
  after a partial reveal was refused ("unknown node").
- `communityHubs.top` (provisional, also the overview's `hubs.top`): a relative hub threshold, a share of a container's
  linked children with the most links (`0.01`: the top 1 %, at least one; ties by the children's order), beside the
  absolute `minLinks`, so a threshold scales with the container instead of leaving no community at all.
- `hubRefs` (provisional layout option, unset): an edge of a node with at least this many edges in the view is not laid
  out or routed but drawn as a short stub at its other end, named after the hub (out of the right side for an edge to
  the hub, into the left for one from it), as a wiring diagram refers to another sheet (`Snapshot.hubRefs`, scene
  `hubRefs`; the SVG viewer draws them, a trace marks them). The channels between ranks keep room for the stubs and
  names. Not yet: grouping the
  stubs of one node, a hub's own side of the references.
- Adaptive edge dimming in the WebGL overview (`edgeDimming`, on): the renderer estimates how many edge lines lie over a
  pixel on average in what is visible (their length on the screen over the area) and makes each line fainter the more
  there are, so thousands of overlapping lines no longer add up to a white tangle in the galaxy style; zoomed in, they
  come back.
- Names of nodes when zoomed in (provisional, `labelsOf` options `names`, `details`; `renderer.setNames`): every node
  whose disc is 6 pixels across or more on the screen (zoomed in, or near in the orbit) is named beside it; with details
  also its kind and how many edges it has (`degreesOf`). Overview page: *Names of nodes when zoomed in* (on), *… with
  kind and links*.
- Orbit, a pseudo-3D view of the WebGL overview (provisional, `renderer.setOrbit({yaw, pitch, depth})`): every point
  gets a depth from a smooth field at the scale of the clusters (what lies close together, a galaxy, lies at a similar
  depth) plus a little of its own, the drawing turns around the view's centre and is seen in perspective, so clusters lie
  at different depths and pass each other when it turns; the same in both vertex shaders (lines stay on their stars) and
  in JavaScript for picking and labels (`orbitDepth`, `orbitPoint`). Under the orbit a drag turns the drawing and
  Shift-drag pans. Overview page: *3D orbit*. The layout stays two-dimensional.
- Cosmic motion in the galaxy style (provisional): when idle, instead of breathing, every point turns a little around the
  drawing's centre by a slowly oscillating angle that differs with its distance (the galaxies seem to rotate and shear
  against each other; bounded, it never drifts), the same field for stars and line ends so lines stay on their stars,
  and the stars twinkle on phases of their own; it fades in and out with the idle breath. Galaxy lines are fainter and a
  darker shade of their cluster's colour. In the overview page a collapsed cluster can be dragged directly.
- Overview built in steps (provisional, overview page, *Rough overview first, then bloom*): for a graph with a
  containment hierarchy larger than 600 nodes, a rough overview of its top levels is laid out first (at most 600 nodes; a
  cut container stands for what it holds with a radius for its leaves, and only the strongest lifted edges, two per node)
  and shown at once (natively a few hundredths of a second for the synthetic code indexes of 10 000 to 100 000 nodes,
  whose whole overview takes 0.3 to 2.7 s on a heavily loaded machine, see
  [results](benchmarks/results/overview-progressive-20261120.md));
  when the whole overview is done, every node starts at its rough ancestor's place and moves to its own, so the clusters
  bloom out of the rough picture. `apps/playground/progressive.js` (`coarseGraph`, `bloomStart`), tested.
- Galaxy style of the WebGL overview (provisional, `createOverviewRenderer(..., {galaxy})`, `setGalaxy`): clusters as
  clouds of light (a Gaussian glow, fainter the deeper the cluster, so nested clouds add up towards their cores), a
  collapsed cluster as a brighter glow, every leaf as a star (a bright core in its own glow), every edge as a faint line in
  its source cluster's colour; light is added (additive blending), so where many edges and nodes meet the drawing grows
  brighter. Positions are the overview's as before. Overview page: *Galaxy*. In the galaxy style a cluster is named in
  its middle on a dark tag with a dot of its colour (`labelsOf` option `galaxy`, labels carry `colour`); a single root
  around everything is left unnamed. Turning the style on in the overview page also loosens the forces (gravity 0.05,
  repulsion 0.1, gap 3; fields the user changed are kept), so the clusters fray out into clouds; turning it off gives the
  defaults back.
- Bus lines in the cluster overview (provisional): a node of shape `busLine` is a line instead of a disc
  (`Overview.busLines`, also in `positionsOnly` answers and the columns' description): horizontal or vertical, whichever
  its members in its own cluster spread more along, through their centroid, from the first to the last one's
  projection; every member taps it at its projection (a member in another cluster at the line's end). No roots or
  trigonometry, the same on every platform and for any thread count. The WebGL overview draws thick orthogonal
  connectors instead of the disc and the edges to it: the line, from each member a stub at its rim that runs at a right
  angle to the line (an L to the end for a member beyond it), a square junction at the line; amber on a path through the
  bus, white when selected; a bus is picked by its bar where no disc is
  (`pickNode`, new `busLinesOf`) and named above the middle of its bar. The overview page offers *Vehicle network, bus lines* (371 nodes, 40 buses,
  made up, `benchmarks/generate.py vehicle_network`) and the two vehicle examples.
- `busRows` (provisional overview option, off): after the forces, the members of every bus line that a cluster holds
  stand in one row on the bus's line (across x or y, whichever they spread more along, in the order they lay), the
  bus's own disc beside the row; the separation then makes room for the other children. The same for any thread count.
  Overview page: *Members of a bus in a row on its line*.
- Moving a node in the overview (provisional): `start.moved` (node id → new centre) lays the overview out from the
  previous places with each moved node held where it was put; its cluster settles around it with cool forces (d3's
  fixed positions; the others follow and make room without arranging themselves anew) and is not centred again.
  A moved cluster takes what it holds along. `bindOverviewNavigation` takes `onNodeDrag(i, x, y, phase)` and
  `draggable(i)`: by default a drag that starts on a leaf moves it (`move`, `end`), any other drag pans. The overview page
  moves the selected cluster with all it holds when a drag starts inside it, else a leaf, and previews the move under the
  pointer; it settles at the release.
- Neighbours follow while dragging in the overview (provisional): the overview page sends the latest pointer place
  while dragging, one request at a time, and draws each answer (the next one settles on from there), so the cluster gives
  way during the gesture; *Neighbours follow while dragging* turns it off. A cluster whose child was moved (or that holds
  one) is centred on its children again and its parent moves it as far (`Arrangement::shift`), so the moved node keeps
  its place while a node dragged out of its cluster no longer inflates the cluster's disc around its old centre.

## 0.6.0 — 2026-11-19

Physical buses and large graphs. A node of shape `busLine` (CAN, LIN, FlexRay, Ethernet) becomes a bus line of the view:
a bar past its nodes with square taps, or with `busStyle: "trunk"` a shared line from its head; bus networks read as
trees from their gateway or their middle, stay trees when zones collapse, and traces cross them. Large graphs start
abstract and stay responsive: a first-view budget (`levelOfDetail.nodes`/`edges`), lifted edges between containers,
columnar scenes for sessions, a shared prepared source, and indexed projections (a 1 000 000-node import 22.5 s → 10.6 s,
a toggle in its session 8.5 s → 2.5 s). Hosts can precompute communities and imports as library calls and leave the
source graph out of the answers (`omitSource`). New defaults give stacked containers and loops their room and place
organic areas with forces; an organic area above 300 children is laid out instead of refused.

### Upgrading from 0.5

- **The default drawing changes** where the new defaults act: `sharedBorderRanks`, `alignStacked`, `loopSpace` and
  `organicForces` are on (see *Changed*). To keep 0.5's drawings, set the four options to `false`; they are written into
  a snapshot only when `false`. The reference fingerprints are `fingerprints-20261119-default-0.6.0.jsonl`.
- **The engine version is `0.6.0`**: edits of a snapshot from an earlier engine are refused, so import the graph again
  rather than continuing a 0.5 snapshot.
- **An organic area above 300 children is laid out** (by the scalable stress, up to 2 000) instead of refused, and the
  snapshot records `scalableStress`.
- **Additions to the formats**, all omitted when empty or default, so earlier documents read unchanged: the node shape
  `busLine` (columns code 3); `Bus.taps`, `Bus.kind`, `Bus.parentId`; `Snapshot.busLines`, `Snapshot.busTaps`,
  `Snapshot.sourceDigest`; `Scene.busLines`; the options `busStyle`, `isolatedGridFrom`, `liftEdges`,
  `routeSearchWindow` and `levelOfDetail.nodes`/`edges`. Rust: exhaustive struct literals of `LayoutOptions`, `Bus` and
  `Snapshot` need the new fields (or `..Default::default()`); `Snapshot.source_graph` is an `Arc<Graph>`.

### Added

#### Bus lines

- Node shape `busLine` (provisional): a physical bus (CAN, LIN, FlexRay, …) as a node keeps its box for the layout and is
  drawn as a bar past the nodes its edges attach (`Snapshot.busLines`), with the edges as square taps onto the bar. The
  bar lies across the flow of its area, or along the axis its nodes spread on; it stops short of other boxes and of a node
  on its own line; bars that would overlap take parallel lanes away from their nodes. Applied on every snapshot an
  operation answers, so refinement and edits keep it; the scene, the columns, the SVG viewer and the playground's shape
  menu know it. Examples *Vehicle buses (bus lines)* and *Vehicle buses, organic* (made up).
- A network of `busLine` nodes reads as a tree (provisional): for the layering, the bus edges are turned so that in every
  connected network the node on the most buses (the earliest in the graph on a tie) is the root, and every bus edge
  points from the end a breadth-first search reaches first to the one it reaches later. A gateway stands above its
  buses, a node on one bus below it, a node on two buses below both; the edges keep their logical direction in every
  output. In *Vehicle buses (bus lines)* the central gateway heads its three buses and the body controller its LIN bus.
- `trace` follows the edges of a `busLine` node both ways (a bus is a shared medium), so a path runs node → bus → node;
  other edges keep their direction.
- Bus lines are a view (provisional, ADR 0019 view model): the source graph keeps a `busLine` node with its edges; the
  view (`Snapshot.graph`) leaves them out and keeps a `Bus` with `taps` (one per edge: edge, node, direction, kind) and the
  bus's label, kind and parent. The layout sees the bus as a node again; `Snapshot.busLines` holds each bar and its taps'
  points (absolute, in each edge's direction), `Snapshot.busTaps` the taps' layout state for the next operation, the bus
  box stays in `busBoxes`. Every operation continues the layout with the bus nodes and answers the view
  (`expand_bus_lines`/`apply_bus_lines`). The scene has `busLines` (id, label, kind, bar, taps) instead of a node with a
  bar; the columns carry them, the SVG viewer draws them (selectable, traced by the bus's and the edges' ids), and a trace
  or neighbourhood marks the bar and taps it runs over.
- Root of a bus tree (provisional): a node on three or more buses (a gateway) as before; without one, the middle of the
  network (the member whose farthest member is nearest; above 2 000 members the middle of a longest path), which may be a
  bus. A trunk without gateways stands on top with its branches below; zones hang below their backbone, and a unit on two
  zone buses below both. Examples *Vehicle trunk bus (no gateway)* and *Zonal vehicle (zones, redundant unit)* (made up).
- `busStyle: "trunk"` (provisional option, default `bar`): a bus kept as a `busLine` node is drawn without a bar and
  without a rank of its own, as one shared line from its head (the member nearest the root of its bus tree) to every
  other member, an explicit bus (ADR 0005) with junction dots. Each line carries its tap's id and runs in the tap's own
  direction; refinement, toggles and traces keep it; switching back to `bar` restores the bars. A bus at the root of
  its tree (a trunk without gateways, a backbone) has no head and keeps its bar. Playground: Routing → *Buses*.
- Bus trees keep their roots whatever is collapsed: the roots are found on the whole graph and each is shown by the
  visible node that holds it (`LayoutOptions::bus_roots`, internal; `Snapshot.busTaps.roots` for continuations), and an
  edge between two members of a bus network that joins no bus (as to a collapsed zone that holds a bus) follows the tree.
  A collapsed zone now stands below its backbone instead of at the bottom.
- An organic area above the dense bound of 300 children is placed by the scalable stress (up to 2 000) when no stress was
  chosen, instead of being refused; above 2 000 it is refused with that bound. The snapshot records `scalableStress`.
  Areas within the bound are unchanged. Organic rings of 500, 1 000 and 2 000 nodes imported in 0.8, 1.5 and 3.4 s on a
  heavily loaded machine ([results](benchmarks/results/organic-fallback-20261119.md)).

#### Large graphs and hosts

- `liftEdges` (provisional, off): an edge whose ends are not siblings is drawn between the outermost containers its ends
  differ in, and the edges of one pair of containers as one route with their weights in both directions; edges between
  siblings stay. synthetic-20k with `levelOfDetail: {nodes: 300}`: 1 126 instead of 7 730 drawn edges, no line–node hits
  instead of 10 775, 33 940 crossings instead of 8.4 million, 1.6 s instead of 7.2 s
  ([results](benchmarks/results/lift-edges-20261118.md)).
- `levelOfDetail` takes a budget (provisional): `nodes` and `edges` bound the first view of an import, which opens
  containers level by level while it stays within both; edges are counted as drawn (one per pair of collapsed ends). With
  `nodes` and no `communities`, containers with more children than the budget are divided into communities, so a flat
  graph starts collapsed too. synthetic-20k (22 819 nodes) with `{nodes: 1000, edges: 2000}`: 94 boxes and 2 000 edges in 4.2 s;
  a flat graph of 20 000 nodes with `{nodes: 300}`: 300 boxes in 41 s (loaded machine)
  ([results](benchmarks/results/first-view-budget-20261118.md)).
- `routeSearchWindow` (provisional, off): a constructed layered route searches the lanes across the flow only near its
  ends (as far across as it reaches along the flow, at least 16 tracks) and over the whole width only when it finds no
  way there. A search over the whole width is quadratic in the boxes across the drawing (4 000 lanes in a 5 000-node
  view). The same metrics on every dataset of the benchmark set; on synthetic-20k slightly fewer crossings and bends, and
  half the time (5 000-node view: 47 s → 22 s). `benchmarks/eval/search-window.mjs` compares it with the default
  ([results](benchmarks/results/route-search-window-20261118.md)).
- `isolatedGridFrom` (provisional, unset): `isolatedGrid` only in the areas with at least this many children that no edge
  joins to a sibling, so a container opened with hundreds of unlinked members is a grid instead of one long column while
  every other area keeps its default layout. At 50 every dataset of the benchmark set keeps its metrics; `isolatedGrid`
  everywhere changes five of them (line–node hits on `mixed-large`, more crossings on `workflow-dag`).
- Precomputing for a host (provisional): `communities` (operation; `arqlet::community_groups`; npm `communityGroups`)
  answers the groups and communities a view adds as the `groups` option takes them (node id → path of labels). Computed
  once in a backend and given back as `groups`, the view gets the same members and labels without Louvain (the
  containers are of kind `group`). `arqlet::import` and npm `importGraph` (with `omitSource`) run the import as a
  library call. Tests `community_groups.rs`, `precompute.test.mjs`.
- `omitSource` (provisional, import): the snapshot leaves the source graph out and carries its fingerprint
  (`sourceDigest`); later requests on it bring the graph as `source`, checked against the fingerprint, and their answers
  leave it out again (an answer whose source changed carries the new one). At 1M the import's answer is 7.3 MB instead
  of 187 MB.
- **Columnar scene (ADR 0019 step 4, provisional):** a resident session answers `columns` with the id tables and keeps
  the scene's numbers as columns (`f32` bounds and route points, `u32` indices); `session.columns()` in JavaScript reads
  them as views into WASM memory, as transferred copies from a worker, or builds them from the scene for a backend
  (`columnsOfScene`). WASM export `lw_session_column`. The overview too (opt-in `columns: true`, WASM export
  `lw_session_overview_column`): `x`, `y`, `r`, `parent`, `kind`, `edges` and `links` as typed arrays. Measured against
  the JSON answers ([results](benchmarks/results/columns-20261118.md), load 4 to 2, one run per size): the scene is
  3.3–3.7× smaller and 1.8–8.6× faster to the page, an overview continuation 1.7× faster but larger in bytes. The columns
  cover the whole scene: nodes, routes (kind, two-way weight, bundle members too), ports, boundary crossings, labels, rows,
  conflicts and junctions. The SVG viewer draws columns (`renderSvg(host, columns)`, `sceneOfColumns` in
  `@arqlet/viewer/scene-columns.js`) with the same markup; in Chrome the page's total for a scene is 1.4× (107 boxes) and
  1.07× (10 000 boxes) smaller, all of it the engine call ([results](benchmarks/results/columns-20261118.md), load 18.7).
  The overview page has a "typed arrays" box. Benchmark:
  `benchmarks/protocol/measure-columns.sh`.

#### Playground and tools

- Playground: **Live** (organic areas keep settling, animated): turns on force-directed behaviour and follows every change
  with bounded `settle` calls, one animated frame each, until the engine reports convergence (at most 60 calls). Each
  call goes through `execute()`, so it runs in the split, browser-only and backend-only modes, and a stale answer is
  discarded as for any edit. Each frame is a preview; the converged one is repaired. An import in live mode animates
  from scratch: it keeps the stress placement, then the forces are switched on and the settling draws the way into their
  equilibrium (petri-net-shapes: about 60 frames, 2.7 s in the split mode).
- `tools/readme-examples.mjs` takes `--options`, `--out` and dataset names, for before-and-after images.

### Changed

- **Default:** `sharedBorderRanks` and `alignStacked` are on: free space beside stacked containers. In a container across
  its parent's flow the border nodes share the first or last rank with the side nodes instead of opening one of their
  own, which held only a long-edge dummy; and an edge that is the only one between two containers of adjacent ranks (a
  stack, such as the subnets of a zone) forms a block of the placement across the flow with priority, at the ports the
  containers' plans give, so the stack stands flush and its edges run straight. Decided in the plan, not by moving
  boxes afterwards (a pass that did, `straightenOffsets`, added crossings it could not see and was dropped).
  cloud-architecture 114 → 108 bends and 7.1 % smaller, org-chart 2 bends fewer and 9.8 % smaller, synthetic-2k 12
  crossings and 35 bends fewer at 1.3 % more area, arqlet-pipeline 2 bends fewer at 0.3 % more area; every other dataset
  unchanged ([measurement](benchmarks/results/cross-axis-space-20261115.md)). New reference fingerprints:
  `benchmarks/results/fingerprints-20261115-stacked-default.jsonl` (4 of 15 views changed; with both options `false`
  the geometry equals the 20261114 reference).
- **Default:** `loopSpace` is on: the loops of a node take a corner where no other box lies in their way, in every area
  (before only in organic ones with `organicForces`); they take no part in the placement. synthetic-2k 8 bends fewer, every
  other dataset with the same crossings, bends and area (state-order draws its loops at other corners). New reference
  fingerprints: `benchmarks/results/fingerprints-20261115-loop-space-default.jsonl` (state-order changed; with
  `loopSpace: false` the views equal the stacked-default reference).
- **Default:** `organicForces` is on: a fresh organic placement continues after the stress with forces in the manner of
  d3-force (springs between where the edges end, many-body repulsion, box collision, a push off straight edges, and a pull
  toward the centroid that weakens with the number of children). Taken per area only where the children are connected
  and the straight edges cross no more often and pass through no more boxes, nested ones included; a fresh layout that
  keeps a geometry issue is laid out again without the forces. A node's loops in an organic area take a corner where no
  neighbour lies. A force-directed drag and `settle` relax with the same forces. petri-net-shapes 41 % smaller and 5×
  faster, mixed-layouts 5 crossings to 0 and 22 % smaller, organic-50 40 % smaller, organic-200 5 crossings to 2,
  self-loops 4 % smaller; every other dataset and every fingerprint view unchanged (can-bus was 0.25 % larger until an
  area in a layered parent kept the stress at a tie of crossings and boxes in the way when the forces took more room)
  ([measurement](benchmarks/results/organic-forces-20261114.md)). `organicForces: false` restores the earlier placement.

- The import's selection, its collapsed containers and the budget walk the structured graph by index (`GraphIndex`,
  built once): a 1 000 000-node import 16.5 s → 10.6 s, byte-identical
  ([results](benchmarks/results/import-index-20261118.md)).
- The import of a large graph: an abstracting import reuses the structure (communities) its selection computed, the
  selection and `validate` walk ancestors once (linear), edge-port bindings are found by maps, a typed request field is
  read without a copy, and an `import` is read from its text in one pass. A 1 000 000-node import: 22.5 s → 15.8 s;
  byte-identical ([results](benchmarks/results/import-prepare-20261118.md)).
- A view's projection walks the structured graph by index (`arqlet_model::GraphIndex`, kept with the structure;
  `arqlet_view::project_indexed`) and copies an edge only when the view keeps it. A toggle in a session of a 1 000 000-node
  graph: 3.9 s → 2.5 s on the same machine and load; byte-identical
  ([results](benchmarks/results/sessions-indexed-20261118.md)).
- Resident sessions keep the prepared source (ADR 0019 step 3): the snapshot's source graph is shared (`Arc`), and the
  view's structure (groups, communities) is kept with the snapshot (`Snapshot.structure`, not serialized) and reused by the
  next view of the same source and structure options; a structured view projected once is not validated again. Opening a
  container in a session of a 1 000 000-node graph: 8.5 s → 3.8 s; byte-identical answers
  ([results](benchmarks/results/sessions-prepared-20261118.md)).
- The projection of a view (`arqlet_view::project`) checked for every collapsed container that it has children by a
  search of all nodes, and walked from every node and edge end to the root by id lookups; both are computed once now, and
  two more searches of all nodes per id (pulled containers at import, pins) use a set. A first view of a 300 000-node
  graph: 24 s → 6.4 s, of 1 000 000 nodes: 71 s → 23 s, opening a container there 74 s → 14 s; byte-identical output.
  `benchmarks/scaling/series.py` measures overview, first view and opening a container from 20K to 1M nodes
  ([results](benchmarks/results/scaling-series-20261118.md)).

- With `organicForces`, `settle` takes its steps as previews of the forces (no repair in between, as the steps of a
  force-directed drag) and repairs the step that converges; the settling then counts as converged. Without a held node a
  step keeps the drawing's centroid. Before, the repair and the relaxation worked against each other and a continuation
  shifted the drawing at every step (it is translated when a node passes the margin, never back), so settling did not
  converge (petri-net-shapes swung by 80 units, mixed-layouts crept by 70 a step; with the stress model up to 1300). Now
  petri-net-shapes converges in 5 calls, mixed-layouts in 8, organic-50 in 24, each call 8 to 40 ms.

- Settling cools: each call of one settling takes 0.9 of the step of the call before (the report counts the calls as
  `round`), as a force simulation cools, so that it converges instead of swinging. On the organic examples within 4 to
  43 calls (organic-100 did not converge in 60 before).

- `organicForces` leaves out an area whose child containers hold containers themselves: the edges deep inside them are
  what the choice before the repair cannot foresee, and such a drawing kept an issue and was laid out a second time
  without the forces (mixed-large: import 2.0 s, now 1.1 s as before the forces; every other result unchanged).

- The geometric repair resolves ports faster: the per-edge parts that depend on the graph only (the flow sides' common
  area and axis, the source's area mode, the end sides) are computed once, ends are read by index, and loop corners only
  for the nodes a trial asks for; it keeps the boxes between the trials of a repair and reads only the changed ones again,
  computes the sort keys of a side once and the ids of automatic ports once per edge end. mixed-large's layout
  1147 → 808 ms with byte-identical output ([measurement](benchmarks/results/port-resolution-20261115.md)).

- A step of a drag repairs within its local budget also for the lines into containers (`nestedEdgesByDetour`), whose own
  budget it used to take: drag steps on mixed-large 0.7–0.85 s → 75–154 ms; the finish does the rest
  ([measurement](benchmarks/results/drag-steps-20261115.md)).

- The end of a drag on a nested organic drawing: an organic root moves as a whole off its wall before the repair, the
  moderate repair of the lines between children counts its scans on its own, and the full repair after a drop runs only for
  conflicts the detours do not draw around. mixed-large's gesture 4.9 s → 1.3 s (3.8 s → 2.4 s with force-directed
  behaviour), with fewer crossings and less area, no issue left; without force-directed behaviour more bends until the
  background refinement ([measurement](benchmarks/results/drop-repair-20261115.md)).

- The preview steps of a settling keep their straight edges straight instead of drawing detours that change from frame
  to frame; the converged step is repaired and drawn as before.
- Playground: after a force-directed drop the settling goes on until it converges (it stopped after three calls and left
  an unrepaired preview since the steps became previews).
- Playground test of the live mode (`ui-regression.mjs`): an import animates from the stress, converges, stays valid and
  starts no refinement.

- `directionsFirst` combines with the other options: each candidate with fixed directions goes through the whole
  pipeline (region ports, reversed flows, region child ports), where before the first matching branch ran alone. The
  measured datasets draw as before (er-diagram and synthetic-2k, the only ones with free directions, take none of the other
  branches); `directionsFirst` stays off (synthetic-2k: 306 crossings fewer, but 62 bends more and 67 % more area in 2.9×
  the time).

- The routing styles of the edges (`edge_choices`) look the areas up in a parent table built once, instead of searching the
  node list for every parent of every edge; the repair asks for them again and again, which was quadratic in the size of
  the view (a view of 1000 nodes of synthetic-20k spent most of its first 15 minutes there). Byte-identical output.

- Large views no longer route everything again: the engine choice (both routers on the whole drawing) runs only up to 500
  routes, and routing the routes in conflict again only up to 500 conflicts; above that the conflicts are reported, as
  under single pass. A 1000-node view of synthetic-20k took more than 15 minutes, now 26 s; synthetic-20k with one level
  open (349 visible nodes, 8072 edges) more than 10 minutes, now 7 s.

- `loopSpace` finds the nodes within reach of a node's loop corners once and tests their ancestors only for them; every
  node was tested for every corner of every node with a loop (a 5 000-node view of synthetic-20k: 198 s → 78 s,
  [measurement](benchmarks/results/structured-view-scale-20261115.md)). Byte-identical output.
- Large views are routed faster, with byte-identical output: a route search whose first step (from the port to the first
  corridor) or last step is blocked is no longer run (the way is impossible whatever lies between; more than half the
  searches of a 5 000-node view); an edge's gaps and obstacle index are built at its first search and only once; its
  obstacles are taken from the boxes as ranges between the ids it skips; and the fallback repair of the routes looks the
  boxes' shapes up once and skips by index. A 5 000-node view of synthetic-20k: 77 s → 47 s
  ([measurement](benchmarks/results/route-search-window-20261118.md)).

### Removed

- `repairCompaction` (experimental, never released): with `organicForces` it added nothing.

### Fixed

- Playground: the end of the live animation flickered and the drawing rolled in at other places. A node's pin control
  lies inside the node and took the node's animation offset a second time; in the live mode's frames, which come faster
  than an animation lasts, the offsets doubled from frame to frame. Only the outermost element of an id is moved now,
  and the places after a change are measured without a running animation's offset. The routes are no longer faded in at
  every frame of settling, and the live mode starts no refinement (it laid the drawing out anew after the animation).
- The end of a drag that changes no pin repaired nothing: the engine saw unchanged options and answered without a layout,
  so conflicts the local repair of the last drag step left stood. The end of a gesture now lays out the dragged node
  again when geometry issues remain (not for a force-directed drag, which settles by its own steps).

## 0.5.0 — 2026-11-14

Every area in single pass, smaller drawings and valid geometry on every dataset. Reversed flows (`rl`, `bt`) draw as the
mirrors of their positive ones; regions of another strategy (organic, tree, radial) meet layered parents through ports
on the sides of the flow; straight edges go around the nodes in their way; channels between ranks are as wide as their
tracks need (3 to 17 % less area on the layered views at unchanged crossings and bends); an organic root over layered
containers lays out several times faster with valid geometry. Also new: `patch` (change the graph of a view without a
new import), `neighbourhood`, trace in the cluster overview, packed components, hubs left out of communities, and typed
answers in the Rust protocol.

### Upgrading from 0.4

- **The default drawing changes** where the new defaults act: `regionPorts`, `straightDetours`, `singlePassReversed`,
  `channelsByDemand` and `nestedEdgesByDetour` are on. Layered views get shorter channels; reversed flows, regions in
  layered parents, straight edges through nodes and organic roots over containers are drawn differently. To keep 0.4's
  drawings, set the five options to `false` (with `channelsByDemand: false` the measured fingerprint views equal 0.4.0).
  They are written into a snapshot only when `false`.
- **The engine version is `0.5.0`** (it was `0.2.0-prototype` since 0.2): edits of a snapshot from an earlier engine are
  refused as before for any other version, so import the graph again rather than continuing a 0.4 snapshot.
- **Rust: `arqlet::protocol::Response` has typed answers** for `scene`, `trace`, `neighbourhood`, `overview`, `intent`
  and `metrics` instead of `Response::Encoded`; the JSON is unchanged. Exhaustive struct literals of `LayoutOptions`
  need the new fields (or `..Default::default()`), and `arqlet_scene::metrics::DrawNode` has a field `shape`.
- A vertical tree area now keeps its container's header free (its first rank moved down by 24 and the area grew by as
  much); every other strategy and orientation keeps its geometry apart from the defaults above.

### Changed

- **Default:** `channelsByDemand` is on: channels between ranks are as wide as their tracks need instead of at least the
  layer gap (in areas with a fixed flow along their parent's axis below fixed flows). Every measured dataset keeps its
  lines through nodes, crossings and bends; the layered views take 3 to 17 % less area
  ([measurement](benchmarks/results/channels-by-demand-20261114.md), [area breakdown](benchmarks/results/area-breakdown-20261114.md)).
  New reference fingerprints: `benchmarks/results/fingerprints-20261114-channels-by-demand-default.jsonl`. The spacing
  options and what they cost are measured in `docs/configuration.md` (*Spacing and area*).
- **Default:** `nestedEdgesByDetour` is on: a repair of an organic area that cannot clear every straight line within a
  bounded budget clears the lines between its children first and those into its containers within a bounded budget of
  their own, and the detours draw what remains around the nodes in its way. 31 of 32 datasets draw as before; on an
  organic root over layered containers (mixed-large) the geometry becomes valid, the import takes 1.1 s instead of 7.7 s
  and the refinement 4.9 s instead of 31 s, at more crossings and bends
  ([measurement](benchmarks/results/nested-edges-by-detour-20261114.md)).
- **Default (ADR 0020, S1-4):** `regionPorts`, `straightDetours` and `singlePassReversed` are on by default (written as
  `false` when turned off). Measured on every dataset: 30 of 31 draw exactly as before (the sweep fingerprints are
  identical to 0.4.0), mixed-large draws no line through a node (44 before) at 90 more crossings, and a graph that flows
  right to left or bottom to top everywhere draws as the mirror of its positive flow. Time: unchanged where nothing
  changes, 5 % on mixed-large ([quality](benchmarks/results/s1-4-defaults-20261114.md),
  [time](benchmarks/results/s1-4-timing-20261114.md)). A layout through region ports keeps the options its layout wrote,
  so a drawing that fell back to the earlier pipeline is refined by that pipeline.
- **`arqlet::protocol::Response` has typed answers** (provisional) for `scene`, `trace`, `neighbourhood`, `overview`,
  `intent` and `metrics` (`Response::Scene`, `Trace`, `Neighbourhood`, `Overview`, `Intent`, `Metrics`) instead of
  `Response::Encoded`; the JSON is unchanged byte for byte. A Rust host that matched `Encoded` for these operations
  matches the new variants. Contract types `TraceAnswer`, `NeighbourhoodAnswer`, `VisibleParts`; `session.trace` and
  `session.neighbourhood` return them (`ReadAnswer<T>` in `@arqlet/engine-client`).
- Playground: `build.sh` builds the native binaries with the `fast` profile (optimised like release, without LTO), and
  the backend runs `target/fast/layout-command` (`ARQLET_LAYOUT_COMMAND` overrides it; a debug build is the fallback).
  On a synthetic 20 000-node overview: 0.56 instead of 4.08 s (single run, Apple M3).

### Added

- `singlePassReversed` covers `bt` too (ADR 0020 S1-0b): every area is mirrored within its box and a container's header
  stays at its top; a bottom-to-top graph draws as its top-to-bottom mirror
  ([measurement](benchmarks/results/reversed-flows-20261114.md)).
- `regionChildPorts` (experimental, off; ADR 0020 S1-3): layered containers inside an organic or radial area get border
  nodes in their own flow, so their edges leave them along the flow and the area draws them on from there
  ([measurement](benchmarks/results/region-child-ports-20261114.md)).
- `regionPorts` (on by default in this release, see *Changed*; ADR 0020 S1-2): edges that leave an organic, tree or radial region in a layered parent
  enter and leave it through ports on the sides of the parent's flow, with the inner leg drawn by the region
  ([measurement](benchmarks/results/region-ports-20261114.md)).
- `straightDetours` (on by default in this release, see *Changed*; ADR 0020 S1-1b): a straight edge that would pass through a node is drawn around it
  (its orthogonal route pulled taut), so an organic root over layered containers has no line through a node; the
  placement does not change ([measurement](benchmarks/results/straight-detours-20261114.md)).
- `metrics` measures node shapes (provisional `shape` on a drawing node): a circle is its disc, so an edge that ends on a
  circle's outline no longer counts as a line through the node. Rectangles measure as before
  ([measurement](benchmarks/results/single-pass-mixed-20261114.md)).
- `singlePassReversed` (on by default in this release, see *Changed*; ADR 0020 S1-0): a graph that flows right to left everywhere is laid out left to
  right under single pass and mirrored, so `rl` draws as well as `lr` (today it switches single pass off and crosses and
  bends more). Not yet `bt`, nor graphs with pins, label places, explicit ports or buses
  ([measurement](benchmarks/results/reversed-flows-20261114.md)). ADR 0020 (proposed): single pass for every area.
- ELK adapter: `elk.layered.considerModelOrder.strategy` (other than `NONE`) makes ties follow the input order instead
  of the node ids (provisional), as ELK follows its model order; renaming nodes no longer changes the drawing. The
  answer carries the given ids. Off by default; without it the output is unchanged.
- `patch` (provisional): changes the graph of a view without a new import — `{nodes, edges, removeNodes, removeEdges}`,
  removals first, a removed node with what it holds and its edges. The view keeps its collapsed containers, filter and
  options; an abstracting view is laid out from scratch as a toggle lays it out (the same drawing as a fresh import of
  the changed graph with that view), other views from their earlier positions. A host can start with aggregated edges
  between collapsed containers and load a container's member edges when it is opened. `session.patch(patch)`; contract
  type `GraphPatch`.
- Trace in the cluster overview (provisional): `overviewTrace` and `overviewNeighbourhood` find paths and neighbourhoods
  on the overview's graph (the one an overview session keeps, or the request's), answered as `GraphTrace` /
  `GraphNeighbourhood`; `createOverviewSession` gets `trace` and `neighbourhood`. `@arqlet/viewer`: `pathOf` maps an
  answer to the model, `overviewBuffers` / the renderer's `setState({trace})` draw it in amber over the discs that show
  it (the rest dimmed), `revealPathDecisions` opens the clusters on the way, `viewOfNodes` frames it. Playground: section
  *Path* on the overview page.
- `directionsFirst` (experimental, off): free directions (`auto`) are laid out with every free area left to right and
  with every free area top to bottom, both fixed under single pass, and the drawing with the best published key wins.
  Single pass then builds the edges between areas instead of delegating them: on the layered examples no lines through
  nodes, never worse than a fixed `lr` by the key (better on two), about twice its time, where plain `auto` crossed
  2–3× more and took 53 s on the largest example ([measurement](benchmarks/results/free-directions-20261113.md)).
  Script `benchmarks/eval/free-directions.mjs`.
- Overview sessions answer only what moves (provisional): a session's `overview` with `positionsOnly` returns
  `OverviewPositions` (positions, root radius, counts, representation) while the clusters stay those of its last
  overview, and the whole overview otherwise. `createOverviewSession` asks for it on the graph the engine keeps and
  merges it with its last overview, so its answers stay whole (on a synthetic 20 000-node graph: 0.37 instead of
  1.46 MB per continuation). Contract type `OverviewPositions`.
- `filter` takes `compact: true` (provisional): the view is laid out again without what is hidden, so the rest closes
  up instead of leaving gaps; a toggle or an edit keeps it, and showing everything lays the view out again. Playground:
  *Close up* in the section *Filter*.
- Hubs left out of communities (provisional): `communityHubs: {minLinks?, nodes?}` (layered view) and the overview
  option `hubs` (same value). Children with at least `minLinks` links in their container (by edge weight) or named in
  `nodes` stay out of Louvain and remain direct children, so one hub no longer pulls the others into one community
  named after it. Omitted when empty; without it the communities are unchanged. Playground: *Hubs from … links* on
  both pages.
- `packComponents: {aspect?}` (experimental, off): the components of a layered container (a lone child is one) are
  packed in rank space towards an aspect ratio (default 1), so a view with many small components or many leaves no
  longer comes out as one very tall column. On synthetic shapes the aspect goes from 0.02–0.23 to 0.91–1.67 at equal or
  smaller area, without crossings or lines through nodes
  ([measurement](benchmarks/results/pack-components-20261113.md)). On larger nested graphs with many edges across
  containers it did not help and raised crossings, so it stays opt-in. Default output unchanged. Playground: *Pack
  components*.
- `neighbourhood` (provisional, read only): the nodes within `hops` (default 1) of `nodeId` or `nodeIds`, following
  edges `out`, `in` or `both` ways (default) and only of `edgeKinds` if given; answered as `trace` (`nodes`, `edges`,
  `visible: {nodes, routes}`, `distance`) plus each node's `hops`, so its nodes can go to `reveal`. In every mode and
  in sessions: `session.neighbourhood(nodeId, {hops, direction, edgeKinds})`; `arqlet_view::neighbourhood` in Rust.
  Playground: *Neighbourhood* around the *From* node.

### Fixed

- A tree area that flows top to bottom (or bottom to top) put its first rank into its container's header: the
  arrangement is computed left to right and transposed, which moved the header room to the left. It now keeps the
  same margins as the other orientations; nested-tree-radial had 24 such geometry issues and has none. With this and
  `nestedEdgesByDetour`, no dataset in `benchmarks/datasets` has a geometry issue in the default layout.
- With a level of detail, communities or groups, an import's `limit` counted every node below a collapsed container, so
  a first view with many collapsed containers showed only those whose whole content fit (20 containers of 50 nodes,
  `limit: 100`: 2 shown, the rest left out silently). The limit now counts what the first view shows: a collapsed
  container counts once and keeps all it holds, so it can be opened. A container that an edge brings into the view
  while none of its content is selected (an aggregated edge between containers) keeps its content and starts
  collapsed, instead of becoming a plain node that cannot be opened ("Not a container"). Imports without such a view,
  or within the limit, are unchanged byte for byte.

## 0.4.0 — 2026-11-13

Views that change without a new import: a filter that keeps positions, sessions whose state stays in the engine (also
for the cluster overview and in the backend), `trace` along chosen edge kinds, input edge weights, and typed overview
contracts. One vocabulary for the level of detail.

### Upgrading from 0.3

- **Rename `initialCollapse` to `levelOfDetail`** in import options, config sets and stored snapshots; the old name is
  refused with a message that names the new one. Rust: `InitialCollapse` is `LevelOfDetail`,
  `LayoutOptions::initial_collapse` is `level_of_detail`.
- **`createSession` is resident by default** where the engine can keep a session (`loadEngine`, `workerRun`,
  `httpRun`). `session.snapshot` is then only the state (`revision`, `layoutVersion`, `collapsedIds`); call
  `await session.exportSnapshot()` for the whole snapshot, or pass `{resident: false}` for the 0.3 behaviour.
- **Rust: `arqlet_model::Edge` has a field `weight: Option<u32>`.** Struct literals need `weight: None`; JSON input and
  output are unchanged when no edge has a weight.
- **TypeScript:** `@arqlet/viewer`'s `OverviewResult` is now based on `Overview` from `@arqlet/contracts`
  (`schemaVersion` is `number`). The overview's JSON answer is unchanged byte for byte.
- Additive and omitted when unused, so 0.3 snapshots without `initialCollapse` load unchanged: `LayoutOptions.hidden`
  (filter), `Edge.weight`.

### Changed

- **`initialCollapse` is now `levelOfDetail`** (`{depth?, kinds?}`, the same value for the layered view and the
  cluster overview); `initialCollapse` is refused with a message that names the new option. The Rust type
  `InitialCollapse` is `LevelOfDetail`, the field `LayoutOptions::level_of_detail`. Rename the option in requests and
  in stored snapshots.
- **`createSession` keeps the snapshot in the engine by default** (`resident: 'auto'`) where the engine can
  (`loadEngine`, `workerRun`): requests carry only the change and answers bring the scene. Measured in the browser path:
  a trace 20–30×, a scene 4–6× faster. **`session.snapshot` is then the session's state** (`revision`, `layoutVersion`,
  `collapsedIds`), not the whole snapshot; use `await session.exportSnapshot()` for that, or `createSession(run,
  {resident: false})` for the earlier behaviour.

### Added

- Input edge weights (provisional): `Edge.weight` (a whole number of at least 1, omitted when 1) says how many edges an
  input edge stands for (pre-aggregated relations). A bundle, a route for collapsed content (`weight`, `backWeight`)
  and the filter's recount count it that many times, so the drawn width follows it; the overview's links,
  communities, satellites and cluster names pull by it. Weights do not move anything; without them the output is
  byte-identical. A bundle that loses members to the filter now weighs what it still carries.
- `trace` takes `edgeKinds` (provisional): the paths follow only edges of those kinds; `session.trace(from, to,
  {edgeKinds})`; the playground can follow the edge kinds its filter shows. `arqlet_view::trace_along` takes any edge
  predicate.
- Overview types in `@arqlet/contracts` (provisional): `Overview` (the answer, with `OverviewStats` and
  `OverviewRepresentation`) and `OverviewRequest` (with `OverviewLayoutOptions`, `OverviewStart`), generated from
  `arqlet_model`; the engine writes its answer through them (byte-identical output). `@arqlet/viewer`'s `OverviewResult`
  is now based on `Overview`; `createOverviewSession` is typed with them.
- Resident overview sessions (provisional, ADR 0019): in a session, `overview` keeps the graph, its cluster hierarchy
  and the last positions; later requests leave the graph out, and a `start` without positions (`{settle}`) continues
  from the last overview (refused when `communities`, `satellites` or `groups` changed). The hierarchy is built again
  only when those options change. `createOverviewSession(run)` in `@arqlet/engine-client` (re-exported by `arqlet`;
  without a resident session it sends the graph and positions itself, with the same answers); the overview page uses
  it in the worker and the backend.
- `filter` (provisional, view state `hidden`): hides nodes by kind or id (each with what it holds) and edges by kind
  without a new import; what stays keeps its place, the scene leaves the hidden out, and a route for collapsed content
  counts only the edges still shown. `session.filter(hide)` in `@arqlet/engine-client`; playground section *Filter*.
- Sessions in the backend (provisional, ADR 0019): `layout-command --sessions` keeps sessions in one long-running
  process (one JSON message per line); the playground backend serves them at `/api/session` with random keys, one
  message at a time, a time limit per message and at most 32 sessions. `httpRun(base)` in `@arqlet/engine-client`
  (re-exported by `arqlet`) is a backend as a `run` with `openSession()`, so `createSession` keeps the snapshot in the
  backend too.
- `session.trace(from, to)` and `session.reveal(nodeIds)` in `@arqlet/engine-client` (provisional).
- Overview (provisional): option `satellites` (a share, off by default) gathers a node with the siblings that send at
  least that share of their edges to it, as a cluster named `<hub> +<n>`. Clusters the overview adds are named after
  their most connected member (`overview.labels`: `≈ <name>` for a community). `representationsOf` takes the level of
  detail (`levelOfDetail: {depth, kinds}`), and a config set's `overview.levelOfDetail` carries it to the engine:
  clusters from that depth on, and of those kinds, are collapsed until opened. Overview option `groups` takes the
  domain's groups as an import does. Playground: *Satellites to their hub* and
  *Level of detail*; a double-click opens a collapsed cluster.
- Overview: an outline per node kind (`circle`, `square`, `octagon`, `diamond`, inscribed in the disc, so the layout
  stays as it is): `overviewBuffers(…, {shapes})`, renderer option `shapes` and `setShapes`. Playground: a shape column
  in *Rules by kind*. A community inside another named after the same member is named after the next one.
- Overview: option `chains` (off by default): a container with a single child takes that child's disc, without padding
  of its own. The viewer draws, names (`A › B`, a repeated name once) and picks such a chain as one (`chainTop` in the
  model, `chainOf`); a rule for any kind of the chain applies to it. Playground: *Fold chains of single children*.
- Playground: `server.py --local-examples <folder>` offers the graphs of a folder outside the repository on both pages
  (served read-only at `/local/`, nothing copied into the repository); an ELK graph (`children`) is laid out through
  the ELK adapter.
- Resident sessions (provisional, ADR 0019 step 3): `arqlet::Session` keeps a view's snapshot inside the engine;
  requests carry only the change and answers bring the scene. In WASM through `lw_session_open/run/close`, in the
  worker by message, and in JavaScript through `createSession` (by default, see above); `exportSnapshot()` and `load`
  hand a view over.
- `arqlet::protocol` (provisional, ADR 0019 step 1): the engine's requests as a Rust type (`Request`, `Response`,
  `handle`); `dispatch` goes through it with the same JSON and the same errors.
- README: section *Large graphs* (flexible layout per container, groups and drill-down, path cut-out, cluster
  overview with lens and breathing).

### Fixed

- `@arqlet/contracts`: `Graph` no longer requires `defaultDirection`, `containerDirections`, `ports` and `edgePorts`;
  the engine reads a graph without them, and `session.import({nodes, edges})` now typechecks.
- ELK adapter: graphs whose nodes are mostly without edges were laid out as one long row (74 nodes: 19 624 × 172); unless
  `separateConnectedComponents` is `false`, such nodes now stand in a grid (2 520 × 1 972). Mixed graphs (several
  components plus a few lone nodes) are unchanged; real component packing is still open.
- ELK adapter: `spacing.edgeNode` and `spacing.edgeNodeBetweenLayers` are read (as `routingClearance`) instead of
  reported as unknown.
- An empty graph no longer reports `Single pass was not used: …`.
- The WASM engine is fetched with the browser's HTTP cache (no `cache: 'no-store'`), and `createEngine` takes a
  `WebAssembly.Module` the host compiled.
- `session.import` defaults its `limit` to at most 10 000 (`MAX_VIEW_LIMIT`) instead of failing on larger graphs.
- Cluster overview: nodes are named by their `label` (`overview.labels`, `nameOf`), not by the last part of the id;
  `structuredExcerpt` returns the options to import the excerpt with (`isolatedGrid`), so a structured cluster is no
  longer one long row in its disc.
- A toggle in a graph whose edges mostly cross container boundaries took up to 53 s: after single pass, the routes
  still in conflict made the layout route the whole drawing again with both routing engines, which found nothing
  better. Under single pass the conflicts are now reported instead (0.1–0.2 s; the same conflicts). Default output
  on the measured views is unchanged.

- Opening a group, community or initially collapsed container laid out only around it, which at 50 000 nodes took
  9.7 s and handed hundreds of routes to the slow completing router; such views are laid out from scratch again
  (1.6 s), and their drawing depends only on the graph and the view.

## 0.3.0 — 2026-11-12

Abstraction for large graphs in the structured view: groups (automatic communities or given by the domain), collapsed
first, edges between groups drawn by weight, and a path cut-out between two nodes; for the cluster overview a fisheye
lens and idle breathing. Every new option is provisional and off by default: default output is unchanged.

### Added

- `isolatedGrid` (provisional, off by default): the children of a layered area that have no edge to another child stand
  in a grid after the connected children instead of one long column. The cluster overview's structured clusters use it.
- `createSession(run)` (provisional, `@arqlet/engine-client/session.js`, re-exported by `arqlet`): a layout session for
  drill-down. It keeps the current snapshot, sends collapse, expand and other changes in order with the expected
  revision, and reports changes overtaken by a new import as stale. `workerRun(worker)` turns the engine worker into
  an asynchronous `run`.
- README: a React sketch for the WebGL cluster overview.
- Cluster overview: a fisheye lens (`renderer.setLens`, or `lens` in `bindOverviewNavigation` to follow the pointer).
  Inside its radius the drawing is enlarged towards the middle (Sarkar–Brown), nothing outside moves, labels of what it
  enlarges appear, and picking sees through it (`lensAt`, `lensInverse`). In the playground: panel section Lens, key L.
- Cluster overview: breathing when idle (`renderer.breathe`, or `idle` in `bindOverviewNavigation`). After a while
  without input the discs grow and shrink by a few per cent in a slow wave from the middle; the next input fades it out.
  Drawing only; off under reduced motion. In the playground: panel section Idle.
- `communities` (provisional, off by default): drill-down with automatic communities in the structured view. Large
  containers are divided into communities (the cluster overview's Louvain), shown as collapsed containers named after
  their best connected member and opened with `toggle`. Only the view has them; the source graph is unchanged.
- With communities, the edges between two collapsed communities are drawn by one route for both directions; the scene
  reports what it stands for as `weight` and `backWeight`, and the SVG viewer draws it wider with more edges, with an
  arrow at each end when edges run both ways and a `4 ⇄ 7` label. On a flat call graph of 1 866 nodes: 168 routes
  instead of 236, 1 164 crossing route pairs instead of 2 711.
- `groups` (provisional): groups given by the data (a path of group names per node) instead of, or before, Louvain;
  shown as collapsed containers of kind `group`, view only.
- `initialCollapse` (provisional): an import shows containers collapsed from a depth on or by kind, like the cluster
  overview's first view; edges between them are drawn by one weighted route per pair.
- Path cut-out (provisional): the operation `trace` (read only) gives the nodes and edges on the shortest (or all)
  directed paths between two nodes of the source graph, falling back to the other direction, and what of them the
  current view shows: the boxes that hold them (collapsed groups included), the routes that carry them, and each visible
  node's distance from the path. `reveal` opens exactly the collapsed containers that hold given nodes. `renderSvg`
  takes `trace` to draw the path in amber and fade the rest by distance. Playground: section *Path*.
- Partial reveal (provisional): `reveal` opens the containers above the nodes asked for in part by default: they show
  only the children on the way, the others wait in a collapsed `+N more` box (`rest:<container>`, kind `rest`, dashed in
  the SVG viewer) that a toggle dissolves; `partial: false` opens whole. Stored as `LayoutOptions::partial`, view only.
  Playground: *Only the nodes asked for* and *Show a node*. The 5-step path of the flat example shows 17 nodes instead
  of 56.
- Playground: *Domain groups* and *Collapse first*; the flat call graph example brings the directories and files it was
  flattened from as its groups.

## 0.2.1 — 2026-11-11

Not published on its own: its changes were first released in 0.3.0.

### Fixed

- **The same results on every platform.** Organic layouts and the cluster overview differed between native builds and
  the browser (WASM): an offset of the organic start positions was computed in `usize`, which overflows on 32-bit WASM,
  and the transcendental functions came from each platform's math library. The offset is computed in `u64`, and the core
  calls `sin`, `cos`, `atan2`, `pow` and `hypot` from the `libm` crate everywhere. Native default output is unchanged (the
  stored refinement fingerprints hold); WASM organic layouts change to the native result.
- ELK adapter: the layered spacings under their official names (`elk.layered.spacing.nodeNodeBetweenLayers`,
  `…edgeEdgeBetweenLayers`) were ignored and reported as unknown; they are read now.
- ELK adapter: `elk.separateConnectedComponents` is read (`true` turns on `componentPacking`); it is no longer reported
  as unknown.

### Changed

- The WASM engine on npm is built for size: 4.8 MB (1.2 MB gzip) instead of 9.2 MB (2.1 MB gzip), with the same results
  and somewhat slower (about 15 % in single observations).
- CI checks Linux (x64, arm64), macOS (arm64) and Windows (x64): tests, and native against WASM (`tools/platform-parity.mjs`).
- Documentation: one-shot ELK layout against a session that keeps positions; what `refine` does.

## 0.2.0 — 2026-11-11

### Added

- **Cluster overview** ([ADR 0018](docs/adr/0018-cluster-overview.md)): the operation `overview` lays out a whole graph
  as nested discs in its containment hierarchy, container by container (force simulation with Barnes–Hut repulsion,
  no overlaps), with the containers of one level in parallel and the same result for any thread count.
  - Large flat containers and flat graphs are split into nested communities (deterministic Louvain; option
    `communities`).
  - Continuations: `radii` (the room a node needs) and `start` (a previous result) make room or, with `settle`, settle
    again; containers that did not change keep their arrangement exactly.
  - Representations per container (collapsed, organic, structured), decided by the user, then by rules of the data
    (`ConfigSet.overview`), then by the zoom; the user's decisions are engine values (`OverviewIntent`), checked and
    answered by the operation.
- `@arqlet/viewer`: `overview.js` (model, buffers, picking, representation policy, structured excerpts with border
  ports facing the neighbours, labels without overlaps) and `overview-gl.js` (a WebGL 1 renderer without dependencies,
  with animated morphs between layouts and blends between representations). Re-exported by `arqlet`.
- Model types `Representation`, `OverviewConfig`, `OverviewIntent` (and their TypeScript contracts).
- Playground: the cluster overview page (browser and backend modes, panel for the selected cluster, rules, zoom and
  layout settings, undo); the SVG playground keeps an opened or closed container in place and animates edits.
- Checked on real exports (Intentweave, Backstage): see `benchmarks/results/overview-real-20261111.md`.
- Benchmarks: a generator of code-index-like graphs (`benchmarks/overview`), a timing script and a comparison with
  d3-force (`benchmarks/eval/overview-d3.mjs`).

### Changed

- The organic layout's Barnes–Hut quadtree takes masses; with mass 1 it is bit-equal to before (test).
- `ConfigSet` has an optional `overview` part; config sets without it serialize as before.

## 0.1.0 — 2026-11-11

First release on crates.io (`arqlet` and the engine crates) and npm (`arqlet`, `@arqlet/engine-client`,
`@arqlet/viewer`, `@arqlet/contracts`): incremental hierarchical layout of nested graphs with ports, routing, the JSON
dispatcher for native, WASM and backend hosts, and an ELK-JSON adapter.
