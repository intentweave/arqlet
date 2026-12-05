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

### 2.3 Embedded and in-memory stores

| Candidate | Query language | Writes | Embedded | WASM | Persistence | Licence | Notes |
|---|---|---|---|---|---|---|---|
| Arqlet query layer | openCypher subset (read) | `queryWrite` step 1 (CREATE, SET, DELETE) | y (in the engine) | y | n (write-through to host) | MIT OR Apache-2.0 | |
| Kuzu | Cypher | y [R] | y [R] | ? | y [R] | MIT [R]; repo archived | 5.1 |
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

## 5. Stores in detail

### 5.1 Kuzu

- Embedded property-graph database with Cypher, columnar storage [R]. The repository was **archived on 2025-10-10**; Apple
  acquired the company (confirmed in an EU filing, reported by the University of Waterloo in February 2026); the last release
  0.11.3 stays installable; community forks include RyuGraph [S: [The Register](https://www.theregister.com/2025/10/14/kuzudb_abandoned/), [Waterloo](https://uwaterloo.ca/computer-science/news/waterloo-based-graph-database-start-up-kuzu-acquired-apple), [ryugraph](https://github.com/predictable-labs/ryugraph)].
  A forum claim that the project continues as "LadybugDB" is unconfirmed [S]. MIT [R]. Risk: upstream is gone, a fork
  would be a dependency we must trust.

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
| Stores: Grafeo, Kuzu 0.11.3 (and a fork), DuckDB + DuckPGQ | yes | pinned versions, loaded from the same graphs; Cypher cases from `examples/cypher/` (the supported ones the ratchet runs) plus traversal shapes of `benchmarks/` | Apache-2.0, MIT [R], DuckPGQ licence to be read |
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

## 9. Preliminary build, buy or adapt per area

**Preliminary, desk research only. No measurement backs these. Revisit after section 8.**

| Area | Preliminary position | Risks and open points |
|---|---|---|
| Layout (layered, nested, ports) | **Keep building**, keep ELK and elk-rs as reference and as an optional adapter (`elkLayout` exists). **Buy** is only yFiles, and only if the stability measurement shows a large gap; **adapt** candidates are limited by licence: ELK (EPL, port the ideas not the code) and MSAGL (MIT, .NET). OGDF is GPL, so it is a reference only. | Our crossings trail ELK by about 20 % (`docs/comparison.md`); yFiles' stable incremental behaviour is unmeasured by us; a vendor engine would break WASM, three-mode and determinism rules (cross-platform parity). |
| Routing | **Keep building**; study libavoid-style incremental routing over a shared obstacle index and the HOLA papers; no library found that fits WASM, determinism and our constraints. | Routing is the largest measured cost in patches; libavoid is LGPL [R], so reading it is allowed but copying is not without the notice process. |
| Visualization and renderer | **Adapt or reuse as host renderer**: keep our scene as the contract and allow sigma.js or G6 as optional renderers for overview scenes; do not depend on KeyLines, ReGraph, Ogma or NVL (closed or tied to a database). | Large-scene frame budget unmeasured; dual renderers double the test surface; yFiles/KeyLines would be a full replacement, not a part. |
| Query store | **Keep our read layer** (it runs in place on the model); consider **Grafeo** (Apache-2.0, Rust, WASM) as an optional backing store or oracle; Kuzu (or a fork) as a second candidate despite its upstream state; DuckPGQ only as an analytical store. Do not take Memgraph, FalkorDB or Neo4j as dependencies (BSL, SSPL, GPL). | Grafeo is young and self-benchmarked; Kuzu's upstream is archived; a second Cypher semantics increases the oracle burden; ADR 0021's guard and limits must still apply. |
| Persistence and adapters | **Build** the adapter seam (write-through, ADR 0039) so that any store can sit behind it; the store choice is then a plug-in decision. | No competitor offers our change-stream protocol, so there is nothing to buy; an adapter per store is a cost; ADR 0023 and 0032 remain the design. |
| Overview at 1M | **Build on known algorithms** (multilevel force, community containment); evaluate G6's WASM and graphology FA2 as references for time and quality. | Quality of overview layouts is subjective; needs a metric. |

Cross-cutting: licences are the main filter. Copyleft or source-available (OGDF GPL, Neo4j Community GPL, Gephi GPL, Memgraph
BSL, FalkorDB SSPL) rule out linking into a published MIT OR Apache-2.0 core; commercial SDKs rule out the WASM and
self-hosted modes by their terms (to be confirmed with each vendor). That leaves ELK-family reference, MSAGL, Grafeo, and
Kuzu forks as the only plausible parts.

## 10. Follow-ups proposed

Not filed. Candidates for issues once the oracle exists: stability metric and chain driver in `benchmarks/eval`; Graphviz,
MSAGL and OGDF adapters; store latency harness; render frame-budget harness; ADR on an optional backing store; ADR on an
optional external renderer for overview scenes.

## Sources not verified in this pass

Statements marked `[R]` above, the licences of Cytoscape.js, G6, sigma.js, graphology and Kuzu, DuckPGQ's licence, the
presence of WASM builds for dot, and the exact algorithms inside yFiles, KeyLines, ReGraph, Ogma and Tom Sawyer, need a primary
source before they are cited elsewhere. Vendor claims in section 4 are quotes of what the vendors say and are not
reproduced here.
