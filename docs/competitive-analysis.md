# Competitive analysis: comparable solutions, gaps, oracle design, build or buy

Date: 2026-12-05. Issue: [#450](https://github.com/intentweave/arqlet/issues/450), step 1 of the issue.

**Status: desk research, not measured.** Everything below comes from public documentation, repositories, papers and vendor
pages, read on the date above. No candidate was run, installed or benchmarked. Performance figures are **vendor claims**, marked
as such, and are not comparable with each other or with our results. The build, buy or adapt assessments are **preliminary**
until the oracle step (section 8) has produced measurements. Any recommendation to adopt something needs an ADR (CLAUDE.md).

Source marking. `[S]` means the page was returned by a search in this pass and the statement follows what the snippet said.
`[R]` means recalled from general knowledge, not re-checked in this pass; verify it before it carries a decision. Where
neither is given, the statement is about Arqlet itself and comes from this repository. Cells marked `?` are unknown.
Vendors' licence and pricing pages change; the licence of a pinned version is what counts, and the oracle step records it.

Second pass (same date): two candidates added (cosmos.gl / Cosmograph, section 4.6; LadybugDB, section 5.7) and a new
section 10 on semantic search and unstructured data. Gap list (section 6) and build, buy or adapt table (section 9) updated.

Scope of "Arqlet" below: what `docs/specification.md` section 8, the README's "Status and limits" and the ADRs say is built
(provisional): incremental layered layout (`localToggle`, `incrementalPatch`, both with limits), nested hierarchy, lifted and
bundled edges, ports, orthogonal routing, overview (nested discs) and lenses (ADR 0034), the three deployment modes, WASM,
revisions with stale rejection, a read-only Cypher layer plus `queryWrite` step 1 (ADR 0039), demand protocol and sessions
(ADR 0023), partial graphs planned (ADR 0032, deferred), storage adapters not built. Scale evidence in the repository is
operation-specific (for example first-view layout at 100k to 1M source nodes with a bounded view, and counted heap at 1M, see
`benchmarks/results/layout-source-scaling-20261205.md` and `memory-1m-20261128.md`); the README states there is no general
100K+/1M guarantee.

## 1. Summary

1. **No candidate covers our whole combination.** The layout engines (ELK, yFiles, dot, OGDF, MSAGL, Tom Sawyer) do layering,
   ordering, placement and routing on a graph you hand over; none of the ones found holds a session with revisions, a Cypher
   layer, demand loading and a bounded-view projection. The visualization SDKs (KeyLines/ReGraph, Ogma, NVL/Bloom, G6) own the
   renderer and a database connection pattern, but their layouts are mostly force-directed or a single hierarchical mode, and
   they are closed (KeyLines, ReGraph, Ogma) or tied to one database (NVL/Bloom). The embedded stores answer queries; they do not
   lay anything out.
2. **The closest match on one axis is yFiles** (hierarchical layout with a from-sketch incremental mode, partial layout,
   groups with folding, orthogonal routing, WebGL for large graphs). It is commercial, JavaScript/.NET/Java, and not a store or
   a session engine. It is the benchmark to beat for stable incremental hierarchical layout, and also the clearest "buy" option
   for that one capability.
3. **The closest match on layout algorithms and licence is ELK** (layered with hierarchy handling, ports, interactive
   strategies). It has no incremental patch with stability beyond its interactive modes, and each call is a full layout. We
   already compare against it (`docs/comparison.md`) and have an adapter.
4. **For the query store the realistic candidates are Grafeo and a Kuzu fork**, and both are young or in a state of change
   (section 5). Our own read layer runs in place on the model; a store matters as a backing store or as persistence behind
   write-through, not as a replacement for the executor.
5. **Rendering at 100k+ is where products invest and we have the least**: the vendors claim WebGL at 100k items, GPU layout,
   and level-of-detail switching between WebGL and SVG. We have a WebGL cluster overview and SVG scene viewers, and no measured
   large-scene frame budget.
6. **(Second pass) cosmos.gl is the first candidate that could be a part rather than a competitor**: MIT, GPU force layout
   and rendering in one npm package, takes typed arrays (our columnar data path), claims over one million nodes and links
   (vendor claim). It is a force layout without hierarchy, so it fits the overview and embedding-map role, not the layered
   views. The Cosmograph application and library around it are CC-BY-NC-4.0 (commercial licence needed), so only cosmos.gl
   itself is usable (4.6).
7. **(Second pass) LadybugDB confirms the Kuzu line continues under a new name** (MIT, Rust and Node bindings, Cypher,
   disk-based HNSW vector index, full-text search, WASM listed), which makes it the strongest embedded store candidate for
   an adapter and for the semantic-search work, but its maturity, governance and WASM package are unverified (5.7).
8. **(Second pass) Semantic search is a different kind of gap**: the stores have HNSW indexes whose results are approximate
   and order-dependent, so the real design problem is determinism and the exactness contract, not the index (section 10).

## 2. Candidates and feature matrix

Legend: **y** yes, **p** partial or with caveats, **n** no, **?** unknown. The last column gives the section with sources.

### 2.1 Layout engines

| Candidate | Incremental / stable | Compound (nested) | Lifted or bundled edges | Ports | Orthogonal routing | Overviews, lenses, several hierarchies | Browser / WASM | Revisions, stale rejection | Notes |
|---|---|---|---|---|---|---|---|---|---|
| Arqlet | p (toggle, patch; layered patch falls back) | y | y | y | y | y (overview, lenses) | y / y | y | |
| ELK / elk-rs | p (interactive strategies) | y | p (hierarchy-crossing edges merged) | y | y | n | y (elkjs via GWT, elk-rs Rust port) | n | 3.1 |
| Graphviz dot | n | p (clusters, no true compound model) | n | p (record and compass ports) | n (splines, polyline) | n | y (WASM builds exist [R]) | n | 3.2 |
| yFiles | y (from-sketch, partial layout) | y (groups, folding) | p (edge bundling [R]) | y [R] | y | p (folding, clustering helpers) | y (JS) | n | 3.3 |
| OGDF | p (planarization-based, no hierarchic incremental found) | p (cluster layouts) | ? | ? | y (orthogonal, planarization) | n | p (experimental port) | n | 3.4 |
| Tom Sawyer Perspectives | y (incremental layout) | y [R] | ? | ? | y | ? | ? | n | 3.5 |
| MSAGL | ? (not confirmed) | p (subgraphs, limits in FAQ) | n [R] | ? | y (rectilinear routing [R]) | n | p (.NET, JS port [R]) | n | 3.6 |
| Cytoscape.js + extensions | p (cola constraint-based, fcose) | y (compound nodes, expand-collapse) | p (meta edges on collapse) | n | n | n | y (JS) | n | 3.7 |
| AntV G6 | p | y (combos) | ? | n [R] | n [R] | n | y (WebGL, WASM and GPU layouts) | n | 3.8 |

### 2.2 Visualization SDKs

| Candidate | Incremental / stable | Compound | Aggregated or bundled edges | Ports | Orthogonal routing | Lenses, overviews | Browser / WASM | Revisions | Cypher / store | Notes |
|---|---|---|---|---|---|---|---|---|---|---|
| KeyLines / ReGraph | p (adaptive layouts keep positions) | y (combos) | y (links merge in combos [R]) | n | n [R] | p (time bar, filtering) | y (WebGL) | n | n (bring your own) | 4.1 |
| Linkurious Ogma | p (incremental force) | ? | ? | n | n | ? | y (WebGL) | n | n (Linkurious product connects) | 4.2 |
| Neo4j NVL / Bloom | p | p | ? | n | n | p (Bloom perspectives [R]) | y | n | y (Neo4j only) | 4.3 |
| sigma.js + graphology | p (FA2 worker) | n | n | n | n | n | y | n | n | 4.4 |
| Gephi | p (desktop) | n | n | n | n | p (filters, partition) | p (Gephi Lite, web) | n | n | 4.5 |
| cosmos.gl (engine of Cosmograph) | p (continuous simulation, positions can be set) | n | n | n | n | n | y (WebGL 2) / n | n | n | 4.6 |

### 2.3 Embedded and in-memory stores

| Candidate | Query language | Writes | Embedded | WASM | Persistence | Licence | Notes |
|---|---|---|---|---|---|---|---|
| Arqlet query layer | openCypher subset (read) | `queryWrite` step 1 (CREATE, SET, DELETE) | y (in the engine) | y | n (write-through to host) | MIT OR Apache-2.0 | |
| Kuzu | Cypher | y [R] | y [R] | ? | y [R] | MIT [R]; repo archived | 5.1 |
| LadybugDB (`lbug`) | Cypher | y [R] | y [S] | listed as a feature, no package seen [S] | y (columnar disk storage [S]) | MIT [S] | 5.7 |
| Memgraph | Cypher | y | n (server) | n | y | BSL (community), enterprise licence | 5.2 |
| FalkorDB | Cypher (openCypher) [R] | y [R] | n (Redis module [R]) | n | y [R] | SSPLv1 | 5.3 |
| Neo4j embedded | Cypher | y | y (JVM) | n | y | GPLv3 (community) | 5.4 |
| Grafeo | Cypher, GQL, SPARQL, Gremlin, SQL/PGQ, GraphQL | y | y | y (npm package) | in-memory or persistent | Apache-2.0 | 5.5 |
| DuckDB + DuckPGQ | SQL/PGQ (not Cypher) | ? | y | y [R] | y (DuckDB) | ? [R] | 5.6 |

Features no candidate was found to offer: revisions with stale-result rejection as a protocol rule, three deployment modes
selected by the host, lenses as several views over one shared source with a snapshot each, a Cypher layer that reads the layout
engine's own model. That says what was found in public docs, not that none exists.

## 3. Layout engines in detail

### 3.1 ELK (Eclipse Layout Kernel) and elk-rs

- **Algorithms** [S: [layered overview](https://eclipse.dev/elk/blog/posts/2025/25-08-21-layered.html), [reference](https://eclipse.dev/elk/reference/algorithms/org-eclipse-elk-layered.html)]. Five phases: cycle breaking, layer
  assignment (network simplex by default, after Gansner et al.; longest path as an alternative; node promotion), crossing
  minimization (layer sweep by default, greedy switch as post-processing), node placement (Brandes and Köpf by default,
  network simplex as an alternative), edge routing (orthogonal, polyline, splines). Hierarchy handling is in the same
  pipeline (options such as merging hierarchy-crossing edges; hierarchy-aware sweep per the Kiel theses, for example
  [Spönemann](https://rtsys.informatik.uni-kiel.de/~biblio/downloads/theses/ima-dt.pdf)).
- **Incremental.** An interactive mode reuses earlier positions for layering, in-layer order and node placement; a
  semi-interactive crossing-minimisation option exists [S: [ELK layered reference](https://eclipse.dev/elk/reference/algorithms/org-eclipse-elk-layered.html),
  [constraining the model](https://eclipse.dev/elk/blog/posts/2023/23-01-09-constraining-the-model.html)]. A forum report says it can keep crossings it will not
  repair [S: [forum thread](https://www.eclipse.org/forums/index.php/t/1105210/)]. These are constraints on a full layout, not a local patch of a drawing.
- **Architecture.** Library; the layout runs where the host calls it. elkjs is a transpiled build [R]; elk-rs is a Rust port
  (already evaluated: `docs/comparison.md`, `@openedges/elk-layout` 0.12.1, EPL-2.0 OR GPL-3.0-or-later).
- **Licence and cost.** EPL-2.0 [R]; free. Embeddable natively (JVM), in the browser (elkjs), and as Rust (elk-rs, a
  separate project whose maturity we have only measured on 150-node views). Copying needs the notice rules in CLAUDE.md.
- **Performance.** No vendor claim used. Our own parity numbers on bounded views are in `docs/comparison.md` (elk-rs median
  2.9 ms against elkjs 18 ms on the 31-view set, in process). Not a 100k result.

### 3.2 Graphviz dot

- **Algorithms** [S: [libguide layouts](https://sources.debian.org/src/graphviz/14.0.5-2/doc/libguide/layouts.tex), [dot manual](https://www.graphviz.org/pdf/dot.1.pdf)]: ranking, mincross, position, then compaction and edge straightening, following Gansner,
  Koutsofios, North and Vo (IEEE TSE 19(3), 1993); network simplex limits are tunable (`nslimit`, `searchsize`). Clusters
  nest but the model is not a general compound graph: edges between clusters use `lhead` and `ltail`.
- **Incremental.** None in dot. Position pinning exists in other engines; the community discusses saving and restoring
  positions [S: [forum](https://forum.graphviz.org/t/saving-and-restoring-new-node-edge-positions/1525)].
- **Architecture.** C library and command-line tools; layout runs in a process. WASM builds exist [R].
- **Licence.** Eclipse Public License (the official page reproduces EPL 2.0 text, Debian lists 1.0) [S: [graphviz.org/license](https://graphviz.org/license/)].
  Free; running it as a separate process for evaluation has no linking question.
- **Performance.** No vendor claim used. Not designed for interactive or incremental use.

### 3.3 yFiles (yWorks)

- **Hierarchical layout and incremental mode** [S: [guide](https://docs.yworks.com/yfiles-html/dguide/layout-incremental_layout/), [incremental hints](https://docs.yworks.com/yfiles/doc/api-svg/y/layout/hierarchic/incremental/IncrementalHintsFactory.html)]. The
  layout can be created from scratch or can add elements to an existing sketch drawing; the "from sketch" mode (called
  incremental before 3.0) keeps selected nodes fixed while the others are inserted, controlled by hints. Partial layout
  places new elements and leaves the rest untouched [S: [partial layout](https://docs.yworks.com/yfiles-html/dguide/partial_layout/)]. Demos show groups that open and make
  space and close and give it back [S: [demo](https://live.yworks.com/demos/layout-features/hierarchical-incremental/)].
- **Algorithms.** The classic public record is Sugiyama-style layering with a "from sketch" layering and sequencing that
  read the old drawing, plus a time limit (maximum duration) on most algorithms [S: [large graph performance](https://docs.yworks.com/yfiles-html/dguide/large_graph_performance/)].
  Details beyond the docs are not public (closed source) [R].
- **Architecture.** Library for JS (Typescript), .NET, Java; layout runs in the host process or a worker [R]. Large-graph
  advice from the vendor: fold parts of the graph, cluster with a node aggregation algorithm, render with WebGL when zoomed out
  and SVG when zoomed in [S: [large graph performance](https://docs.yworks.com/yfiles-html/dguide/large_graph_performance/), [large graphs demo](https://live.yworks.com/demos/showcase/large-graphs/)].
- **Licence and cost.** Commercial. Licences are per developer, per project or per site; perpetual with no royalties, optional
  annual maintenance; a 60-day evaluation is free [S: [licence types](https://www.yworks.com/products/yfiles-for-html/license-types), [pricing](https://yfiles.com/pricing)]. List prices not found.
  Lock-in: the API and the layout results are proprietary; source is not provided [R].
- **Performance (vendor statement, not a measurement).** The guide says that without dedicated optimisation yFiles for HTML
  "usually handles graphs with up to a few hundred elements well" [S: [large graph performance](https://docs.yworks.com/yfiles-html/dguide/large_graph_performance/)]. This is a
  statement about the interactive SVG renderer and default settings, not about layout speed alone.

### 3.4 OGDF

- **Algorithms** [S: [OGDF hierarchical layout docs](https://ogdf.github.io/doc/ogdf/ex-layout.html), [OGDF chapter in the Handbook of Graph Drawing](https://cs.brown.edu/people/rtamassi/gdhandbook/chapters/ogdf.pdf)]. `SugiyamaLayout` with replaceable modules for ranking, crossing
  minimisation and hierarchy layout (including `OptimalHierarchyLayout`, LP based); planarization-based orthogonal layout;
  multilevel force-directed layouts (FM3 [R]); cluster variants.
- **Incremental.** No hierarchical from-sketch mode found in these sources; unknown.
- **Architecture.** C++ library, no network or session notion; an experimental WebAssembly port exists (emogdf [S: [repo](https://github.com/likr/emogdf)]).
- **Licence.** GPL v2 or v3 with special exceptions for linking to LP solvers [S: [OGDF repo](https://github.com/ogdf/ogdf)]. Strong copyleft: linking it into a distributed
  engine would carry GPL obligations. For evaluation as a separate process it is not a problem.
- **Performance.** No vendor claim used.

### 3.5 Tom Sawyer Perspectives

- Incremental layout "when it is important for users to maintain their orientation"; hierarchical layout that minimises
  bends and has orthogonal edge routing [S: [graph layout](https://tomsawyer.com/graph-layout), [Perspectives](https://tomsawyer.com/perspectives)].
- Commercial; licence terms and prices not published in the pages found [S]. Algorithm details not public beyond the
  literature cited by the vendor (two older Springer GD papers appeared in the results).
- Not a candidate for local evaluation unless an evaluation licence is arranged (section 8).

### 3.6 MSAGL (Microsoft Automatic Graph Layout)

- Sugiyama-scheme layered layout (Nachmanson, "Notes on an Implementation of Sugiyama's Scheme", 2006); MIT licence;
  the project FAQ says it is not designed for huge graphs [S: [Wikipedia](https://en.wikipedia.org/wiki/Microsoft_Automatic_Graph_Layout), [MSR project](https://www.microsoft.com/en-us/research/project/microsoft-automatic-graph-layout/)].
  Incremental support: unconfirmed. Rectilinear routing and a JavaScript port exist [R].
- A permissive licence makes it the one layered engine besides ELK that could in principle be ported or adapted; the cost is
  .NET, and the FAQ limits (subgraph boxes, same-layer constraints, in older text).

### 3.7 Cytoscape.js with extensions

- Compound nodes in the core; expand and collapse by extension (collapsed nodes and "meta edges" are tagged), with an
  optional layout run after the change; fCoSE (compound spring embedder) is the layout aimed at compound nodes; cola gives
  constraint-based layout; dagre and ELK adapters exist [S: [expand-collapse](https://npmjs.com/package/cytoscape-expand-collapse), [fcose](https://npmjs.com/package/cytoscape-fcose)].
- Licences MIT [R]. JS only. No ports, no orthogonal routing of its own. Useful as reference for expand and collapse
  behaviour and for force layouts of compound graphs. No benchmark found that compares the layouts; aggregator pages were vague.

### 3.8 AntV G6

- G6 5 lists `antv-dagre`, `dagre`, `force`, `force-atlas2`, `d3-force`, `combo-combined`; a Rust-to-WASM implementation of
  some layouts (Fruchterman, ForceAtlas, force, dagre) and GPU layouts in separate packages; renderers Canvas, SVG, WebGL
  [S: [layout overview](https://g6.antv.antgroup.com/en/manual/layout/overview), [what is new](https://g6.antv.antgroup.com/en/manual/whats-new/feature)]. MIT [R].
- No 100k benchmark or stated limit found. The WASM and GPU layouts are the part worth studying for the overview workload.

## 4. Visualization SDKs in detail

### 4.1 Cambridge Intelligence KeyLines and ReGraph

- **Features.** Combos (grouped nodes), WebGL renderer, time bar, adaptive layouts that reduce overlap without rearranging the
  whole chart; a positions prop fixes nodes even while the organic layout runs [S: [ReGraph basics](https://developers.cambridge-intelligence.com/docs/regraph/basics),
  [product update](https://cambridge-intelligence.com/product-updates-performance-and-clarity-at-scale/)]. Hierarchical ("sequential", "lens") layouts exist [R].
- **Architecture.** Browser library; data comes from the host's own store. No Cypher layer of its own [R].
- **Licence.** Commercial, closed, per-developer or per-deployment [R]; prices not found.
- **Performance (vendor claims).** KeyLines can display "thousands of nodes and links" and the vendor discourages pushing
  limits; an FAQ says other benchmarks showed the WebGL renderer coping "very well" with 100,000 items; the WebGL renderer is
  up to ten times faster than the canvas renderer; a ReGraph benchmark demo goes up to 40,000 nodes and links; sequential
  layout is "significantly faster" on 1,000+ node datasets [S: [performance guidance](https://developers.cambridge-intelligence.com/docs/keylines/performance), [ReGraph performance](https://cambridge-intelligence.com/regraphs-powerful-performance), [update](https://cambridge-intelligence.com/product-updates-performance-and-clarity-at-scale/)].
  Hardware and method are not stated in the snippets; they are not comparable with our numbers.

### 4.2 Linkurious Ogma

- WebGL first with canvas and SVG fallbacks; layouts: force-directed ("up to 1M edges, auto-stop, incremental"), hierarchical,
  circular, sequential, circle-packing, radial, grid, concentric [S: [Ogma vs Cytoscape page](https://doc.linkurious.com/ogma/latest/compare/cytoscape.html), [docs](https://doc.linkurious.com/ogma/latest/)].
  The 1M-edge figure is a **vendor claim** without a stated setup in the snippet.
- Proprietary; contact for a licence; an AWS Marketplace container listing shows $5,000 per month (a deployed product, not
  an SDK licence) [S: [AWS Marketplace](https://aws.amazon.com/marketplace/pp/prodview-vkhcd4cowafkg), [Capterra](https://www.capterra.com/p/10011703/Ogma/)].

### 4.3 Neo4j NVL and Bloom

- NVL is the library under Bloom and Importer; Neo4j says GPU acceleration handles both layout and rendering; it is free to
  use with a Neo4j database, and the package licence is a custom `LICENSE.txt` that must be read [S: [NVL docs](https://neo4j.com/docs/nvl/current/), [blog](https://neo4j.com/blog/graph-database/neo4j-graph-visualization-library/), [npm](https://npmjs.com/package/@neo4j-nvl/base)].
  Hierarchical layout and compound support: not found. Lock-in: tied to Neo4j usage by licence and data pattern.

### 4.4 sigma.js and graphology

- sigma v2+ is a WebGL renderer for large graphs; graphology provides graph structure and layouts, including ForceAtlas2 in a
  web worker with Barnes-Hut [S: [sigma cookbook](https://v4.sigmajs.org/embed/cookbook/layouts/), [graphology-layout-forceatlas2](https://npmjs.com/package/graphology-layout-forceatlas2)]. MIT [R]. No hierarchy
  or routing; the relevant part is the renderer and worker pattern. No 100k figure found in this pass.

### 4.5 Gephi

- Desktop: CDDL 1.0 and GPLv3 dual-licensed; Gephi Lite (web) GPLv3 [S: [gephi.org legal](https://gephi.org/legal/faq), [GitHub](https://github.com/gephi/gephi)]. Force layouts (ForceAtlas2, Yifan Hu, OpenOrd [R]).
  Not embeddable in a closed product; useful as the common reference for large-graph overview layouts.

### 4.6 Cosmograph and cosmos.gl

- **What it is.** cosmos.gl is a "GPU-accelerated force graph layout and rendering" engine; Cosmograph is the toolset and web
  application built on it for exploring networks and embeddings [S: [repository](https://github.com/cosmograph-org/cosmos),
  [OpenJS post](https://openjsf.org/blog/introducing-cosmos-gl)]. It joined the OpenJS Foundation as an incubating project
  (post of 2025-05-14); created by Nikita Rokotyan, maintained by him and Olya Stukova [S]. Current major version 3.0.
- **Algorithm.** Layout and drawing run in fragment and vertex shaders, so positions stay in GPU memory; configurable forces:
  friction, gravity, repulsion, collision, point clustering; a spatial-hash collision force avoids O(n^2) cost according to
  one secondary source [S]. The sources do not say how the many-body repulsion is approximated (a Barnes-Hut tree, a grid, or
  all pairs on the GPU); this is unknown from this pass and matters for the claimed scale [R: reading the source would tell].
  WebGL 2 through luma.gl, no WebGPU mentioned; a known issue is that a recent iOS dropped the `EXT_float_blend` extension
  that the many-body force needs [S].
- **Embeddability.** npm package `@cosmos.gl/graph`; the data are `Float32Array`s (`setPointPositions`, `setLinks`),
  `render()`, `start`, `stop`, `pause`; `findPointsInRect`, `getSampledLinks`; luma.gl is a peer dependency so it can share a
  GPU device with deck.gl [S: repository]. Typed arrays in and out fit our columnar data path (ADR 0019 step 4).
- **Licence.** cosmos.gl: MIT (README and npm) [S]. The Cosmograph library and application: CC-BY-NC-4.0, free for
  non-commercial use only; the terms of service prohibit commercial use without a licence from the vendor; Pro, Team and
  Enterprise tiers exist, Enterprise with on-premise installation [S: [licensing](https://cosmograph.app/licensing/),
  [pricing](https://cosmograph.app/pricing/)]. Some mirrors of older code show CC-BY-NC for the engine too [S]; pin a version
  and read its LICENSE before use. Pricing amounts were not captured.
- **Performance (vendor claims, not measured).** "Scalable and performant visualization of over one million nodes and links"
  (OpenJS post, no hardware or method) and "hundreds of thousands of points and links on modern hardware" (README) [S]. The
  two statements differ by an order of magnitude and neither has a stated setup; they are not comparable with our numbers.
- **What it lacks.** Hierarchy, containers, ports, routing, lifted edges, any stable incremental behaviour beyond continuing
  the simulation, and a store or query layer. It is a force layout and a renderer.
- **Relevance.** (1) **Renderer or overview layout for 100k to 1M nodes**: the only free, permissive, GPU-based candidate found
  so far, with a typed-array API. It would draw our overview scenes or an embedding map (positions given from a host
  projection, links from the graph) and can run the force step itself for organic regions. (2) It does not replace our nested
  overview (containment and community discs), which has hierarchy and revision semantics; it would be an optional renderer
  behind the scene contract, as sigma.js and G6 already are in section 9. (3) Its simulation is not deterministic across GPUs
  (floating-point GPU math) [R], so it cannot be the layout whose result enters a revisioned answer; as a renderer of our
  positions it is fine. (4) It targets WebGL 2 in the browser only: no native, no backend mode.

## 5. Stores in detail

### 5.1 Kuzu

- Embedded property-graph database with Cypher, columnar storage [R]. The repository was **archived on 2025-10-10**; Apple
  acquired the company (confirmed in an EU filing, reported by the University of Waterloo in February 2026); the last release
  0.11.3 stays installable; community forks include RyuGraph [S: [The Register](https://www.theregister.com/2025/10/14/kuzudb_abandoned/), [Waterloo](https://uwaterloo.ca/computer-science/news/waterloo-based-graph-database-start-up-kuzu-acquired-apple), [ryugraph](https://github.com/predictable-labs/ryugraph)].
  A forum claim that the project continues as "LadybugDB" was unconfirmed in the first pass; the second pass confirms that
  LadybugDB's README says "formerly known as Kuzu" (5.7). MIT [R]. Risk: upstream is gone, a fork would be a dependency we
  must trust.

### 5.2 Memgraph

- In-memory graph database with Cypher; Community Edition under the Business Source License, Enterprise under a separate
  licence; an OEM/ISV agreement exists for embedding in a distributed product [S: [Memgraph legal](https://memgraph.com/legal), [OEM/ISV agreement](https://download.memgraph.com/legal/memgraph-oem-isv-licence-agreement.pdf)]. A server, not a library.
  Source-available, not open source, so not a dependency candidate; evaluation as a server is possible.

### 5.3 FalkorDB

- Graph database on Redis [R] built on GraphBLAS sparse matrices (Apache-2.0 library); core under SSPLv1 [S: [FalkorDB licence](https://docs.falkordb.com/license.html)]. One docs page
  mentions a dual-licence notice including AGPLv3 for later versions; the current licence file must be read [S]. A server;
  SSPL would reach a hosted product that exposes it as a service [R]. Not a dependency candidate; its sparse-matrix approach
  is the technique to study.

### 5.4 Neo4j embedded

- Community Edition is GPLv3; Enterprise is commercial since 3.5 [S: [Neo4j licensing](https://neo4j.com/licensing/?ref=blog), [open core post](https://neo4j.com/blog/news/open-core-licensing-model-neo4j-enterprise-edition/)]. Embedding through the Java API carries GPL
  obligations according to a secondary source [S: [Packt](https://subscription.packtpub.com/book/data/9781786466143/2/ch02lvl1sec19/the-license-conditions)], which is an interpretation, not legal advice. JVM only. Not a candidate to link; the
  standard oracle for Cypher semantics (Docker, evaluation).

### 5.5 Grafeo

- Rust graph database, Apache-2.0, embedded or server, in-memory or persistent, ACID, openCypher 9 plus GQL, Gremlin, GraphQL,
  SPARQL and SQL/PGQ, bindings for Python, Node.js, Go and .NET, an npm WASM package; LDBC SNB results are self-reported and
  not official [S: [GitHub](https://github.com/GrafeoDB/grafeo), [wiki](https://github.com/GrafeoDB/grafeo/wiki), [docs.rs](https://docs.rs/crate/grafeo/0.5.38)]. Already used as the independent oracle for the
  Cypher layer (`docs/architecture.md`, version pinned, evaluation only). Young project; no independent reviews found.

### 5.6 DuckDB with DuckPGQ

- SQL/PGQ (SQL:2023), not Cypher; a community extension in development, not available for every DuckDB release, grammar must
  be opted into from DuckDB 2.0; research origin (CWI, VLDB 2023) [S: [community extension](https://duckdb.org/community_extensions/extensions/duckpgq.html), [DuckDB guide](https://duckdb.org/docs/1.4/guides/sql_features/graph_queries.html), [VLDB paper](https://www.vldb.org/pvldb/vol16/p4034-wolde.pdf)].
  Relevant as an analytical backing store (columnar, in-process), not for Cypher.

### 5.7 LadybugDB (`lbug`)

- **Relation to Kuzu.** The README says "The database was formerly known as Kuzu" and links the Kuzu repository
  [S: [LadybugDB README](https://github.com/LadybugDB/ladybug)]. Whether the maintainers are the original team is not stated
  there; RyuGraph is a separate fork of Kuzu [S: [ryugraph](https://github.com/predictable-labs/ryugraph)]. Treat it as a
  community continuation until its governance is checked [R].
- **Features** [S: README]. Embedded, serverless property graph database; Cypher; columnar disk-based storage with CSR
  adjacency indexes; vectorised, factorised query processor; multi-core parallelism; serializable ACID transactions; "local
  storage and object storage"; native vector index and full-text search (no details on the page).
- **Vector search** [S: [docs](https://docs.ladybugdb.com/extensions/vector)]: disk-based HNSW over 32 and 64 bit float
  arrays, `CREATE_VECTOR_INDEX`, `QUERY_VECTOR_INDEX`, `DROP_VECTOR_INDEX`, metric and tuning parameters. Used by a
  LlamaIndex graph store package [S: [PyPI](https://pypi.org/project/llama-index-graph-stores-ladybug/)].
- **Bindings** [S]: Rust (`lbug` crate, versions up to 0.19.x on docs.rs), Node.js (`@ladybugdb/core`), Python, Go, Swift,
  Java, .NET, C and C++, a CLI; WebAssembly is listed as a feature, but no separate package or Rust-to-WASM build was found.
- **Maturity.** About 2k stars, 182 forks and 7,129 commits on the main branch at the time of the page capture; 157 open
  issues [S]. Version numbers 0.x. No independent benchmarks or reviews were found; no release cadence was verified.
- **Licence.** MIT [S]. A C++ core built by CMake behind a Rust crate: linking it into the engine would add a C++ build and
  break the pure-Rust core and the WASM rule; as a host-side adapter or an oracle it does not.
- **Relevance.** (1) **Backing store** behind the adapter of ADR 0032 and #446: Cypher, columnar storage and CSR match our
  model best of the stores found, and the vector index serves section 10. (2) **Oracle** for the Cypher layer alongside Grafeo
  (a second independent Cypher implementation; its dialect differences from openCypher are unchecked [R]). (3) Not a
  replacement for our read layer, which runs in place on the model. The oracle step should add it next to Kuzu 0.11.3 (8.1).

## 6. Gap list

Ranked by relevance to an incremental, hierarchical, read-through visualization of graphs from 100k to 1M+ nodes with
lenses. "Gap" means what competitors show or document and we do not have or have not shown. Items 1 and 2 are about
evidence, not features.

1. **Large-scene evidence and rendering.** Vendors publish WebGL at 100k items (claim), GPU layout, and a level-of-detail
   switch between WebGL and SVG (yFiles demo). We have a WebGL cluster overview and SVG scenes; there is no measured frame
   budget or scene size limit, and the layout of a detailed view is bounded to thousands of boxes by design.
2. **Stable incremental layered layout as a mature, default capability.** yFiles ships from-sketch and partial layout as
   documented modes; ELK has interactive strategies. Ours is `localToggle` (not default, 65 % local share on large
   all-open views in ADR 0037) and `incrementalPatch`, which falls back to a full layout for every layered surface (ADR
   0035). Stability is measured in our repository only for our own operations.
3. **Overview layout at 1M scale from the force family.** Ogma (claim), NVL (GPU), G6 (WASM and GPU) and sigma/graphology
   (worker) cover whole-graph force layouts; the technique of choice for 1M is multilevel (FM3, sfdp [R]). Our overview is
   containment or community based with bounded views; the organic regions are for small areas.
4. **Persistence and storage adapters.** Every store candidate persists; we hold the graph in memory and write through
   (ADR 0039 step 1) to a host. No adapter exists for Kuzu-class stores, Grafeo or DuckDB, and ADR 0032 (partial graphs) is
   deferred. Competitors' "expand on demand" runs a query per expansion against a store; ours would run the demand protocol.
5. **Edge routing cost at scale.** Orthogonal routing is the known slow part (ADR 0035: routing 41 % of a 13.3 s
   patch at N = 12 000, 155 s at N = 3000 if layered patch rules were removed). Libavoid-style incremental routing
   with a shared obstacle index [R] and ELK's per-edge-section routing are the references.
6. **Interaction layer.** Time bar, filter and search, selection linking, undo of layout: found in KeyLines/ReGraph, Bloom
   and yFiles. Mostly the host's business in our design; listed for completeness.
7. **Compound and hierarchy-crossing edge handling as a published, tested contract.** ELK documents merge options for
   hierarchy-crossing edges; Sander's and Forster's papers define the crossing-reduction problem (section 7). Ours is in ADRs and
   code; no comparison on the same inputs against ELK's `INCLUDE_CHILDREN` on large nests exists beyond the 150-node harness.
8. **GPU and WASM-threads acceleration.** G6 and NVL use GPU; we are CPU and serial on WASM by rule. Only worth it after a
   measured need (CLAUDE.md: no thread-pool crate without a measured need).

Added in the second pass:

9. **Semantic search and unstructured data.** All graph stores found with a vector index (Ladybug, Neo4j, Memgraph, FalkorDB,
   Grafeo, DuckDB `vss`) and the GraphRAG frameworks combine vectors with traversal; we have a Cypher layer with a planned
   brute-force similarity function (ADR 0021) and nothing else. Gap 3 and gap 1 change as follows: cosmos.gl (MIT) is a
   concrete, permissively licensed route to GPU overview rendering and embedding maps (4.6), so "build a GPU renderer"
   is no longer the only option; its scale claims are unmeasured. Gap 4 changes: LadybugDB (5.7) is a better first adapter
   target than a Kuzu fork, and is now the main store for the backing-store measurement. See section 10.

No gap found in: ports, three deployment modes, revisions and stale rejection, lenses as several views of one source, Cypher
read and write-through inside the engine (no competitor found offering all of these together).

## 7. Techniques worth studying

Links marked (source) were returned by a search in this pass; the others are citations from memory (title, venue) to look up.

| Topic | Reference | Why |
|---|---|---|
| Layering, ordering, the classic dot pipeline | Gansner, Koutsofios, North, Vo, "A technique for drawing directed graphs", IEEE TSE 19(3), 1993 ([bibliography entry](https://sources.debian.org/src/graphviz/14.1.2-1/doc/libguide/graphdraw.bib)) | network simplex layering and ordering as ELK and dot use them |
| Compound graph layering | Sugiyama and Misue, IEEE SMC 21, 1991; Sander, "Layout of compound directed graphs", 1996 ([report](https://jahrbib.sulb.uni-saarland.de/bitstream/20.500.11880/25862/1/tr-A03-96.pdf)); Forster, GD 2002 ([chapter](https://link.springer.com/chapter/10.1007/3-540-36151-0_26)) | nesting with edges between levels; crossing reduction with hierarchy |
| Hierarchy in ELK | Spönemann, dissertation ([PDF](https://rtsys.informatik.uni-kiel.de/~biblio/downloads/theses/ima-dt.pdf)); the ELK layered blog ([post](https://eclipse.dev/elk/blog/posts/2025/25-08-21-layered.html)) | the one open implementation of ports plus hierarchy |
| Horizontal coordinate assignment | Brandes and Köpf, "Fast and simple horizontal coordinate assignment", GD 2001 (not retrieved; look up) | ELK's default placement |
| Incremental and stable hierarchical layout | North, "Incremental layout in DynaDAG", GD 1995 ([Springer](https://link.springer.com/content/pdf/10.1007/BFb0021824.pdf)); North and Woodhull, "Online hierarchical graph drawing", GD 2001 ([Springer](https://link.springer.com/content/pdf/10.1007/3-540-45848-4_19.pdf)); Raitner, "Visual navigation of compound graphs" ([PDF](https://www.academia.edu/109474091/Visual_Navigation_of_Compound_Graphs)) | local update that keeps levels and relative order; expanded edges follow the contracted edge |
| The mental map | Misue, Eades, Lai, Sugiyama, "Layout adjustment and the mental map", J. Visual Languages and Computing 6(2), 1995 (secondhand in this pass) | the vocabulary for orthogonal ordering and proximity measures, to choose stability metrics |
| Constrained incremental drawing | Napoletano et al., "Heuristics for the constrained incremental graph drawing problem" (found in search, [UC Davis incremental paper](https://vis.cs.ucdavis.edu/papers/tarik_incremental.pdf) is related) | fixing the original vertices and minimising crossings over a sequence |
| Orthogonal connector routing | Wybrow, Marriott, Stuckey, "Orthogonal connector routing", GD 2009 (libavoid; not retrieved); Kieffer, Dwyer, Marriott, Wybrow, "HOLA: human-like orthogonal network layout" ([PDF](https://ialab.it.monash.edu/~dwyer/papers/hola2015.pdf)) | incremental routing over a shared obstacle index; human-like orthogonal style |
| Sketch-driven orthogonal drawing | Bridgeman et al. (not found in search; look up) | the technique for keeping a user's sketch |
| Edge bundling | Holten, "Hierarchical edge bundles", IEEE TVCG 12(5), 2006 ([TU/e](https://research.tue.nl/en/publications/hierarchical-edge-bundles-visualization-of-adjacency-relations-in/)); Gansner et al., multilevel agglomerative edge bundling ([PDF](https://www.sci.utah.edu/images/people/Alumni/scheidegger/gansner_edge_bundling.pdf)); Holten and van Wijk, force-directed edge bundling | bundling by hierarchy matches our lifted edges |
| Expand on demand | van Ham and Perer, "Search, show context, expand on demand" (not retrieved) | the interaction model behind demand loading and partial graphs |
| Multilevel force layout | FM3 (Hachul, Jünger), sfdp (Hu), ForceAtlas2 ([graphology package](https://npmjs.com/package/graphology-layout-forceatlas2)); fCoSE for compound graphs ([npm](https://npmjs.com/package/cytoscape-fcose)) | overviews at 100k to 1M |
| Sparse-matrix graph queries | GraphBLAS (FalkorDB's engine, [licence page](https://docs.falkordb.com/license.html)); DuckPGQ ([VLDB 2023](https://www.vldb.org/pvldb/vol16/p4034-wolde.pdf)) | query execution on CSR-like structures, relevant to the kept index (#314) |

## 8. Design of the comparison oracle

Principle: extend `benchmarks/eval` and `docs/comparison.md`; every result goes to `benchmarks/results/` with machine, build,
seed and options (CLAUDE.md). External engines are pinned exactly and used only for evaluation; nothing is copied. Raw
numbers are never stated without a results file.

### 8.1 What can be run locally, and how

| Candidate | Runnable | How | Licence condition for the oracle |
|---|---|---|---|
| elkjs 0.12.0, elk-rs 0.12.1, dagre 3.1.1 | already | `benchmarks/eval/compare.mjs`, `crates/elk` adapter | recorded in `docs/comparison.md` |
| ELK with interactive options | yes | same adapter, set the interactive layering, ordering and placement options on a patched copy of the input | EPL-2.0 OR GPL; evaluation only |
| Graphviz dot | yes | pinned release (record version), `dot -Tjson` in a child process, graph converted to DOT with clusters; leaf sizes as in the harness | EPL; separate process |
| OGDF (SugiyamaLayout, hierarchic) | yes, if built | pinned release tag, small C++ driver reading the same JSON, separate process, never linked into Arqlet | GPL: evaluate and publish numbers, do not ship; no code copied |
| MSAGL | yes | pinned release, a small .NET driver (or the JS port), separate process | MIT |
| Cytoscape.js + fCoSE or cola | yes | pinned npm versions, headless; only for overview and compound force workloads | MIT [R] |
| AntV G6 (dagre, WASM and GPU layouts) | yes for dagre and WASM | pinned npm versions, headless for layout only | MIT [R] |
| sigma.js + graphology FA2 | yes (renderer measurement) | browser harness: frame time and memory at 100k and 1M; FA2 for overview layout time | MIT [R] |
| yFiles for HTML | only with an evaluation licence | 60-day evaluation [S]; read the evaluation terms first for limits on publishing results; never commit the library or its output beyond metrics | proprietary; keep out of the repository |
| KeyLines, ReGraph, Ogma, Tom Sawyer | only with an evaluation licence | same rule; run only if the first measurements of free candidates leave a question these would answer | proprietary; same terms check |
| Neo4j NVL | no for layout | licence file to be read; GPU layout needs a browser run | custom licence |
| cosmos.gl | yes (browser) | pinned npm `@cosmos.gl/graph` (MIT), render and layout frame budget at 100k and 1M with the same graphs; read the LICENSE of the pinned version; the Cosmograph app and library are CC-BY-NC and are not used | MIT (engine only) |
| Stores: Grafeo, Kuzu 0.11.3, LadybugDB (`lbug`, pinned release), DuckDB + DuckPGQ | yes | pinned versions, loaded from the same graphs; Cypher cases from `examples/cypher/` (the supported ones the ratchet runs) plus traversal shapes of `benchmarks/` | Apache-2.0, MIT [R], DuckPGQ licence to be read |
| Stores: Memgraph, FalkorDB, Neo4j Community | yes, as servers in containers | evaluation only; read licence terms on use | BSL, SSPL, GPLv3: not dependencies |

### 8.2 Inputs

- The ten fixtures of `benchmarks/inputs/` and the views of `benchmarks/eval` (15 and 31 views, bounded by 150 nodes), for
  parity with the earlier comparisons.
- Generated graphs from `benchmarks/generate.py` (hashes in `manifest.json`) at 1k, 3k, 12k, 24k nodes for layout, and
  100k, 500k, 1M source nodes for stores and for the bounded first view, same as the earlier scaling results.
- No customer or report data in any input, query or file name (CLAUDE.md privacy rule).
- Same leaf sizes (180 x 54) and direction, same bounded view selection as `docs/comparison.md`.

### 8.3 Metrics

1. Time: median of N runs after one warm-up, min and max, in process and (separately) with process and JSON cost; wall and CPU.
2. Memory: peak resident set of the process (`/usr/bin/time -l` on macOS) and, for ours, the counted heap as in
   `memory-1m-20261128.md`; WASM linear memory for browser runs.
3. Quality, one scorer for all outputs (the existing one): crossings, edge-node hits, leaf overlaps, bends, bounding-box
   area, total edge length, diagonal share, endpoint gap.
4. Stability under toggle and patch (new): apply the same scripted chain (toggle k containers; add or remove m nodes and edges)
   and compare each step with the drawing before. Report the share of unchanged nodes that keep their position, mean and max
   displacement of unchanged nodes, rank flips per layer (Kendall tau), route changes for unchanged edges, and time per
   step. Reported as numbers, not as a gate. Engines without an incremental mode (dot, elk default) are run fresh at each step
   and thus give the "no stability" baseline; ELK interactive and yFiles from-sketch (if licensed) are the stable baselines.
5. Stores: load time, resident memory, p50 and p99 latency for one-hop, two-hop, variable-length path, aggregation,
   property filter and the write cases of ADR 0039; result equality against our oracle cases before any latency counts.
6. Render (browser): frame time during pan and zoom and time to first frame at 10k, 100k, 1M visible items, for the
   candidates that provide a renderer (sigma, G6, ours).

Every row records hardware, OS, compiler or runtime, exact package or tag, options, seed, thread count and load on the machine.
Run on an idle machine (`benchmarks/README.md`); any failure or timeout is a finding.

### 8.4 What to measure first (cheapest to answer the decision)

1. **Stability under toggle chains and patches**: Arqlet `localToggle` and `incrementalPatch` against ELK interactive and
   against fresh ELK/dot layouts, on the 3k, 12k and 24k graphs of the ADR 0037 measurement. This answers gap 2 with free tools.
2. **Layout time against view size**: Arqlet single pass, elk-rs, elkjs, dot, MSAGL and OGDF Sugiyama at 150, 1k, 3k, 12k
   nodes with a per-engine timeout. This shows whether any free engine would be a drop-in for the layered phase at the sizes we
   actually draw.
3. **Store latency and memory at 100k and 1M**: our `ModelStore`, Grafeo, Kuzu 0.11.3 and DuckDB on the same Cypher cases,
   for the backing-store question of ADR 0032.
4. **Render**: sigma.js and our WebGL overview frame budget at 100k and 1M.
5. Only then, licensed evaluation of yFiles from-sketch on the same chains, if steps 1 and 2 leave a gap to a vendor result.

### 8.5 First baseline (2026-12-08, issue #452 steps 1 and 2): measured

Measured on one Apple M3 (shared machine, load recorded per row; the toggle series 12k collapsed, 12k open1, 24k collapsed and 24k open1 ran above load 4 and are marked indicative; rows come from two runs, revisions `ed720f5` and `61a8b48`, listed in the results file). Details, pins, options, load and every row:
[`oracle-stability-20261208.md`](../benchmarks/results/oracle-stability-20261208.md) (step 1) and
[`oracle-quality-20261208.md`](../benchmarks/results/oracle-quality-20261208.md) (step 2); drivers `benchmarks/eval/oracle-stability.mjs`, `oracle-quality.mjs`,
`oracle-lib.mjs` and `crates/runtime/examples/oracle_chain.rs`.

- **Run:** elk-rs (`@openedges/elk-layout` 0.12.1) fresh and in ELK's interactive mode (exact options in the results file), elkjs 0.12.0 (step 2), and Arqlet in its modes
  (default with `localToggleAuto`, `localToggle` + `localToggleWiden`, `localPatch`, full-layout control).
- **Not run:** Graphviz dot (not installed; no system package installed), MSAGL (no .NET runtime), OGDF (not built; GPL, separate process only), yFiles (no licence). These stay
  "preliminary" below.
- **Step 1, stability (numbers, not a gate):** where a local path runs, it keeps the drawing: `localPatch` keeps 74 to 81 % of the unchanged nodes in exactly the same place
  against 35 to 48 % for the default patch path and 28 to 47 % for fresh elk-rs, with a median step of 89 ms to 940 ms against 0.7 s to 6.4 s; declines (10 to 14 of 50 writes)
  cost a full layout. In toggle chains at 12k the local paths keep 29 to 30 % exactly (full layout 14 to 26 %) at a median of 34 to 59 ms against 0.5 to 0.65 s; at 24k the rule `localToggleAuto`
  leaves most steps to the full layout. In this configuration (the options and input positions of the results file) ELK interactive does not return its own output in an identity check
  (0 % of the nodes), and elk-rs interactive keeps 0 to 10 % in the chains; elkjs interactive keeps 15 to 40 % exactly in the 3k and 12k toggle chains (in 12k open1 more than the local paths, at 0.9 s per
  step against 59 ms). It was not shown that no ELK configuration keeps positions. Without the steps where `localPatch` only kept the drawing for a property write the `localPatch` share is 64 to 77 %.
  Rank flips are about 0 for every engine.
- **Step 2, time and quality by view size (307 to 12 865 nodes, no timeout at 120 s):** process wall time against process wall time, Arqlet takes 0.8 times elk-rs at 307 nodes, 1.25 at 926 and 1.7 to 1.8
  at 2 521 to 12 865 nodes; elkjs takes 4.9 to 6.0 times elk-rs. Layout time only (ELK `layout()` against Arqlet's process wall time): elk-rs is 1.8 to 2.0 times faster, elkjs 4.9 to 8.4 times slower than elk-rs; crossings are within 0.5 % at 8k and 13k nodes (Arqlet 17 to 22 % fewer at 307 and 926 nodes), Arqlet has 2 to 14 % more bends and 1.9 to 4.0 times the area of ELK on the synthetic views;
  0 line-node hits for all. Peak memory at 12 865 nodes: 1.5 GB (Arqlet), 0.9 GB (elk-rs), 2.5 GB (elkjs).
- **What this changes in section 9:** nothing is decided. The measurement supports the observation that area is the largest quality gap to ELK and that local paths give the stability
  that fresh ELK, and ELK interactive as configured, do not; whether a vendor or another engine would do better remains unmeasured (dot, MSAGL, OGDF, yFiles). The build, buy or adapt table stays
  preliminary; any recommendation needs an ADR.
- **Limits of the baseline:** one machine, one synthetic graph family, one seed per chain (the stability shares are one sample, not a distribution); Arqlet and ELK use different default spacings and no ports (listed in the step 2 file); Arqlet's time is process wall time (JSON included) in step 2 and in-process time in step 1; peak memory is the
  process peak; the 39 small benchmark views are not like-for-like (Arqlet uses the strategies of the data, ELK only layered).

### 8.6 Measured store baseline (#452 step 3, 2026-12-08)

Indicative, and no store comparison here is quiet-machine data: one shared machine under load (1-minute load 5 to 35 during the series, 55 to 88 before it), Apple M3, drivers at revision 9fda531 (`treeClean: false` only because `summarize.py` was uncommitted), release build of `@arqlet/node` 0.14.1, flat synthetic graphs of 100k and 1M nodes (1.5 N edges, seeded), no containment. Results, versions, licences, caveats and every number: [oracle-stores-20261208.md](../benchmarks/results/oracle-stores-20261208.md) with the raw lines beside it; drivers in `benchmarks/eval/oracle-stores/`. Stores that ran: Arqlet's model store (A), LadybugDB 0.23.1, DuckDB 2.0.1 (SQL, no index) and with DuckPGQ (no index), Grafeo 0.6.2, GraphQLite 0.12.0, Relate 1.6.0, SQLite 3.53 (relational floor). Kuzu was not evaluated. The `examples/cypher/` conformance cases were not run on the external stores (kinds are labels there, properties in the shared layout); the nine scale cases agree by result hash in every store that ran them.

At 1M nodes, median ms:

- **Anchored reads** (point, 1 to 3 hops): Arqlet 0.06 to 0.27, in the range of Grafeo, Relate, GraphQLite and SQLite (0.003 to 0.3; GraphQLite's typed two-hop is 8.8 ms at 100k) and faster than LadybugDB (0.15 to 0.84); DuckDB and DuckPGQ (no index, primary keys only) 14 to 250 on the hop cases, 0.4 on point lookups. Medians are warm; Arqlet pays napi and JSON per query, the others run in-process (Relate over a pipe).
- **Scans and aggregations**: Arqlet is worse, by a lot: edge-kind count 689 against 1.2 (DuckDB, about 600 times) and 23 (LadybugDB); filtered scan 104 against 2.6 (DuckDB); top degree 486 against 16 (DuckDB). Expected for a store that is not columnar; a count by node kind is a kept index (0.04).
- **Load and memory**: Arqlet 7.4 s (import plus first view; its query index, about 0.3 s at 1M, is built in the first query, while the stores build theirs in load) against 1.8 to 3.5 s for Ladybug, DuckDB and SQLite (Grafeo 5.9 s through its batch API, Relate 775 s through Cypher `UNWIND` batches, GraphQLite 24 s); resident size after load 1.55 GB for Arqlet (engine heap 310 MB), 0.5 to 1.6 GB for the stores, 3.3 GB for Relate.
- **Read-through expand** (k = 2, store part + hand-over + Arqlet layout): 0.6 to 1.2 ms for Arqlet, SQLite, Grafeo and Relate, 15.6 for LadybugDB, 56 to 259 for DuckDB and DuckPGQ, 6.5 s for GraphQLite. The hand-over is 0.01 to 0.3 ms; the layout part is the same for every store and dominates from k = 3 for the fast stores.
- **Write to the updated picture**: A's in-engine write (whole graph, bounded view returned) takes 53 ms (set property) to 2.0 s (delete edge) at 1M, linear in the source (about 12 times from 100k to 1M). This measures an engine gap, not the store: a bounded import (`limit: 400`) is excluded from the in-place patch path (`detachable()` is false for `full_graph`; `patch_deferred` then `stage_bounded` is O(source)), and `change` and `queryWrite apply:true` keep a snapshot clone as the rollback copy that also defeats it in unbounded sessions (read from the code, not measured; the 5 to 16 ms of #474 were the `patch` op on an unbounded snapshot). Through a store (commit + describe + apply on a context session) a write takes 0.18 to 1.1 ms at 1M, 4.7 to 12.2 ms with LadybugDB; the Arqlet share (about 0.6 ms) does not depend on the store. A and C update different pictures (a 400-node view of the whole graph against a context of about 10 nodes), durability is not equalised, and a C-style variant for Arqlet (a small context session as the primary) was not measured.

What this says: on pure database tasks Arqlet's store is competitive for anchored reads and clearly behind for scans and aggregations, as expected; the in-engine write cost at scale is the engine gap named above (ADR 0039 prerequisites), which is not a store property. What it does not say: which combination to build. The build-or-combine decision stays open and needs its own ADR.

## 9. Preliminary build, buy or adapt per area

**Preliminary, desk research only. Measurements of 2026-12-08 cover layout stability, time and quality against ELK (section 8.5) and the query store row (section 8.6, indicative); nothing else here is measured. Revisit after the remaining oracle steps.**

| Area | Preliminary position | Risks and open points |
|---|---|---|
| Layout (layered, nested, ports) | **Keep building**, keep ELK and elk-rs as reference and as an optional adapter (`elkLayout` exists). **Buy** is only yFiles, and only if the stability measurement shows a large gap; **adapt** candidates are limited by licence: ELK (EPL, port the ideas not the code) and MSAGL (MIT, .NET). OGDF is GPL, so it is a reference only. | Our crossings trail ELK by about 20 % (`docs/comparison.md`); yFiles' stable incremental behaviour is unmeasured by us; a vendor engine would break WASM, three-mode and determinism rules (cross-platform parity). |
| Routing | **Keep building**; study libavoid-style incremental routing over a shared obstacle index and the HOLA papers; no library found that fits WASM, determinism and our constraints. | Routing is the largest measured cost in patches; libavoid is LGPL [R], so reading it is allowed but copying is not without the notice process. |
| Visualization and renderer | **Adapt or reuse as host renderer**: keep our scene as the contract and allow sigma.js or G6 as optional renderers for overview scenes; do not depend on KeyLines, ReGraph, Ogma or NVL (closed or tied to a database). | Large-scene frame budget unmeasured; dual renderers double the test surface; yFiles/KeyLines would be a full replacement, not a part. |
| Query store (measured in 8.6, indicative) | **Keep our read layer** (it runs in place on the model); consider **LadybugDB** (MIT, the Kuzu line under a new name, Cypher, columnar storage, vector index) as the first optional backing store behind the adapter, and as a second oracle, once its maturity is checked; **Grafeo** (Apache-2.0, Rust, WASM) as oracle or backing store; Kuzu 0.11.3 only as a measured reference; DuckPGQ only as an analytical store. Do not take Memgraph, FalkorDB or Neo4j as dependencies (BSL, SSPL, GPL). | Measured (8.6): our store is in the range of the external stores on anchored reads and far behind a columnar store on scans and aggregations; the decision between keeping it as the only store and a store plus a context cache is open (ADR needed). Grafeo is young and self-benchmarked; Kuzu's upstream is archived; a second Cypher semantics increases the oracle burden; ADR 0021's guard and limits must still apply. |
| Persistence and adapters | **Build** the adapter seam (write-through, ADR 0039) so that any store can sit behind it; the store choice is then a plug-in decision. | No competitor offers our change-stream protocol, so there is nothing to buy; an adapter per store is a cost; ADR 0023 and 0032 remain the design. |
| Overview at 1M | **Build on known algorithms** (multilevel force, community containment); evaluate G6's WASM and graphology FA2 as references for time and quality. **Adapt cosmos.gl** (MIT) as an optional GPU renderer and as the force layout for embedding maps and organic overview regions, not as the layout of record (GPU float math is not bit-reproducible [R]). | Quality of overview layouts is subjective; needs a metric. cosmos.gl's scale claims are unmeasured, its many-body method is unknown, WebGL 2 only; Cosmograph proper is non-commercial. |
| Semantic search and unstructured data | See 10.6: **build** exact similarity and the hybrid spelling in the Cypher layer, **adapt** host-side indexes (Ladybug, Grafeo, pgvector, usearch), embeddings and extraction stay outside the core. | Determinism of approximate indexes; an ADR is needed (10.7). |

Cross-cutting: licences are the main filter. Copyleft or source-available (OGDF GPL, Neo4j Community GPL, Gephi GPL, Memgraph
BSL, FalkorDB SSPL) rule out linking into a published MIT OR Apache-2.0 core; commercial SDKs rule out the WASM and
self-hosted modes by their terms (to be confirmed with each vendor). That leaves ELK-family reference, MSAGL, Grafeo,
LadybugDB (and Kuzu forks), and cosmos.gl (renderer only) as the plausible parts.

## 10. Semantic search and semantic graphs (unstructured data)

Second pass, 2026-12-05. **Desk research, not measured**, same legend as above. The owner's next large step after structured
graphs is to support unstructured data (text, documents) as well. Nothing here is built or decided. ADR 0021 point 7 says
that search and similarity are not decided there, that a brute-force similarity function over property vectors comes first,
that embeddings are inputs and not computed in the engine, and that no standard for semantic search in Cypher, GQL or
SQL/PGQ existed on 2026-11-21. This section builds on that.

### 10.1 Vector search inside graph stores

| Store | Vector index | Query form | Hybrid with traversal | Licence | Embedded / WASM | Notes |
|---|---|---|---|---|---|---|
| Ladybug (lbug) | disk-based HNSW over float arrays; `CREATE_VECTOR_INDEX`, `QUERY_VECTOR_INDEX`, `DROP_VECTOR_INDEX`; parameters `mu`, `ml`, `efc`, metric, `efs` at query time [S: [docs](https://docs.ladybugdb.com/extensions/vector)] | table function inside Cypher | yes, vector hits feed a `MATCH` [S: [article](https://ai.plainenglish.io/vector-search-in-ladybugdb-to-power-up-rag-46ccaf5df4fa)] | MIT [S] | y / WASM listed as a feature, no package seen [S] | native full-text search listed [S: [README](https://github.com/LadybugDB/ladybug)] |
| Neo4j | HNSW (Lucene based [R]); `db.index.vector.queryNodes` and, from 2026.01, the Cypher `SEARCH` clause with `SCORE AS`; the Cypher 25 page marks `SEARCH` as a preview feature [S: [SEARCH clause](https://neo4j.com/docs/cypher-manual/current/clauses/search/)] | procedure or clause; `WHERE` inside `SEARCH` is restricted, an outer `WHERE` filters afterwards [S] | yes | GPLv3 community, commercial enterprise (5.4) | JVM only | the most developed syntax; a reference for the shape of our own spelling |
| Memgraph | vector index built on USearch, cosine, L2, inner product; "production-ready since 3.2" (vendor) [S: [Memgraph](https://memgraph.com/vector-search)] | procedure [R] | yes | BSL (5.2) | server | the memory saving of 85 % is a vendor claim |
| FalkorDB | HNSW, cosine or Euclidean, 1 to 4096 dimensions, results approximate by the docs' own words [S: [docs](https://docs.falkordb.com/cypher/indexing/vector-index)] | Cypher procedure [R] | yes | SSPLv1 (5.3) | server | |
| Grafeo | HNSW "with tunable recall", vectors as a first-class type, `ai` feature flag for vector, text and hybrid search [S: [README](https://github.com/GrafeoDB/grafeo)]; a LlamaIndex property graph store exists [S: [PyPI](https://pypi.org/project/grafeo-llamaindex/)] | `CALL grafeo.search.*` | yes | Apache-2.0 | y / npm WASM | the 2026-11-21 spike found `CALL grafeo.search.*` unavailable on a store of our own (ADR 0021): it needs the built-in store |
| DuckDB `vss` | HNSW over fixed-size arrays; **experimental**; persistence behind a flag, no WAL recovery for the index, whole index rewritten at each checkpoint, deletes only marked [S: [vss docs](https://duckdb.org/docs/current/core_extensions/vss)] | SQL | joins; DuckPGQ for paths | extension licence to be read; DuckDB MIT [R] | y / a WASM build of DuckDB exists [R], extension support ? | the docs advise against production use |
| PostgreSQL + pgvector (+ Apache AGE, #282) | HNSW and IVFFlat [R] | SQL | joins; AGE for Cypher | PostgreSQL licence, Apache-2.0 (AGE) [R] | server | the reference adapter path of ADR 0032 addendum A3 |

Reading: every store found with a vector index uses **HNSW**, and those whose docs say it call the result approximate. None
offers an index we could run inside the core under our determinism rules. They are candidates for the host-side adapter
(10.5) or an oracle for the recall of whatever we build.

### 10.2 Embedded vector stores and libraries

| Candidate | What | Algorithm | Licence | WASM / browser | Notes |
|---|---|---|---|---|---|
| sqlite-vec | SQLite extension | brute force over stored vectors [R] | MIT OR Apache-2.0 [S: [Mozilla Builders](https://builders.mozilla.org/project/sqlite-vec/)] | yes, runs in the browser [S: [README](https://github.com/asg017/sqlite-vec)] | exact search, so reproducible by construction; cost grows with rows times dimensions |
| usearch | C++ HNSW library with Rust, JS and other bindings [R] | HNSW, quantisation [R] | Apache-2.0 [R] | JS binding, WASM ? | the engine inside Memgraph's index [S] |
| hnswlib | C++ header-only HNSW | HNSW | Apache-2.0 [S, secondary: [comparison](https://aloa.co/ai/comparisons/vector-database-comparison/best-embedded-vector-databases)] | no official build [R]; Rust ports exist [R] | insertion order matters for recall (10.5) |
| LanceDB | embedded columnar vector database (Lance format) | IVF-PQ and HNSW variants [R] | Apache-2.0 [S, secondary, same comparison] | Rust, Node, Python [S]; browser ? | columnar like our content store; an adapter candidate, not a core dependency |
| DuckDB `vss`, Ladybug, Grafeo | see 10.1 | HNSW | see 10.1 | see 10.1 | |

None of these runs in our core without a dependency we do not have today (the core uses `serde`, `serde_json`, `libm`).
Exact search over the columnar content store needs none.

### 10.3 Hybrid search: vector, full text and traversal

- **Shapes found.** (a) *Seed then expand*: a vector or text search returns seed nodes, a traversal expands them (Neo4j
  `SEARCH` then `MATCH`, Ladybug, Memgraph). (b) *Fuse rankings*: vector and full-text rankings combined, usually by
  reciprocal rank fusion [R] or a weighted sum. (c) *Filter then rank*: a structural or property filter first, similarity over
  the survivors; the restricted `WHERE` inside Neo4j's `SEARCH` is a form of this [S].
- **What Cypher stores lack.** No standard exists (ADR 0021 point 7); Neo4j's `SEARCH` is vendor syntax in preview [S]. No
  store seen offers a fused ranking with a stated tie-break as a primitive.
- **For us** shape (a) is expressible as soon as a similarity step yields node ids with a score: the rest is `MATCH`, the
  demand protocol and lenses.

### 10.4 GraphRAG-style approaches

| Approach | Index time | Query time | Graph role | Licence |
|---|---|---|---|---|
| Microsoft GraphRAG | text units; an LLM extracts entities and relationships (claims optional); hierarchical community detection (Leiden per one source, Louvain per another: sources conflict); an LLM writes a **report per community**, upper levels summarise child reports [S: [dataflow](https://microsoft.github.io/graphrag/index/default_dataflow)] | *global* search over community reports (themes); *local* search: similar entities, then connected entities, relationships, community reports and source chunks [S] | the graph is the index; communities are the unit of summary | MIT [R] |
| LightRAG | entity and relation extraction into a graph; vector indexes of entities and relations [R] | dual-level retrieval: low level for specific entities and relations, high level for themes [S: [paper](https://arxiv.org/abs/2410.05779)] | graph plus vectors, no community reports [R] | MIT or Apache-2.0, sources conflict [S]; read the LICENSE file |
| Neo4j GraphRAG for Python | extraction pipeline into Neo4j; Microsoft's output can be loaded into Neo4j and queried with local and global retrievers [S: [Neo4j blog](https://neo4j.com/blog/developer/microsoft-graphrag-neo4j/)] | vector, vector-plus-Cypher (hit then traversal) and hybrid (vector plus full text) retrievers [R] | the store holds chunks, entities, relations, vectors | Apache-2.0 [R] |
| LlamaIndex `PropertyGraphIndex` | extractors (a schema-guided LLM path extractor, chunk-entity links) into a property graph store, in memory unless a backend is given [S: [Neo4j blog](https://neo4j.com/blog/developer/property-graph-index-llamaindex)] | vector, text-to-Cypher and custom retrievers [R] | pluggable store; Ladybug and Grafeo adapters exist [S] | MIT [R] |

Common structure: **chunks** (text with provenance), **entities and relations** extracted by an LLM at index time, a **graph**
with **embeddings** on chunks and entities, and **communities** with **summaries**. At query time: vector hit, graph
expansion, community or chunk context for the model. For a visualisation engine the useful artefacts are the graph itself
(entities, relations, the mention edges back to chunks) and the community hierarchy, which maps onto our containers. The LLM
calls (extraction, summaries) are index-time, host-side, non-deterministic and costly; none belongs in the core.

### 10.5 What it would mean for Arqlet

**Data model.**
- A document or chunk is a **node** (kind `chunk` or `document`), so provenance is an edge and layout, lenses and overview
  treat it like any node. Its **text** is payload (a property column, loaded on demand, never read by layout, as content is
  today, ADR 0023 R1). Large texts can stay in the store and be demanded by `details`.
- **Embeddings are columns** of the columnar content store (#304, #342): one fixed-dimension `f32` (or quantised `i8`)
  column per embedding space, with model id and dimension in the column's metadata. Typed pages of 1024 rows already exist;
  a column of fixed-size arrays needs a new page type. Never in the snapshot, never read by layout.
- **Provenance edges** (`chunk` mentions `entity`, `chunk` part of `document`) are ordinary edges in the canonical graph, with
  the extraction run (model, prompt version) as a property. **Structural edges and similarity edges differ**: a similarity edge
  is derived, depends on a model and a threshold, and must not enter the canonical graph by default. It lives in a lens as a
  derived layer, marked as such.

**Query (Cypher layer).**
- First step, as ADR 0021 point 7 says: a **function** (for example `vector.similarity(n.emb, $q)`) over property vectors,
  exact, brute force, in the executor, its work (rows times dimension) counted against the existing limits. No index, no new
  clause.
- Second step: a `Search` operator (the plan IR has a place) with a spelling chosen in an ADR: a `CALL` procedure (Ladybug,
  older Neo4j form), which fits the guard and lowering over decypher's HIR, or the Neo4j `SEARCH` clause, which decypher
  would first have to parse. A procedure is the cheaper start.
- **Hybrid ranking** with budgets: `k` and a work budget are mandatory, the fusion rule explicit (reciprocal rank fusion with
  a fixed constant, or a weighted sum), the tie-break the node id, as ADR 0021 point 6 requires for result order. Scores of
  different embedding spaces are never mixed implicitly. Full text is a separate question (an inverted index in the core is
  new surface); host side first.

**Layout and visualisation.**
- **Semantic neighbourhoods as lenses** (ADR 0034): a lens selected by "the `k` nearest to this node or query" plus a bounded
  structural expansion. The view stays bounded; the lens has its own snapshot and revision.
- **Similarity against structural edges**: a second edge class (own style and weight, not part of the layering, otherwise the
  ranks collapse), shown only in a semantic lens.
- **Clustering by embedding as an overview**: the overview already takes `groups` and communities; embedding clusters (a
  clustering over a kNN graph or k-means with fixed seeds) are another partition, and `carry` (#239) handles the switch. A
  2-D projection (UMAP, t-SNE) is a host job; Cosmograph's embedding use case shows the pattern (4.6).
- **Layout never reads embeddings**, which keeps the default fingerprints.

**Partial graphs (ADR 0032).** "Load the reachable and the semantically near context" is a new scope kind beside `subtree`,
`labels`, `neighbourhood` and `query`: `similar` (seed, `k`, embedding space, store revision). Candidates come from the store's
index on the host side; the session receives ids, scores and the revision, loads those members and their frontier, and shows
the rest as stubs and open ends (addendum A1). Eviction works as for other scopes. The answer must say it is partial and by
which scope, as ADR 0032 requires: a similarity answer from a loaded part is never presented as the answer over the whole
graph.

**Storage adapter (#446).** Reads gain `searchSimilar(space, vector | nodeId, k, filter, revision)` returning `(id, score)`
at one source revision; embeddings load like properties (a column through `loadProperties`) or are computed by the host and
written back through `commit`. **The core never calls a model and never touches the network.** The query vector for a
free-text question is computed by the host and passed in the request as numbers. Reference adapters: the file adapter
(exact, in the host), later PostgreSQL with pgvector; Ladybug or Grafeo as candidates for a store with its own index.

**Determinism and WASM.** ANN results depend on insertion order, level assignment and scheduling. One study finds recall
changing with insertion order [S: [arXiv 2405.17813](https://arxiv.org/abs/2405.17813)]; another that hnswlib inserts in the
caller's order and permuting it moved accuracy by about 2 points on one dataset [S: [arXiv 2611.03927](https://arxiv.org/pdf/2611.03927)];
a Rust crate describes a graph that is a pure function of records and insertion order, with hash-derived levels, and warns
that scores differ in the last bit across CPU families because SIMD summation order differs [S: [feox-ann](https://docs.rs/crate/feox-ann/0.1.0)].
These are preprints and a README, unreplicated here. Proposed rules, to be decided in an ADR:
1. **The reference is exact search in the core** over the columnar vectors: a fixed summation order (a scalar loop, or a fixed
   lane layout identical in WASM SIMD and native), or integer dot products over `i8` vectors (bit-identical everywhere),
   ties broken by id, work counted. It answers in the core and in tests, and is the oracle for any index.
2. **An ANN index is a host-side candidate generator.** It returns candidate ids; the core **re-ranks them exactly** and
   reports `exact: false`, the candidate source and the revision. The answer is reproducible given the candidate list, which is
   part of the request or its recorded provenance. Recall against exact search is measured per index, never assumed.
3. A request for `exact: true` over a size the budget does not allow is refused with the work needed, not answered from an
   index.
4. Identical results for any `threads` value (CLAUDE.md): the scan is split into fixed blocks merged in block order.
5. An embedding column carries model id and content revision; a query vector of another model is refused.

**Licences.** Permissive options for the host side: MIT (Ladybug, sqlite-vec with Apache-2.0, LlamaIndex [R]), Apache-2.0
(Grafeo, usearch [R], hnswlib, LanceDB, Neo4j GraphRAG package [R]). Not usable as dependencies: Neo4j Community (GPLv3),
Memgraph (BSL), FalkorDB (SSPL). Embedding models and extraction LLMs are the host's concern and carry their own terms; the
engine ships none.

### 10.6 Preliminary build, buy or adapt per part

**Preliminary; no measurement backs these.**

| Part | Position | Notes |
|---|---|---|
| Exact similarity in the core | **Build** (small): a function over columnar vectors, fixed order, counted work | needs a page type for fixed-size arrays; the brute-force limit is a number to measure (for example 100k rows at 384 and 1536 dimensions) |
| ANN index | **Adapt** at the host: Ladybug, Grafeo, pgvector or usearch behind the adapter; build HNSW in the core only if exact search fails a measured budget | recall and update cost per store to be measured; an index in the core must satisfy the rules above |
| Embedding computation | **Host only, never in the core**; choose per deployment | the engine records model id and dimension |
| Extraction (text to entities and relations) | **Adapt**: run an existing pipeline (GraphRAG, LightRAG, LlamaIndex, Neo4j GraphRAG) outside the engine and import its output through the existing import | the engine receives chunks, entities, relations and communities as nodes, edges and `groups`; no LLM in the repository |
| Hybrid query | **Build** the syntax and fusion rule in the Cypher layer (ADR needed); Neo4j `SEARCH` and Ladybug's procedures as references | full text host side first |
| Visualisation of semantic data | **Build** lenses and the derived similarity layer; **adapt** cosmos.gl (MIT) as an optional renderer for a 2-D embedding map | 4.6 |

### 10.7 Questions for an ADR

1. Is a chunk a node (proposed) or payload of a node? Which node and edge model holds provenance and the extraction run, and
   which of it is canonical?
2. Column type for embeddings: `f32` or quantised `i8`; one column per space; where the model id lives; dimension limits.
3. Spelling of the search step: function only, `CALL` procedure, or a `SEARCH` clause (front-end change); how `k`, work
   budget, `exact` and candidate source appear in the answer.
4. Fusion rule and tie-breaks for hybrid ranking; whether full text lives in the core at all.
5. The exactness contract: exact in the core, candidates from the host, re-ranked in the core; what the answer says when a
   candidate list is stale against the revision.
6. Similarity edges: a derived layer in a lens only, or stored too? How thresholds and models are recorded.
7. The `similar` scope kind of ADR 0032 and the adapter call `searchSimilar` of #446: one source revision, what a partial
   answer must state.
8. Which host-side store is the first reference (Ladybug, Grafeo, pgvector), after the recall and latency measurements of #452.
9. What the demo ships: a fixture with precomputed embeddings, no model in the repository.
10. Privacy: embeddings of private text can leak it; where they may be stored and sent (split mode sends columns to a browser).

## 11. Follow-ups proposed

Not filed. Candidates for issues once the oracle exists: stability metric and chain driver in `benchmarks/eval`; Graphviz,
MSAGL and OGDF adapters; store latency harness; render frame-budget harness; ADR on an optional backing store; ADR on an
optional external renderer for overview scenes (cosmos.gl a candidate); ADR on semantic search and unstructured data
(10.7); recall and latency of host-side vector indexes (Ladybug, Grafeo, pgvector, usearch) against an exact reference.

## Sources not verified in this pass

Statements marked `[R]` above, the licences of LightRAG, GraphRAG, usearch, hnswlib and LanceDB (several known only from
secondary pages), LadybugDB's governance, release cadence and WASM package, cosmos.gl's many-body method, the licences of
Cytoscape.js, G6, sigma.js, graphology and Kuzu, DuckPGQ's licence, the
presence of WASM builds for dot, and the exact algorithms inside yFiles, KeyLines, ReGraph, Ogma and Tom Sawyer, need a primary
source before they are cited elsewhere. Vendor claims in section 4 are quotes of what the vendors say and are not
reproduced here.
